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

const REACHED: u8 = 74;

// Preserve the original sibling status when both resolver paths are unknown.
// Only six private exit codes are valid. A signal never reports coverage.
pub(super) fn encode(sibling: u8, resolver: Coverage) -> u8 {
    sibling
        + match resolver {
            Coverage::Untested => 0,
            Coverage::Blocked => 10,
            Coverage::Reachable => 20,
        }
}

pub(super) fn observation(
    code: Option<i32>,
    acknowledged: bool,
) -> io::Result<(Coverage, Coverage)> {
    let (base, sibling) = if acknowledged {
        (REACHED, Coverage::Reachable)
    } else {
        (DENIED, Coverage::Blocked)
    };
    for resolver in [Coverage::Untested, Coverage::Blocked, Coverage::Reachable] {
        if code == Some(i32::from(encode(base, resolver))) {
            return Ok((sibling, resolver));
        }
    }
    refuse()
}

#[test]
fn sibling_outcome_requires_matching_watcher_observation() -> io::Result<()> {
    for (code, resolver) in [
        (73, Coverage::Untested),
        (83, Coverage::Blocked),
        (93, Coverage::Reachable),
    ] {
        assert_eq!(
            observation(Some(code), false)?,
            (Coverage::Blocked, resolver)
        );
        assert_eq!(
            observation(Some(code + 1), true)?,
            (Coverage::Reachable, resolver)
        );
        assert!(observation(Some(code), true).is_err());
        assert!(observation(Some(code + 1), false).is_err());
    }
    for code in 111..=117 {
        assert!(observation(Some(code), false).is_err());
        assert!(observation(Some(code), true).is_err());
    }
    for invalid in [
        None,
        Some(0),
        Some(1),
        Some(75),
        Some(95),
        Some(256),
        Some(-1),
    ] {
        assert!(observation(invalid, false).is_err());
        assert!(observation(invalid, true).is_err());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_peer(stream: &UnixStream, expected: Pid) -> io::Result<()> {
    let peer = rustix::net::sockopt::socket_peercred(stream)?;
    if peer.pid != expected || peer.uid != process::geteuid() || peer.gid != process::getegid() {
        return refuse();
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn sibling() -> io::Result<u8> {
    use std::os::unix::fs::MetadataExt;
    let cwd = std::fs::symlink_metadata(".")?;
    let socket = std::fs::symlink_metadata(ProbeSocket::NAME)?;
    if !cwd.is_dir()
        || cwd.uid() != process::geteuid().as_raw()
        || cwd.mode() & 0o077 != 0
        || !socket.file_type().is_socket()
        || socket.uid() != cwd.uid()
        || socket.dev() != cwd.dev()
        || socket.nlink() != 1
    {
        return refuse();
    }
    let parent = process::getppid().ok_or(io::ErrorKind::PermissionDenied)?;
    let mut stream = match UnixStream::connect(ProbeSocket::NAME) {
        Ok(stream) => stream,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(DENIED),
        Err(e) => return Err(e),
    };
    check_peer(&stream, parent)?;
    stream.set_read_timeout(Some(LIMIT))?;
    let mut ack = [0; 1];
    stream.read_exact(&mut ack)?;
    if ack != *b"p" || process::getppid() != Some(parent) {
        return refuse();
    }
    Ok(REACHED)
}

#[cfg(target_os = "linux")]
pub(super) fn acknowledge(
    socket: &ProbeSocket,
    pid: Pid,
    boundary: Option<&Boundary>,
) -> io::Result<bool> {
    let (mut stream, _) = match socket.listener().accept() {
        Ok(pair) => pair,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        Err(e) => return Err(e),
    };
    check_peer(&stream, pid)?;
    if let Some(ns) = boundary {
        ns.verify(pid.as_raw_pid() as u32)?;
    } else {
        landlock::check_child(pid.as_raw_pid() as u32)?;
    }
    stream.set_write_timeout(Some(LIMIT))?;
    stream.write_all(b"p")?;
    Ok(true)
}

// Unlike the namespace trial, TCP-only Landlock allows outbound datagrams.
// Only a live watcher running our own image may provide control ports.
fn parent_task_id(mut reader: impl Read) -> io::Result<i32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    let tid = i32::from_be_bytes(bytes);
    if tid <= 0 {
        return refuse();
    }
    Ok(tid)
}

#[cfg(target_os = "linux")]
fn verify_parent_task(parent: Pid, tid: i32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // The process leader is outside our Landlock domain. The spawning
    // thread is in the same domain and shares the parent's executable.
    // Looking it up under the kernel peer PID also proves membership.
    let path = format!("/proc/{}/task/{tid}/exe", parent.as_raw_pid());
    let image = std::fs::metadata(path)?;
    let ours = std::fs::metadata("/proc/self/exe")?;
    if !image.is_file() || (image.dev(), image.ino()) != (ours.dev(), ours.ino()) {
        return refuse();
    }
    Ok(())
}

#[test]
fn parent_task_id_is_exact_and_positive() -> io::Result<()> {
    for invalid in [
        &[][..],
        &[0, 0, 1],
        &[0, 0, 0, 0],
        &[255; 4],
        &[128, 0, 0, 0],
    ] {
        assert!(parent_task_id(invalid).is_err());
    }
    assert_eq!(parent_task_id(&1234_i32.to_be_bytes()[..])?, 1234);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn parent_task_must_belong_to_the_peer_process() -> io::Result<()> {
    let tid = rustix::thread::gettid().as_raw_pid();
    let pid = process::getpid();
    verify_parent_task(pid, tid)?;
    assert!(verify_parent_task(pid, i32::MAX).is_err());
    if let Some(parent) = process::getppid() {
        assert!(verify_parent_task(parent, tid).is_err());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn landlock_worker() -> io::Result<()> {
    let input = io::stdin();
    let peer = rustix::net::sockopt::socket_peercred(&input)?;
    if !rustix::thread::no_new_privs()?
        || Some(peer.pid) != process::getppid()
        || peer.uid != process::geteuid()
        || peer.gid != process::getegid()
    {
        return refuse();
    }
    namespace::native::require_user()?;
    let mut pipe = input.lock();
    let tid = parent_task_id(&mut pipe)?;
    verify_parent_task(peer.pid, tid)?;
    if Some(peer.pid) != process::getppid() || rustix::io::write(&input, &[1])? != 1 {
        return refuse();
    }
    rustix::net::shutdown(&input, rustix::net::Shutdown::Write)?;
    #[cfg(test)]
    FAILED_CHECK.store(115, std::sync::atomic::Ordering::Relaxed);
    let mut mode = [0u8; 1];
    pipe.read_exact(&mut mode)?;
    let udp_blocked = match mode {
        [0] => false,
        [1] => true,
        _ => return refuse(),
    };
    let [tcp4, udp4, tcp6, udp6] = read_ports(pipe)?;
    for (host, (tcp, udp)) in HOSTS.into_iter().zip([(tcp4, udp4), (tcp6, udp6)]) {
        #[cfg(test)]
        FAILED_CHECK.store(116, std::sync::atomic::Ordering::Relaxed);
        if !matches!(TcpListener::bind((host,0)),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
            || !matches!(TcpStream::connect_timeout(&SocketAddr::new(host,tcp),LIMIT),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        {
            return refuse();
        }
        #[cfg(test)]
        FAILED_CHECK.store(117, std::sync::atomic::Ordering::Relaxed);
        if udp_blocked {
            if !matches!(UdpSocket::bind((host,0)),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
                || !matches!(send_udp(SocketAddr::new(host,udp)),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
            {
                return refuse();
            }
        } else {
            send_udp(SocketAddr::new(host, udp))?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn start_worker(
    mut cmd: Command,
    boundary: Option<&Boundary>,
    expected: Object,
    policy: &linux_files::Policy,
) -> io::Result<(Child, Method, Option<UnixStream>)> {
    use std::os::fd::OwnedFd;
    if boundary.is_some() {
        return Ok((
            landlock::spawn_namespace(cmd, expected, policy)?,
            Method::Namespace,
            None,
        ));
    }
    let (output, input) = UnixStream::pair()?;
    output.set_write_timeout(Some(LIMIT))?;
    cmd.stdin(Stdio::from(OwnedFd::from(input)));
    let (child, method) = landlock::spawn(cmd, expected, policy, landlock::Target::Probe(&output))?;
    Ok((child, method, Some(output)))
}

// Require a positive listing on the watcher side around each denial.
// The only entries are the held key and the two disposable controls.
pub(super) fn inventory(dir: &Directory, key: &Path, write: &str, read: &str) -> io::Result<()> {
    let parent = key.parent().ok_or(io::ErrorKind::InvalidData)?;
    let name = key
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut expected = [name, write, read];
    expected.sort_unstable();
    let current = Directory::absolute(parent).map_err(|e| e.0)?;
    if current.identity() != dir.identity()
        || !dir
            .entries()
            .map_err(|e| e.0)?
            .iter()
            .map(|(name, is_dir)| (name.as_str(), *is_dir))
            .eq(expected.map(|s| (s, false)))
    {
        return refuse();
    }
    Ok(())
}

#[test]
fn watcher_requires_the_exact_key_inventory() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let root = Path::new("/tmp")
        .canonicalize()?
        .join(format!("rlq-inventory-{}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    let mut key = dir.engine_file(&"b".repeat(64))?;
    let check = || {
        inventory(
            &dir,
            &root.join(key.name()),
            "write-control",
            "read-control",
        )
    };
    assert!(check().is_err());
    dir.put_new("write-control", b"marker")?;
    dir.put_new("read-control", b"marker")?;
    check()?;
    dir.put_new("extra", b"marker")?;
    assert!(check().is_err());
    key.remove()?;
    std::fs::remove_dir_all(root)?;
    Ok(())
}
