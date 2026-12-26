//! Additional worker-side checks before using any supplied ports. The
//! watcher independently pins both namespace handles before sending input.
use super::*;

fn single_mapping(text: &str, id: u32) -> bool {
    let idstr = id.to_string();
    id != 0
        && text
            .split_ascii_whitespace()
            .eq([idstr.as_str(), idstr.as_str(), "1"])
}

fn loopback_only(text: &str) -> bool {
    let mut rows = text.lines().skip(2);
    rows.next()
        .and_then(|row| row.split_once(':'))
        .is_some_and(|(name, counters)| {
            name.trim() == "lo"
                && counters.split_ascii_whitespace().count() == 16
                && counters
                    .split_ascii_whitespace()
                    .all(|n| n.parse::<u64>().is_ok())
        })
        && rows.next().is_none()
}

pub(super) fn unreachable<T>(result: io::Result<T>) -> bool {
    matches!(result,Err(e) if e.kind()==io::ErrorKind::NetworkUnreachable)
}

#[test]
fn require_single_non_root_identity_and_only_loopback() {
    assert!(single_mapping("  1001      1001  1\n", 1001));
    for map in [
        "0 1001 1",
        "1001 0 1",
        "1001 1001 2",
        "1001 1001 1\n1002 1002 1",
        "",
    ] {
        assert!(!single_mapping(map, 1001));
    }
    assert!(!single_mapping("0 0 1", 0));
    let row = "   lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n";
    let single = format!("Inter-\n face\n{row}");
    assert!(loopback_only(&single));
    assert!(!loopback_only(&single.replace("lo:", "eth0:")));
    assert!(!loopback_only(&format!("{single}{row}")));
    assert!(!loopback_only("Inter-\n face\nlo:"));
}

#[test]
fn require_network_unreachable() {
    assert!(unreachable::<()>(Err(
        io::ErrorKind::NetworkUnreachable.into()
    )));
    assert!(!unreachable(Ok(())));
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::TimedOut,
        io::ErrorKind::AddrNotAvailable,
    ] {
        assert!(!unreachable::<()>(Err(kind.into())));
    }
}

#[cfg(target_os = "linux")]
pub(super) fn preflight() -> io::Result<()> {
    use rustix::fs;
    fn read(path: &str) -> io::Result<String> {
        let file = std::fs::File::open(path)?;
        if fs::fstatfs(&file)?.f_type != fs::PROC_SUPER_MAGIC {
            return refuse();
        }
        let mut data = String::new();
        file.take(4097).read_to_string(&mut data)?;
        if data.len() > 4096 {
            return refuse();
        }
        Ok(data)
    }
    if !single_mapping(&read("/proc/self/uid_map")?, process::geteuid().as_raw())
        || !single_mapping(&read("/proc/self/gid_map")?, process::getegid().as_raw())
        || !loopback_only(&read("/proc/self/net/dev")?)
    {
        return refuse();
    }
    // A datagram connect checks the route without sending a payload.
    for host in HOSTS {
        if !unreachable(datagram(host)?.connect((host, 9))) {
            return refuse();
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn wait_for_worker(
    child: &mut Child,
    watcher: &Watcher,
    start: Instant,
) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let identity = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let expected = identity(std::fs::metadata("/proc/self/exe")?);
    let path = format!("/proc/{}/exe", child.id());
    loop {
        watcher.check()?;
        if child.try_wait()?.is_some() {
            return refuse();
        }
        if start.elapsed() >= Duration::from_secs(2) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if std::fs::metadata(&path).is_ok_and(|m| identity(m) == expected) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
