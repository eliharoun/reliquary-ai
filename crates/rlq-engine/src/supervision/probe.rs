//! Per-launch loopback controls. The worker accepts only four ephemeral
//! loopback ports over the watcher's short-lived pipe. No host or payload
//! is supplied by the caller. Require the platform-specific kernel outcome and live controls.
use super::*;
#[cfg(target_os = "macos")]
#[path = "quantizer_probe.rs"]
mod quantizer;
use crate::isolation::{Coverage, Evidence, Method};
#[cfg(target_os = "macos")]
pub use quantizer::quantizer_probe_exit;
#[cfg(target_os = "macos")]
pub(crate) use quantizer::{
    QuantizerSizing, check_quantizer, check_quantizer_output, check_quantizer_parent,
};
use rlq_vault::fsx::ProbeSocket;

#[cfg(any(test, target_os = "linux"))]
#[path = "probe_linux.rs"]
mod linux;
#[cfg(any(test, target_os = "linux"))]
#[path = "resolver_linux.rs"]
mod resolver_linux;

#[cfg(target_os = "linux")]
const MIN_PORT: u16 = 32768;
#[cfg(target_os = "macos")]
const MIN_PORT: u16 = 49152;
use rustix::net::{AddressFamily, SocketType, socket};
use std::os::unix::net::UnixStream;
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::Path,
};

