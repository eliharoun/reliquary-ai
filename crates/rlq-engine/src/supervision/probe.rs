//! Per-launch loopback controls. The worker accepts only four ephemeral
//! loopback ports over the watcher's short-lived pipe. No host or payload
//! is supplied by the caller. Require the platform-specific kernel outcome and live controls.
use super::*;
use crate::isolation::{Coverage, Evidence, Method};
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
fn no_inherited_channels() -> io::Result<()> {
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

fn restricted() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        standard_descriptors()?;
        if !std::fs::metadata("/dev/fd/0")?.file_type().is_fifo() {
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
    let worker =
        rlq_vault::fsx::trusted_worker_path().map_err(|_| io::ErrorKind::PermissionDenied)?;
    #[cfg(target_os = "macos")]
    let mut cmd = mac_server(spec, key, &worker)?;
    #[cfg(target_os = "linux")]
    let (boundary, mut cmd) = {
        let _ = key;
        (Boundary::new()?, namespace::native::command(&worker)?)
    };
    #[cfg(test)]
    cmd.args([
        "--ignored",
        "--exact",
        "supervision::tests::network_probe",
        "--nocapture",
    ]);
    #[cfg(not(test))]
    cmd.arg("--runtime-network-probe");
    let mut controls = Vec::new();
    let mut request = Vec::new();
    for host in HOSTS {
        watcher.check()?;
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
    let ipc = ProbeSocket::bind(&spec.cwd, spec.expected).map_err(|e| e.0)?;
    let mut client = UnixStream::connect(spec.cwd.join(ProbeSocket::NAME))?;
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
    let mut child = cmd
        .current_dir(&spec.cwd)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    #[cfg(target_os = "linux")]
    let mut connected = false;
    let status: io::Result<_> = (|| {
        #[cfg(target_os = "linux")]
        {
            let pid = child.id();
            boundary.wait(pid, || {
                watcher.check()?;
                if child.try_wait()?.is_some() {
                    return refuse();
                }
                Ok(())
            })?;
            // The helper can already have changed namespaces before exec.
            // Only release the ports to this same executable image.
            linux::wait_for_worker(&mut child, watcher, start)?;
            boundary.verify(pid)?;
        }
        child
            .stdin
            .take()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .write_all(&request)?;
        loop {
            watcher.check()?;
            #[cfg(target_os = "linux")]
            if !connected {
                connected = linux::acknowledge(&ipc, Pid::from_child(&child), &boundary)?;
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
    }
    #[cfg(target_os = "linux")]
    let (unrelated_ipc, resolver_result) = linux::observation(status?.code(), connected)?;
    #[cfg(target_os = "macos")]
    if status?.code() != Some(i32::from(DENIED)) {
        return refuse();
    }
    for control in controls {
        control.quiet()?;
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
    ipc.finish().map_err(|e| e.0)?;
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
        #[cfg(target_os = "macos")]
        method: Method::MacSandbox,
        #[cfg(target_os = "linux")]
        method: Method::Namespace,
        tcp4: Coverage::Blocked,
        tcp6: Coverage::Blocked,
        udp4: Coverage::Blocked,
        udp6: Coverage::Blocked,
        ..Evidence::untested(spec.application_offline)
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
