//! The anonymous stdout socket changes from a fixed-length proof exchange to
//! the engine relay. The sole pipe writer remains with the owner until stop.
use super::{channel as fault, *};

pub(in crate::local::diagnostic) struct Handle {
    child: Child,
    failed: bool,
    reaped: bool,
}

impl Handle {
    fn new(child: Child) -> Self {
        Self {
            child,
            failed: false,
            reaped: false,
        }
    }

    pub(in crate::local::diagnostic) fn live(&mut self) -> bool {
        if self.failed || self.reaped || self.child.stdin.is_none() {
            return false;
        }
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                self.reaped = true;
                self.failed = !status.success();
                self.cancel();
                false
            }
            Err(_) => {
                self.failed = true;
                self.cancel();
                false
            }
        }
    }

    pub(in crate::local::diagnostic) fn cancel(&mut self) {
        drop(self.child.stdin.take());
    }

    pub(in crate::local::diagnostic) fn stop(&mut self) -> Result<()> {
        self.cancel();
        if !self.reaped {
            match self.child.wait() {
                Ok(status) => {
                    self.reaped = true;
                    self.failed |= !status.success();
                }
                Err(_) => self.failed = true,
            }
        }
        if self.failed {
            Err(Fault::Restricted)
        } else {
            Ok(())
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Handshake<'a> {
    socket: &'a UnixStream,
    handle: &'a mut Handle,
    live: &'a dyn Fn() -> bool,
    started: Instant,
}

impl Handshake<'_> {
    fn check(&mut self) -> Result<()> {
        if !(self.live)() {
            return Err(Fault::Cancelled);
        }
        if self.started.elapsed() >= Duration::from_secs(LIFETIME as u64) {
            return Err(Fault::Expired);
        }
        if !self.handle.live() {
            return Err(Fault::Restricted);
        }
        Ok(())
    }

    // Avoid moving the owner's callback to another thread. A stalled read
    // cannot delay cancellation until the socket's normal approval deadline.
    fn transfer(
        &mut self,
        length: usize,
        mut io: impl FnMut(usize) -> io::Result<usize>,
    ) -> Result<()> {
        let mut offset = 0;
        while offset < length {
            self.check()?;
            match io(offset) {
                Ok(0) => return Err(Fault::Restricted),
                Ok(n) => {
                    offset = offset
                        .checked_add(n)
                        .filter(|n| *n <= length)
                        .ok_or(Fault::Invalid)?
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(fault(e)),
            }
        }
        self.check()
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let mut socket = self.socket;
        self.transfer(bytes.len(), |offset| {
            socket.write(bytes.get(offset..).ok_or(io::ErrorKind::InvalidInput)?)
        })
    }

    fn prove(
        &mut self,
        grant: Grant<'_>,
        request: &impl serde::Serialize,
        confirm: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.socket.set_nonblocking(true).map_err(fault)?;
        let mut frame = Vec::new();
        send(&mut frame, request)?;
        self.write(&frame)?;
        let mut socket = self.socket;
        let mut nonce = [0; 64];
        self.transfer(nonce.len(), |offset| {
            socket.read(nonce.get_mut(offset..).ok_or(io::ErrorKind::InvalidInput)?)
        })?;
        let key = DiagnosticKey::generate().map_err(fault)?;
        let bound = grant.purpose.binding(
            process::id(),
            self.handle.child.id(),
            &nonce,
            grant.hash,
            &key.fingerprint(),
        )?;
        let local = grant.cx.local(false)?.ok_or(Fault::Changed)?;
        confirm()?;
        self.check()?;
        let proof = local.sign_diagnostic(&bound)?;
        local.verify_diagnostic(grant.signer, &bound, &proof)?;
        local.verify()?;
        confirm()?;
        self.write(&proof)?;
        // The credential is the only data ever written to this empty pipe.
        key.provision(self.handle.child.stdin.as_mut().ok_or(Fault::Restricted)?)
            .map_err(fault)?;
        self.socket.set_nonblocking(false).map_err(fault)?;
        self.check()
    }
}

pub(in crate::local::diagnostic) fn open(
    cx: &Context,
    signer: &str,
    hash: &str,
    request: &impl serde::Serialize,
    live: &dyn Fn() -> bool,
    confirm: impl Fn() -> Result<()>,
) -> Result<(UnixStream, Handle)> {
    offline_policy(cx, hash)?;
    if !live() {
        return Err(Fault::Cancelled);
    }
    let (socket, peer) = UnixStream::pair().map_err(fault)?;
    #[cfg(target_os = "linux")]
    let executable = PathBuf::from("/proc/self/exe");
    #[cfg(target_os = "macos")]
    let executable = rlq_vault::fsx::trusted_worker_path()?;
    confirm()?;
    if !live() {
        return Err(Fault::Cancelled);
    }
    let child = Command::new(executable)
        .arg(Purpose::Relay.switch())
        .env_clear()
        .env("RELIQUARY_OFFLINE", "1")
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
        .stderr(Stdio::null())
        .spawn()
        .map_err(fault)?;
    let mut handle = Handle::new(child);
    let result = Handshake {
        socket: &socket,
        handle: &mut handle,
        live,
        started: Instant::now(),
    }
    .prove(
        Grant {
            purpose: Purpose::Relay,
            cx,
            signer,
            hash,
        },
        request,
        confirm,
    );
    if let Err(error) = result {
        handle.cancel();
        let _ = socket.shutdown(Shutdown::Both);
        return Err(error);
    }
    Ok((socket, handle))
}

pub(in crate::local::diagnostic) fn channel<Q: serde::de::DeserializeOwned>()
-> Result<(UnixStream, Q)> {
    serving_channel()
}

pub(in crate::local::diagnostic) fn authenticate(
    mut socket: UnixStream,
    cx: &Context,
    signer: &str,
    parent: u32,
    hash: &str,
) -> Result<Watcher> {
    offline_policy(cx, hash)?;
    socket
        .set_read_timeout(Some(Duration::from_secs(300)))
        .map_err(fault)?;
    let challenge = DiagnosticKey::generate().map_err(fault)?.fingerprint();
    let nonce: &[u8; 64] = challenge
        .as_bytes()
        .try_into()
        .map_err(|_| Fault::Invalid)?;
    socket.write_all(nonce).map_err(fault)?;
    let mut proof = [0; 64];
    socket.read_exact(&mut proof).map_err(fault)?;
    // No EOF or buffering: the next byte belongs to the engine. Reset the
    // shared socket options and close the duplicate before arming the watcher.
    socket.set_read_timeout(None).map_err(fault)?;
    socket.set_write_timeout(None).map_err(fault)?;
    drop(socket);
    let watcher = Watcher::arm(parent).map_err(fault)?;
    let bound = Purpose::Relay.binding(
        parent,
        process::id(),
        nonce,
        hash,
        &watcher.credential_fingerprint(),
    )?;
    cx.local(false)?
        .ok_or(Fault::Changed)?
        .verify_diagnostic(signer, &bound, &proof)?;
    watcher.ensure_owner().map_err(fault)?;
    Ok(watcher)
}

#[test]
fn relay_private_channel() -> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_TEST_RELAY_CHILD";
    let hash = records::digest(b"inert relay plan");
    if let Ok(case) = std::env::var(CHILD) {
        control().map_err(|f| format!("{f:?}"))?.write_all(&[255])?;
        let (mut socket, (home, parent, signer)) =
            channel::<(PathBuf, u32, String)>().map_err(|f| format!("{f:?}"))?;
        if case == "stalled" {
            assert_eq!(socket.read(&mut [0])?, 0);
            process::exit(0);
        }
        let cx = Context::new(home.clone(), home.with_file_name("vault"), true)
            .map_err(|f| format!("{f:?}"))?;
        let authorization = authenticate(socket, &cx, &signer, parent, &hash);
        if case == "cross-purpose" {
            assert!(authorization.is_err());
            control()
                .map_err(|f| format!("{f:?}"))?
                .write_all(b"denied")?;
            process::exit(0);
        }
        let watcher = authorization.map_err(|f| format!("{f:?}"))?;
        let mut socket = control().map_err(|f| format!("{f:?}"))?;
        let mut bytes = [0; 4];
        socket.read_exact(&mut bytes)?;
        assert_eq!(&bytes, b"ping");
        watcher.ensure_owner()?;
        socket.write_all(b"pong")?;
        let start = Instant::now();
        while watcher.ensure_owner().is_ok() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        process::exit(if case == "failed" { 1 } else { 0 });
    }
    let mut session = DiagnosticSession::create()?;
    let home = session.path().join("work");
    let signer = Directory::absolute(&home)?.identity_key(true)?.public_key();
    let cx = Context::new(home.clone(), home.with_file_name("vault"), true)
        .map_err(|f| format!("{f:?}"))?;
    for case in ["valid", "stalled", "cross-purpose", "failed"] {
        let (mut socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut handle = Handle::new(
            Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "local::diagnostic::handoff::relay::relay_private_channel",
                    "--nocapture",
                ])
                .env_clear()
                .env(CHILD, case)
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
                .spawn()?,
        );
        read_fixture_marker(&mut socket).map_err(|f| format!("{f:?}"))?;
        let start = Instant::now();
        let live = || case != "stalled" || start.elapsed() < Duration::from_millis(200);
        let checks = std::cell::Cell::new(0);
        let purpose = if case == "cross-purpose" {
            Purpose::Serving
        } else {
            Purpose::Relay
        };
        let result = Handshake {
            socket: &socket,
            handle: &mut handle,
            live: &live,
            started: start,
        }
        .prove(
            Grant {
                purpose,
                cx: &cx,
                signer: &signer,
                hash: &hash,
            },
            &(&home, process::id(), &signer),
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
        );
        if case == "stalled" {
            handle.cancel();
            socket.shutdown(Shutdown::Both)?;
            assert_eq!(result, Err(Fault::Cancelled));
            assert_eq!(checks.get(), 0);
            assert_eq!(handle.stop(), Ok(()));
            assert!(start.elapsed() < Duration::from_secs(3));
        } else if case == "cross-purpose" {
            // The child must refuse the otherwise valid signature before
            // accepting any relay bytes.
            assert_eq!(checks.get(), 2);
            socket.set_nonblocking(false)?;
            let mut answer = [0; 6];
            socket.read_exact(&mut answer)?;
            assert_eq!(&answer, b"denied");
            assert_eq!(handle.stop(), Ok(()));
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(checks.get(), 2);
            assert!(handle.live());
            socket.write_all(b"ping")?;
            let mut reply = [0; 4];
            socket.read_exact(&mut reply)?;
            assert_eq!(&reply, b"pong");
            handle.cancel();
            assert!(!handle.live());
            for _ in 0..2 {
                assert_eq!(handle.stop().is_ok(), case == "valid");
            }
        }
        assert!(!handle.live());
        assert!(handle.child.try_wait()?.is_some());
    }
    std::fs::remove_file(home.join("identity.key"))?;
    session.remove()?;
    Ok(())
}