const HOSTS: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::LOCALHOST),
    IpAddr::V6(Ipv6Addr::LOCALHOST),
];
const LIMIT: Duration = Duration::from_millis(500);
const DENIED: u8 = 73;
fn refuse<T>() -> io::Result<T> {
    Err(io::ErrorKind::PermissionDenied.into())
}
#[cfg(target_os = "linux")]
use linux::unreachable as blocked;
#[cfg(target_os = "macos")]
fn blocked<T>(attempt: io::Result<T>) -> bool {
    matches!(attempt,Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
}

fn datagram(host: IpAddr) -> io::Result<UdpSocket> {
    // Use the same unbound socket in both processes. Testing bind alone
    // would miss a policy allowing outbound datagrams.
    let family = if host.is_ipv4() {
        AddressFamily::INET
    } else {
        AddressFamily::INET6
    };
    let client = UdpSocket::from(socket(family, SocketType::DGRAM, None)?);
    client.set_write_timeout(Some(LIMIT))?;
    Ok(client)
}
fn send_udp(endpoint: SocketAddr) -> io::Result<UdpSocket> {
    let client = datagram(endpoint.ip())?;
    if client.send_to(b"rlq", endpoint)? != 3 {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(client)
}

// The dedicated watcher starts with standard I/O only. Bound its open
// descriptors before exec so the worker can check every possible inherited
// slot without granting it directory listing access to /dev/fd.
const FD_LIMIT: i32 = 256;

pub(super) fn bounded_descriptors() -> io::Result<()> {
    let directory = rustix::fs::Dir::new(std::fs::File::open("/dev/fd")?)?;
    for entry in directory {
        let entry = entry?;
        let name = entry
            .file_name()
            .to_str()
            .map_err(|_| io::ErrorKind::InvalidData)?;
        if !matches!(name, "." | "..")
            && !name
                .parse::<i32>()
                .is_ok_and(|fd| (0..FD_LIMIT).contains(&fd))
        {
            return refuse();
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn no_inherited_channels() -> io::Result<()> {
    for fd in 3..FD_LIMIT {
        // A sandbox denial or an unavailable descriptor filesystem gives
        // no evidence of closure. Require the kernel's bad-descriptor error.
        if !matches!(std::fs::metadata(format!("/dev/fd/{fd}")),
            Err(e) if e.raw_os_error()==Some(Errno::BADF.raw_os_error()))
        {
            return refuse();
        }
    }
    Ok(())
}

// Check the system resolver's local IPC path, never submit a query.
// A missing service, queued connection or timeout is inconclusive.
fn resolver_socket() -> io::Result<UnixStream> {
    let stream = UnixStream::from(socket(AddressFamily::UNIX, SocketType::STREAM, None)?);
    stream.set_nonblocking(true)?;
    Ok(stream)
}
#[cfg(target_os = "macos")]
fn resolver_connect(stream: &UnixStream) -> io::Result<()> {
    let path = rustix::net::SocketAddrUnix::new("/private/var/run/mDNSResponder")?;
    rustix::net::connect(stream, &path)?;
    Ok(())
}

fn read_ports(mut pipe: impl Read) -> io::Result<[u16; 4]> {
    let mut bytes = [0; 8];
    pipe.read_exact(&mut bytes)?;
    if pipe.read(&mut [0])? != 0 {
        return refuse();
    }
    let [a, b, c, d, e, f, g, h] = bytes;
    let ports = [[a, b], [c, d], [e, f], [g, h]].map(u16::from_be_bytes);
    if ports.iter().any(|&p| p < MIN_PORT) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(ports)
}

#[test]
fn worker_requires_exactly_four_high_ports() -> io::Result<()> {
    let ports = [MIN_PORT, 50000, 55555, u16::MAX];
    let valid = ports.map(u16::to_be_bytes).concat();
    assert_eq!(read_ports(valid.as_slice())?, ports);
    for len in 0..valid.len() {
        assert!(read_ports(valid.get(..len).ok_or(io::ErrorKind::InvalidData)?).is_err());
    }
    let mut trailing = valid.clone();
    trailing.push(0);
    assert!(read_ports(trailing.as_slice()).is_err());
    for i in 0..4 {
        let mut wrong = ports;
        *wrong.get_mut(i).ok_or(io::ErrorKind::InvalidData)? = MIN_PORT - 1;
        assert!(read_ports(wrong.map(u16::to_be_bytes).concat().as_slice()).is_err());
    }
    Ok(())
}

// The fixture worker has no output channels. Use only failure codes
// outside the six accepted observations. Production always returns 1.
#[cfg(all(test, target_os = "linux"))]
static FAILED_CHECK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(111);

#[cfg(any(test, target_os = "linux"))]
pub(super) fn identify_spawner(mut stream: &UnixStream, tid: Pid) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(&tid.as_raw_pid().to_be_bytes())?;
    let mut ack = [0];
    stream.read_exact(&mut ack)?;
    if ack != [1] || stream.read(&mut ack)? != 0 {
        return refuse();
    }
    Ok(())
}

#[test]
fn spawner_requires_one_ack_and_preserves_request_direction() -> io::Result<()> {
    for reply in [&[][..], &[0], &[1, 1], &[1]] {
        let (mut parent, mut worker) = UnixStream::pair()?;
        worker.write_all(reply)?;
        worker.shutdown(std::net::Shutdown::Write)?;
        let id = process::getpid();
        assert_eq!(identify_spawner(&parent, id).is_ok(), reply == [1]);
        parent.write_all(b"request")?;
        parent.shutdown(std::net::Shutdown::Write)?;
        let mut message = vec![];
        worker.read_to_end(&mut message)?;
        assert_eq!(
            message,
            [id.as_raw_pid().to_be_bytes().as_slice(), b"request"].concat()
        );
    }
    Ok(())
}

fn restricted() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        standard_descriptors()?;
        if !rustix::thread::no_new_privs()? {
            return refuse();
        }
        #[cfg(test)]
        FAILED_CHECK.store(112, std::sync::atomic::Ordering::Relaxed);
        Directory::restricted_worker_controls().map_err(|e| e.0)?;
        #[cfg(test)]
        FAILED_CHECK.store(113, std::sync::atomic::Ordering::Relaxed);
        let mut listing = std::fs::read_dir(".")?;
        if !matches!(listing.next().transpose()?, Some(entry) if entry.file_name()==ProbeSocket::NAME)
            || listing.next().is_some()
        {
            return refuse();
        }
        drop(listing);
        if !matches!(std::fs::read_dir(".."), Err(e) if e.kind()==io::ErrorKind::PermissionDenied) {
            return refuse();
        }
        let channel = std::fs::metadata("/dev/fd/0")?.file_type();
        if channel.is_socket() {
            #[cfg(test)]
            FAILED_CHECK.store(114, std::sync::atomic::Ordering::Relaxed);
            return linux::landlock_worker();
        }
        if !channel.is_fifo() {
            return refuse();
        }
        linux::preflight()?;
    }
    #[cfg(target_os = "macos")]
    {
        no_inherited_channels()?;
        if !std::fs::metadata("/dev/fd/0")?.file_type().is_fifo()
            || !blocked(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        {
            return refuse();
        }
    }
    let ports = read_ports(io::stdin().lock())?;
    #[cfg(target_os = "macos")]
    {
        if !blocked(UnixStream::connect(ProbeSocket::NAME)) {
            return refuse();
        }
        let resolver = resolver_socket()?;
        if !blocked(resolver_connect(&resolver)) {
            return refuse();
        }
    }
    let [tcp4, udp4, tcp6, udp6] = ports;
    for (host, (tcp, udp)) in HOSTS.into_iter().zip([(tcp4, udp4), (tcp6, udp6)]) {
        let tcp = SocketAddr::new(host, tcp);
        let udp = SocketAddr::new(host, udp);
        if !blocked(TcpStream::connect_timeout(&tcp, LIMIT)) || !blocked(send_udp(udp)) {
            return refuse();
        }
    }
    Ok(())
}

#[doc(hidden)]
pub fn network_probe_exit() -> u8 {
    if restricted().is_err() {
        #[cfg(all(test, target_os = "linux"))]
        return FAILED_CHECK.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(all(test, target_os = "linux")))]
        return 1;
    }
    #[cfg(target_os = "macos")]
    {
        DENIED
    }
    #[cfg(target_os = "linux")]
    {
        linux::sibling()
            .map(|s| linux::encode(s, resolver_linux::worker()))
            .unwrap_or(1)
    }
}

struct Control {
    stream: TcpListener,
    datagram: UdpSocket,
}
impl Control {
    fn bind(host: IpAddr) -> io::Result<Self> {
        let stream = TcpListener::bind((host, 0))?;
        let datagram = UdpSocket::bind((host, 0))?;
        stream.set_nonblocking(true)?;
        datagram.set_read_timeout(Some(LIMIT))?;
        let client = TcpStream::connect_timeout(&stream.local_addr()?, LIMIT)?;
        let mut fds = [PollFd::new(&stream, PollFlags::IN)];
        if poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 500_000_000,
            }),
        )? != 1
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let (_peer, source) = stream.accept()?;
        if source != client.local_addr()? {
            return refuse();
        }
        let sender = send_udp(datagram.local_addr()?)?;
        let mut data = [0; 4];
        let (count, source) = datagram.recv_from(&mut data)?;
        if source.ip() != host
            || source.port() != sender.local_addr()?.port()
            || count != 3
            || data.get(..3) != Some(b"rlq")
        {
            return refuse();
        }
        datagram.set_nonblocking(true)?;
        let control = Self { stream, datagram };
        control.quiet()?;
        Ok(control)
    }
    fn pending(&self, nanos: i64) -> io::Result<bool> {
        let mut fds = [
            PollFd::new(&self.stream, PollFlags::IN),
            PollFd::new(&self.datagram, PollFlags::IN),
        ];
        Ok(poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: nanos,
            }),
        )? != 0)
    }
    fn finish(&self, udp: Coverage) -> io::Result<()> {
        if udp == Coverage::Reachable {
            if !self.pending(500_000_000)? {
                return refuse();
            }
            let mut data = [0; 4];
            let (count, source) = self.datagram.recv_from(&mut data)?;
            if source.ip() != self.datagram.local_addr()?.ip()
                || count != 3
                || data.get(..3) != Some(b"rlq")
            {
                return refuse();
            }
        }
        // A successful send can precede local delivery. Give late packets
        // a bounded observation window and reject any extra event.
        if udp == Coverage::Untested || self.pending(25_000_000)? {
            return refuse();
        }
        self.quiet()
    }
    fn quiet(&self) -> io::Result<()> {
        if !matches!(self.stream.accept(),Err(e) if e.kind()==io::ErrorKind::WouldBlock)
            || !matches!(self.datagram.recv_from(&mut [0;4]),Err(e) if e.kind()==io::ErrorKind::WouldBlock)
        {
            return refuse();
        }
        Ok(())
    }
}

