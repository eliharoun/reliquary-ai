//! Source policy. URL resolution and authorisation belong to the transport.
//! A decision never opens a connection or switches to an alternative location.
use super::{Error, Response, Result, hex, hex_digest, paths};
use sha2::{Digest, Sha256};
use std::time::SystemTime;

#[derive(Default)]
pub struct Attempts {
    denied: bool,
    refreshed: bool,
    mismatch: bool,
    failures: u8,
}
#[derive(PartialEq, Debug)]
pub enum Decision {
    Denied,
    RefreshPinned,
    WaitMillis(u64),
    OfferOnly,
    Pause,
    RetryPinned,
    Stop,
    Resolve,
    Stream,
}
impl Attempts {
    pub fn progress(&mut self) {
        self.failures = 0;
    }
    pub fn mismatch(&mut self) -> Decision {
        if self.denied {
            return Decision::Denied;
        }
        if std::mem::replace(&mut self.mismatch, true) {
            Decision::Stop
        } else {
            Decision::RetryPinned
        }
    }
    /// expired_storage requires independent evidence from a pinned storage link.
    /// Status zero denotes connection failure before a response.
    pub fn decide(
        &mut self,
        status: u16,
        restricted: bool,
        expired_storage: bool,
        delay_seconds: Option<u64>,
        jitter_ms: u16,
    ) -> Decision {
        if self.denied || restricted || matches!(status, 407 | 451) {
            self.denied = true;
            return Decision::Denied;
        }
        if matches!(status, 401 | 403) {
            if expired_storage && !self.refreshed {
                self.refreshed = true;
                return Decision::RefreshPinned;
            }
            self.denied = true;
            return Decision::Denied;
        }
        match status {
            404 | 410 => Decision::OfferOnly,
            200 | 206 => Decision::Stream,
            416 => Decision::Resolve,
            0 | 408 | 429 | 500..=599 => {
                self.failures = self.failures.saturating_add(1);
                if self.failures >= 10 {
                    return Decision::Pause;
                }
                let wait =
                    (1u64 << (self.failures - 1)).min(60) * 1000 + u64::from(jitter_ms % 1000);
                // A delay that cannot be scheduled must never turn into an
                // earlier automatic retry, including on narrower host clocks.
                let Some(ms) = delay_seconds.unwrap_or(0).checked_mul(1000) else {
                    return Decision::Pause;
                };
                let delay = wait.max(ms);
                if std::time::Instant::now()
                    .checked_add(std::time::Duration::from_millis(delay))
                    .is_none()
                {
                    return Decision::Pause;
                }
                Decision::WaitMillis(delay)
            }
            _ => Decision::Stop,
        }
    }
}
pub fn retry_after(raw: &str, now: SystemTime) -> Option<u64> {
    if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
        // An overlong decimal is still a server throttle. Preserve it as
        // an unschedulable delay instead of treating the header as absent.
        return Some(raw.parse().unwrap_or(u64::MAX));
    }
    let d = httpdate::parse_http_date(raw)
        .ok()?
        .duration_since(now)
        .unwrap_or_default();
    Some(d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0)))
}
/// Compare SHA-256 over complete bytes. Explicit approval still binds a new plan.
pub fn alternative(
    reference: Option<&str>,
    observed: Option<&str>,
    approved: bool,
) -> Result<bool> {
    if !approved {
        return Err(Error::Replan);
    }
    match (reference, observed) {
        (Some(a), Some(b)) if hex(a, 64) && a == b => Ok(true),
        (Some(_), Some(_)) => Err(Error::Mismatch),
        (Some(_), None) => Err(Error::Replan),
        (None, _) => Ok(false),
    }
}

pub struct Direct {
    pub name: String,
    size: u64,
    reference: Option<String>,
}
impl Direct {
    pub fn new(name: &str, size: u64, limit: u64, reference: Option<String>) -> Result<Self> {
        if size == 0
            || size > limit
            || !paths::component(name)
            || reference.as_ref().is_some_and(|h| !hex(h, 64))
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            name: name.to_owned(),
            size,
            reference,
        })
    }
    /// Each invocation must be given a new unpublished sink. No range append or
    /// checkpoint reuse is allowed for an unpinned representation.
    pub fn receive(
        &self,
        mut response: Response<'_>,
        mut fresh: impl FnMut(u64, &[u8]) -> Result<()>,
    ) -> Result<String> {
        if response.restriction || matches!(response.status, 401 | 403 | 407 | 451) {
            return Err(Error::Restricted);
        }
        if response.status != 200
            || response.range.is_some()
            || response
                .encoding
                .as_deref()
                .is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        {
            return Err(Error::Invalid);
        }
        let mut pos = 0;
        let mut hash = Sha256::new();
        let mut buf = [0; 65536];
        while pos < self.size {
            let n = (self.size - pos).min(buf.len() as u64) as usize;
            let part = buf.get_mut(..n).ok_or(Error::Invalid)?;
            let count = response.body.read(part).map_err(|_| Error::Interrupted)?;
            if count == 0 {
                return Err(Error::Interrupted);
            }
            let block = part.get(..count).ok_or(Error::Invalid)?;
            fresh(pos, block)?;
            hash.update(block);
            pos += count as u64;
        }
        if response
            .body
            .read(&mut [0])
            .map_err(|_| Error::Interrupted)?
            != 0
        {
            return Err(Error::Invalid);
        }
        let digest = hex_digest(hash.finalize().into());
        if self.reference.as_ref().is_some_and(|h| h != &digest) {
            return Err(Error::Mismatch);
        }
        Ok(digest)
    }
}
