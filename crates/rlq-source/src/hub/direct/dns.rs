//! Keep system name resolution outside the HTTP client and the transfer
//! thread. Only reviewed addresses reach the pinned HTTPS connection.
use super::{Duration, Error, IpAddr, Result, public};
use crate::hub::poll;
use std::{
    net::{SocketAddr, ToSocketAddrs},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

const LIMIT: usize = 8;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct Slot<'a>(&'a AtomicUsize);
impl<'a> Slot<'a> {
    fn reserve(counter: &'a AtomicUsize) -> Result<Self> {
        counter
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .map_err(|_| Error::Unavailable)?;
        Ok(Self(counter))
    }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn checked(items: impl Iterator<Item = SocketAddr>) -> Result<Vec<SocketAddr>> {
    let mut addresses = Vec::new();
    for addr in items {
        if let IpAddr::V4(ip) = addr.ip() {
            if !public(ip) || addr.port() != 443 {
                return Err(Error::Restricted);
            }
            addresses.push(addr);
        }
    }
    if addresses.is_empty() {
        return Err(Error::Unavailable);
    }
    Ok(addresses)
}

// A blocked libc lookup cannot be forcibly cancelled. Retain its slot
// until it really exits. The worker receives no client or request data.
fn bounded(
    limit: Duration,
    permitted: &dyn Fn() -> bool,
    lookup: impl FnOnce() -> Result<Vec<SocketAddr>> + Send + 'static,
) -> Result<Vec<SocketAddr>> {
    poll()?;
    if !permitted() {
        return Err(Error::Replan);
    }
    let start = Instant::now();
    let slot = Slot::reserve(&ACTIVE)?;
    let cancelled = crate::hub::cancellation();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("rlq-resolver".into())
        .spawn(move || {
            let _slot = slot;
            if !cancelled.load(Ordering::SeqCst) && start.elapsed() < limit {
                let _ = tx.send(lookup());
            }
        })
        .map_err(|_| Error::Unavailable)?;
    loop {
        poll()?;
        let remaining = limit
            .checked_sub(start.elapsed())
            .ok_or(Error::Unavailable)?;
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(result) => {
                poll()?;
                if !permitted() {
                    return Err(Error::Replan);
                }
                if start.elapsed() >= limit {
                    return Err(Error::Unavailable);
                }
                return result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !permitted() {
                    return Err(Error::Replan);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Unavailable),
        }
    }
}

pub(super) fn resolve(host: &str, permitted: &dyn Fn() -> bool) -> Result<Vec<SocketAddr>> {
    let host = host.to_owned();
    bounded(Duration::from_secs(12), permitted, move || {
        checked(
            (host.as_str(), 443)
                .to_socket_addrs()
                .map_err(|_| Error::Unavailable)?,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::cancellation;
    #[test]
    fn resolver_slots_do_not_queue_extra_work() -> Result<()> {
        let counter = AtomicUsize::new(0);
        let mut slots = (0..LIMIT)
            .map(|_| Slot::reserve(&counter))
            .collect::<Result<Vec<_>>>()?;
        assert!(matches!(Slot::reserve(&counter), Err(Error::Unavailable)));
        drop(slots.pop());
        let last = Slot::reserve(&counter)?;
        assert_eq!(counter.load(Ordering::Acquire), LIMIT);
        drop((last, slots));
        assert_eq!(counter.load(Ordering::Acquire), 0);
        Ok(())
    }
    #[test]
    fn require_public_ipv4_answers() -> Result<()> {
        let valid = "8.8.8.8:443"
            .parse::<SocketAddr>()
            .map_err(|_| Error::Invalid)?;
        assert_eq!(
            bounded(Duration::from_secs(2), &|| true, move || checked(
                [valid].into_iter()
            ))?,
            [valid]
        );
        let v6 = "[::1]:443".parse().map_err(|_| Error::Invalid)?;
        assert_eq!(checked([v6].into_iter()), Err(Error::Unavailable));
        assert_eq!(checked(std::iter::empty()), Err(Error::Unavailable));
        for invalid in ["127.0.0.1:443", "192.168.1.1:443", "8.8.8.8:80"] {
            let other = invalid.parse().map_err(|_| Error::Invalid)?;
            assert_eq!(checked([valid, other].into_iter()), Err(Error::Restricted));
        }
        Ok(())
    }

    #[test]
    fn revoked_lookup_discards_the_answer() {
        let limit = Duration::from_secs(4);
        assert_eq!(
            bounded(limit, &|| false, || panic!("revoked lookup")),
            Err(Error::Replan)
        );
        let valid = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker = valid.clone();
        let (release, stalled) = mpsc::channel();
        let result = bounded(limit, &|| valid.load(Ordering::SeqCst), move || {
            worker.store(false, Ordering::SeqCst);
            let _ = stalled.recv_timeout(limit);
            Ok(Vec::new())
        });
        let _ = release.send(());
        assert_eq!(result, Err(Error::Replan));
    }

    #[test]
    fn failure_timeout_and_cancellation_never_return_late_answers() {
        let limit = Duration::from_secs(2);
        assert_eq!(
            bounded(limit, &|| true, || Err(Error::Unavailable)),
            Err(Error::Unavailable)
        );
        let (release, stalled) = mpsc::channel();
        let start = Instant::now();
        assert_eq!(
            bounded(Duration::from_millis(30), &|| true, move || {
                let _ = stalled.recv_timeout(limit);
                Ok(Vec::new())
            }),
            Err(Error::Unavailable)
        );
        assert!(start.elapsed() < limit);
        let _ = release.send(());
        let flag = cancellation();
        let signal = flag.clone();
        let (release, stalled) = mpsc::channel();
        let result = bounded(limit, &|| true, move || {
            signal.store(true, Ordering::SeqCst);
            let _ = stalled.recv_timeout(limit);
            Ok(Vec::new())
        });
        let (attempted, received) = mpsc::channel();
        let early = bounded(limit, &|| true, move || {
            let _ = attempted.send(());
            Ok(Vec::new())
        });
        assert!(received.try_recv().is_err());
        flag.store(false, Ordering::SeqCst);
        let _ = release.send(());
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(early, Err(Error::Cancelled));
    }
}