pub(super) fn check(watcher: &Watcher, spec: &Launch, key: &Path) -> io::Result<Evidence> {
    #[cfg(all(test, target_os = "linux"))]
    if spec.lifecycle_only {
        return Ok(Evidence::untested(spec.application_offline));
    }
    #[cfg(target_os = "macos")]
    {
        let worker = rlq_vault::fsx::trusted_worker_path().map_err(|e| e.0)?;
        exercise(
            mac_server(spec, key, &worker)?,
            &spec.cwd,
            spec.expected,
            spec.application_offline,
            None,
            || watcher.check(),
        )
    }
    #[cfg(target_os = "linux")]
    exercise(watcher, spec, key)
}

fn exercise(
    #[cfg(target_os = "linux")] watcher: &Watcher,
    #[cfg(target_os = "linux")] spec: &Launch,
    #[cfg(target_os = "linux")] key: &Path,
    #[cfg(target_os = "macos")] mut cmd: Command,
    #[cfg(target_os = "macos")] cwd: &Path,
    #[cfg(target_os = "macos")] expected: Object,
    #[cfg(target_os = "macos")] application_offline: bool,
    #[cfg(target_os = "macos")] sizing_request: Option<&str>,
    #[cfg(target_os = "macos")] mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Evidence> {
    #[cfg(target_os = "macos")]
    let sizing = sizing_request.is_some();
    #[cfg(target_os = "linux")]
    let (cwd, expected, application_offline, sizing, check) = (
        &spec.cwd,
        spec.expected,
        spec.application_offline,
        false,
        || watcher.check(),
    );
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("worker-path");
    #[cfg(target_os = "linux")]
    let worker =
        rlq_vault::fsx::trusted_worker_path().map_err(|_| io::ErrorKind::PermissionDenied)?;
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("file-controls");
    #[cfg(target_os = "linux")]
    let (keys, mut write_control, mut read_control) = {
        let dir = Directory::absolute(key.parent().ok_or(io::ErrorKind::PermissionDenied)?)
            .map_err(|e| e.0)?;
        if dir.identity() != spec.keys {
            return refuse();
        }
        let control = dir.write_control().map_err(|e| e.0)?;
        if dir.write_control_denied().map_err(|e| e.0)? {
            return refuse();
        }
        let read = dir.read_control().map_err(|e| e.0)?;
        read.read(&dir).map_err(|e| e.0)?;
        linux::inventory(&dir, key, control.name(), read.name())?;
        (dir, control, read)
    };
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("worker-policy");
    #[cfg(target_os = "linux")]
    let policy = linux_files::Policy::worker(
        &worker,
        &key.with_file_name(write_control.name()),
        &write_control,
    )?;
    #[cfg(target_os = "linux")]
    let (boundary, mut cmd) = spec.restricted_command(&worker, &policy)?;
    if !sizing {
        #[cfg(test)]
        cmd.args([
            "--ignored",
            "--exact",
            "supervision::tests::network_probe",
            "--nocapture",
        ]);
        #[cfg(not(test))]
        cmd.arg("--runtime-network-probe");
    }
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("socket-controls");
    let mut controls = Vec::new();
    let mut request = Vec::new();
    for host in HOSTS {
        check()?;
        let control = Control::bind(host)?;
        for address in [control.stream.local_addr()?, control.datagram.local_addr()?] {
            if address.port() < MIN_PORT {
                return refuse();
            }
            request.extend_from_slice(&address.port().to_be_bytes());
        }
        controls.push(control);
    }
    #[cfg(target_os = "macos")]
    resolver_connect(&resolver_socket()?)?;
    #[cfg(target_os = "linux")]
    let resolvers = resolver_linux::Controls::start();
    let ipc = ProbeSocket::bind(cwd, expected).map_err(|e| e.0)?;
    #[cfg(target_os = "macos")]
    let files = if sizing {
        Some(quantizer::Controls::create(cwd, expected)?)
    } else {
        None
    };
    let mut client = UnixStream::connect(cwd.join(ProbeSocket::NAME))?;
    client.set_write_timeout(Some(LIMIT))?;
    client.write_all(b"rlq")?;
    let (mut peer, _) = ipc.listener().accept()?;
    peer.set_read_timeout(Some(LIMIT))?;
    let mut bytes = [0; 3];
    peer.read_exact(&mut bytes)?;
    if bytes != *b"rlq" {
        return refuse();
    }
    // Keep both ends of a proven working channel open across exec.
    // The restricted worker must see neither end.
    for socket in [&client, &peer] {
        use std::os::fd::AsRawFd;
        let fd = socket.as_raw_fd();
        if !(3..FD_LIMIT).contains(&fd)
            || !std::fs::metadata(format!("/dev/fd/{fd}"))?
                .file_type()
                .is_socket()
            || !rustix::io::fcntl_getfd(socket)?.contains(rustix::io::FdFlags::CLOEXEC)
        {
            return refuse();
        }
    }
    bounded_descriptors()?;
    cmd.current_dir(cwd)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "macos")]
    let bound = sizing_request.filter(|request| !request.is_empty());
    #[cfg(target_os = "macos")]
    if let Some(request) = bound {
        cmd.env(quantizer::REQUEST, request);
    }
    #[cfg(target_os = "macos")]
    let (mut child, method) = (cmd.spawn()?, Method::MacSandbox);
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("worker-spawn");
    #[cfg(target_os = "linux")]
    let (mut child, method, channel) =
        linux::start_worker(cmd, boundary.as_ref(), expected, &policy)?;
    let udp = if method == Method::LandlockTcp {
        Coverage::Reachable
    } else {
        Coverage::Blocked
    };
    let start = Instant::now();
    #[cfg(target_os = "linux")]
    let mut connected = false;
    let status: io::Result<_> = (|| {
        #[cfg(target_os = "linux")]
        {
            let pid = child.id();
            if let Some(ns) = &boundary {
                ns.wait(pid, || {
                    check()?;
                    if child.try_wait()?.is_some() {
                        return refuse();
                    }
                    Ok(())
                })?;
            }
            #[cfg(test)]
            super::tests::landlock_phase("worker-identity");
            linux::wait_for_worker(&mut child, watcher, start)?;
            if let Some(ns) = &boundary {
                ns.verify(pid)?;
                #[cfg(test)]
                super::tests::landlock_phase("namespace-ready");
            } else {
                landlock::check_child(pid)?;
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(mut stream) = channel {
            stream.write_all(&[u8::from(udp == Coverage::Blocked)])?;
            stream.write_all(&request)?;
            stream.shutdown(std::net::Shutdown::Write)?;
        } else {
            child
                .stdin
                .take()
                .ok_or(io::ErrorKind::BrokenPipe)?
                .write_all(&request)?;
        }
        #[cfg(target_os = "macos")]
        child
            .stdin
            .take()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .write_all(&request)?;
        loop {
            check()?;
            #[cfg(target_os = "linux")]
            if !connected {
                connected = linux::acknowledge(&ipc, Pid::from_child(&child), boundary.as_ref())?;
            }
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })();
    if status.is_err() {
        let _ = child.kill();
        child.wait()?;
        #[cfg(all(test, target_os = "linux"))]
        if boundary.is_some() && child.try_wait()?.is_some_and(|s| s.code() == Some(1)) {
            super::tests::namespace_helper_refused();
        }
    }
    #[cfg(all(test, target_os = "linux"))]
    if let Ok(result) = &status {
        let label = match result.code() {
            Some(111) => "worker-descriptors",
            Some(112) => "worker-controls",
            Some(113) => "worker-directory",
            Some(114) => "worker-peer",
            Some(115) => "worker-request",
            Some(116) => "worker-tcp",
            Some(117) => "worker-udp",
            Some(1) => "worker-ipc",
            _ => "worker-result",
        };
        super::tests::landlock_phase(label);
    }
    #[cfg(target_os = "linux")]
    let (unrelated_ipc, resolver_result) = linux::observation(status?.code(), connected)?;
    #[cfg(target_os = "macos")]
    if status?.code()
        != Some(i32::from(if bound.is_some() {
            quantizer::BOUND
        } else {
            DENIED
        }))
    {
        return refuse();
    }
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("socket-observation");
    for control in controls {
        control.finish(udp)?;
    }
    if !matches!(ipc.listener().accept(),Err(e) if e.kind()==io::ErrorKind::WouldBlock) {
        return refuse();
    }
    peer.set_write_timeout(Some(LIMIT))?;
    peer.write_all(b"ok")?;
    client.set_read_timeout(Some(LIMIT))?;
    let mut reply = [0; 2];
    client.read_exact(&mut reply)?;
    if reply != *b"ok" {
        return refuse();
    }
    #[cfg(target_os = "macos")]
    if let Some(files) = files {
        files.finish()?;
    }
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("probe-cleanup");
    ipc.finish().map_err(|e| e.0)?;
    #[cfg(target_os = "linux")]
    {
        if keys.write_control_denied().map_err(|e| e.0)? {
            return refuse();
        }
        linux::inventory(&keys, key, write_control.name(), read_control.name())?;
        read_control.read(&keys).map_err(|e| e.0)?;
        read_control.remove().map_err(|e| e.0)?;
        write_control.remove().map_err(|e| e.0)?;
    }
    #[cfg(all(test, target_os = "linux"))]
    super::tests::landlock_phase("server-review");
    Ok(Evidence {
        #[cfg(target_os = "macos")]
        resolver_socket: Coverage::Blocked,
        #[cfg(target_os = "linux")]
        resolver_socket: resolvers.finish(resolver_result),
        #[cfg(target_os = "macos")]
        unrelated_ipc: Coverage::Blocked,
        #[cfg(target_os = "linux")]
        unrelated_ipc,
        inherited: Coverage::Blocked,
        method,
        tcp4: Coverage::Blocked,
        tcp6: Coverage::Blocked,
        udp4: udp,
        udp6: udp,
        ..Evidence::untested(application_offline)
    })
}

#[cfg(target_os = "macos")]
#[test]
fn uncertain_results_do_not_establish_denial() {
    assert!(!blocked(Ok(())));
    for kind in [
        io::ErrorKind::TimedOut,
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::NetworkUnreachable,
    ] {
        assert!(!blocked::<()>(Err(kind.into())));
    }
    assert!(blocked::<()>(refuse()));
}

#[test]
#[ignore = "requires disposable IPv4 and IPv6 loopback sockets"]
fn socket_policy_udp_observation_matches_the_expected_layer() -> io::Result<()> {
    for host in HOSTS {
        let control = Control::bind(host)?;
        assert!(control.finish(Coverage::Reachable).is_err());
        control.finish(Coverage::Blocked)?;
        let addr = control.datagram.local_addr()?;
        send_udp(addr)?;
        control.finish(Coverage::Reachable)?;
        send_udp(addr)?;
        assert!(control.finish(Coverage::Blocked).is_err());
        let duplicate = Control::bind(host)?;
        send_udp(duplicate.datagram.local_addr()?)?;
        send_udp(duplicate.datagram.local_addr()?)?;
        assert!(duplicate.finish(Coverage::Reachable).is_err());
        let malformed = Control::bind(host)?;
        let sender = datagram(host)?;
        sender.send_to(b"bad", malformed.datagram.local_addr()?)?;
        assert!(malformed.finish(Coverage::Reachable).is_err());
    }
    Ok(())
}
