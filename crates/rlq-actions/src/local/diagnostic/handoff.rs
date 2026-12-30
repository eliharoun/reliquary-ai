//! Private full-duplex control channel on stdout. Stdin is reserved entirely
//! for the upstream key and owner liveness. No persistent approval ticket.
use super::*;
pub(in crate::local) mod relay;
use rlq_engine::supervision::DiagnosticKey;
use std::{
    io::{self, Write},
    net::Shutdown,
    os::{
        fd::AsFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{self, Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parent: u32,
    home: PathBuf,
    vault: PathBuf,
    vault_id: String,
    model_id: String,
    context: u32,
    version: String,
    key: String,
    plan_id: String,
    created_at: i64,
    hash: String,
}

fn channel(_: io::Error) -> Fault {
    Fault::Restricted
}

fn send(out: &mut impl Write, value: &impl serde::Serialize) -> Result<()> {
    let body = serde_json::to_vec(value).map_err(|_| Fault::Invalid)?;
    let len = u16::try_from(body.len()).map_err(|_| Fault::Invalid)?;
    out.write_all(&len.to_be_bytes())
        .and_then(|()| out.write_all(&body))
        .map_err(channel)
}
fn receive<T: serde::de::DeserializeOwned>(input: &mut impl Read) -> Result<T> {
    let mut size = [0; 2];
    input.read_exact(&mut size).map_err(channel)?;
    let mut body = vec![0; usize::from(u16::from_be_bytes(size))];
    input.read_exact(&mut body).map_err(channel)?;
    serde_json::from_slice(&body).map_err(|_| Fault::Invalid)
}
// A Darwin socket can time out on the final read even after the peer
// half-closed. Recheck in short intervals within the existing read budget.
// Only an actual zero-byte read is EOF. Never retry a trailing byte.
fn socket_end(mut socket: &UnixStream) -> Result<()> {
    let budget = socket
        .read_timeout()
        .map_err(channel)?
        .ok_or(Fault::Restricted)?;
    // This is the last read on the endpoint. Use nonblocking reads because
    // Darwin can reject timeout changes once the other endpoint has closed.
    let started = Instant::now();
    socket.set_nonblocking(true).map_err(channel)?;
    let result = loop {
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            break Err(Fault::Restricted);
        }
        match socket.read(&mut [0]) {
            Ok(0) if started.elapsed() < budget => break Ok(()),
            Ok(0) => break Err(Fault::Restricted),
            Ok(_) => break Err(Fault::Invalid),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            Err(_) => break Err(Fault::Restricted),
        }
    };
    socket.set_nonblocking(false).map_err(channel)?;
    result
}

#[test]
fn private_channel_end_requires_real_eof() -> io::Result<()> {
    for trailing in [false, true] {
        let (socket, mut peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        let budget = socket.read_timeout()?;
        let sender = std::thread::spawn(move || -> io::Result<()> {
            std::thread::sleep(Duration::from_millis(180));
            if trailing {
                peer.write_all(&[0])?;
            }
            peer.shutdown(Shutdown::Write)
        });
        let result = socket_end(&socket);
        sender.join().map_err(|_| io::ErrorKind::Other)??;
        assert_eq!(
            result,
            if trailing {
                Err(Fault::Invalid)
            } else {
                Ok(())
            }
        );
        assert_eq!(socket.read_timeout()?, budget);
    }
    let (socket, _peer) = UnixStream::pair()?;
    assert_eq!(socket_end(&socket), Err(Fault::Restricted));
    socket.set_read_timeout(Some(Duration::from_millis(180)))?;
    assert_eq!(socket_end(&socket), Err(Fault::Restricted));
    Ok(())
}

fn control() -> Result<UnixStream> {
    let fd = io::stdout().as_fd().try_clone_to_owned().map_err(channel)?;
    let socket = UnixStream::from(fd);
    if !socket.peer_addr().map_err(channel)?.is_unnamed()
        || !socket.local_addr().map_err(channel)?.is_unnamed()
    {
        return Err(Fault::Restricted);
    }
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(channel)?;
    socket
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(channel)?;
    Ok(socket)
}

#[derive(Clone, Copy)]
enum Purpose {
    Diagnostic,
    Serving,
    Relay,
    Chat,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    DesktopChat,
    Comparison,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    DesktopComparison,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Conversion,
}

impl Purpose {
    fn switch(self) -> &'static str {
        match self {
            Self::Diagnostic => "--runtime-diagnostic-worker",
            Self::Serving => "--runtime-serving-worker",
            Self::Relay => "--runtime-relay-worker",
            Self::Chat => "--runtime-chat-worker",
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Self::DesktopChat => "--runtime-chat-worker",
            Self::Comparison => "--runtime-comparison-worker",
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Self::DesktopComparison => "--runtime-comparison-worker",
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Conversion => "--quantize-worker",
        }
    }

    fn binding(
        self,
        parent: u32,
        child: u32,
        nonce: &[u8; 64],
        hash: &str,
        fingerprint: &str,
    ) -> Result<[u8; 32]> {
        let bytes = serde_json::to_vec(&(
            match self {
                Self::Diagnostic => "diagnostic.execute-and-record.v1",
                Self::Serving => "gateway.serve-reviewed-client.v1",
                Self::Relay => "gateway.model-relay.v1",
                Self::Chat => "chat.cli-relay.v1",
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                Self::DesktopChat => "chat.desktop-relay.v1",
                Self::Comparison => "comparison.model-relay.v1",
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                Self::DesktopComparison => "comparison.desktop-relay.v1",
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                Self::Conversion => "quantizer.convert-and-seal.v1",
            },
            parent,
            child,
            nonce.as_slice(),
            hash,
            fingerprint,
        ))
        .map_err(|_| Fault::Invalid)?;
        Ok(records::digest_bytes(&bytes))
    }
}

impl Consent {
    // The only fields copied from the original presentation are its
    // unique review ID and issue time. Recompute everything else locally.
    fn match_original(&mut self, id: &str, created: i64, hash: &str) -> Result<()> {
        records::id(id).map_err(|_| Fault::Invalid)?;
        if created > self.plan.created_at {
            return Err(Fault::Expired);
        }
        self.plan.plan_id = id.into();
        self.plan.created_at = created;
        self.plan.expires_at = created.checked_add(LIFETIME).ok_or(Fault::Invalid)?;
        self.plan.plan_hash = self.hash()?;
        self.confirm(hash, true, Timestamp::now().as_second())
    }
}

// The owner must be able to revoke the only pipe writer even while the
// foreground thread is signing, blocked on stdout, or reaping the watcher.
struct Ownership<'a> {
    socket: &'a UnixStream,
    pipe: Mutex<Option<ChildStdin>>,
    live: &'a (dyn Fn() -> bool + Sync),
    cancelled: AtomicBool,
}

impl Ownership<'_> {
    fn close(&self) {
        self.pipe.lock().unwrap_or_else(|e| e.into_inner()).take();
        let _ = self.socket.shutdown(Shutdown::Both);
    }

    fn check(&self) -> Result<()> {
        if !(self.live)() {
            self.cancelled.store(true, Ordering::Release);
            self.close();
        }
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Fault::Cancelled);
        }
        Ok(())
    }

    fn provision(&self, key: &DiagnosticKey) -> Result<()> {
        self.check()?;
        let mut pipe = self.pipe.lock().map_err(|_| Fault::Restricted)?;
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Fault::Cancelled);
        }
        // Only one 64-byte write into an empty pipe holds this lock.
        key.provision(pipe.as_mut().ok_or(Fault::Restricted)?)
            .map_err(channel)
    }
}

fn supervise<T>(
    child: &mut Child,
    socket: &UnixStream,
    live: &(dyn Fn() -> bool + Sync),
    exchange: impl FnOnce(&Ownership<'_>, &mut Child) -> Result<T>,
) -> Result<T> {
    let owner = Ownership {
        socket,
        pipe: Mutex::new(child.stdin.take()),
        live,
        cancelled: AtomicBool::new(false),
    };
    std::thread::scope(|scope| {
        let (finished, stop) = mpsc::channel::<()>();
        let guard = &owner;
        let monitor = std::thread::Builder::new().spawn_scoped(scope, move || {
            while matches!(
                stop.recv_timeout(Duration::from_millis(20)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                if guard.check().is_err() {
                    break;
                }
            }
        });
        let result = match &monitor {
            Ok(_) => owner.check().and_then(|()| exchange(&owner, child)),
            Err(_) => Err(Fault::Restricted),
        };
        if result.is_err() {
            owner.close();
        }
        // Diagnostics and conversions keep stdin through exit. A serving
        // exchange explicitly drops it after the owner finishes using the
        // live service so the watcher can revoke access and exit.
        let status = child.wait().map_err(channel);
        drop(finished);
        if let Ok(thread) = monitor {
            thread.join().map_err(|_| Fault::Restricted)?;
        }
        owner.check()?;
        let receipt = result?;
        if !status?.success() {
            return Err(Fault::Restricted);
        }
        Ok(receipt)
    })
}

impl DiagnosticReview {
    /// The trusted owner calls this only after presenting the exact review
    /// and obtaining separate consent to record the result.
    pub fn approve(self, displayed: &str, record: bool) -> Result<DiagnosticReceipt> {
        self.approve_measured(displayed, record)
            .map(|(receipt, _)| receipt)
    }

    pub(crate) fn approve_measured(
        self,
        displayed: &str,
        record: bool,
    ) -> Result<(DiagnosticReceipt, Evidence)> {
        if self.cx.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.approve_measured_while(displayed, record, &|| true)
    }

    pub(super) fn approve_measured_while(
        self,
        displayed: &str,
        record: bool,
        live: &(dyn Fn() -> bool + Sync),
    ) -> Result<(DiagnosticReceipt, Evidence)> {
        let confirm = || {
            if !live() {
                return Err(Fault::Cancelled);
            }
            self.consent
                .confirm(displayed, record, Timestamp::now().as_second())
        };
        confirm()?;
        self.consent.verify(&self.cx)?;
        self.reviewed.verify().map_err(|_| Fault::Changed)?;
        let plan = self.plan();
        let request = Request {
            parent: process::id(),
            home: self.cx.home.clone(),
            vault: self.cx.vault.clone(),
            vault_id: plan.vault_id.clone(),
            model_id: plan.model_id.clone(),
            context: plan.inputs.context,
            version: plan.runtime.version.clone(),
            key: self.verification_key.clone(),
            plan_id: plan.plan_id.clone(),
            created_at: plan.created_at,
            hash: displayed.into(),
        };
        exchange(
            Launch::Standard,
            Grant {
                purpose: Purpose::Diagnostic,
                cx: &self.cx,
                signer: &self.signer,
                hash: displayed,
            },
            &request,
            live,
            confirm,
            |measured, _| request.validate(measured, &plan.isolation, plan.max_tokens),
        )
    }
}

impl Request {
    fn validate(
        &self,
        measured: (DiagnosticReceipt, Evidence),
        isolation: &str,
        max_tokens: u32,
    ) -> Result<(DiagnosticReceipt, Evidence)> {
        let (receipt, evidence) = &measured;
        if receipt.plan_id != self.plan_id
            || receipt.plan_hash != self.hash
            || receipt.vault_id != self.vault_id
            || receipt.model_id != self.model_id
            || !(8..=max_tokens).contains(&receipt.visible_tokens)
            || receipt.measured_millitokens_per_second == 0
        {
            return Err(Fault::Changed);
        }
        check_isolation(isolation, evidence)?;
        Ok(measured)
    }
}

struct Grant<'a> {
    purpose: Purpose,
    cx: &'a Context,
    signer: &'a str,
    hash: &'a str,
}

#[derive(Clone, Copy)]
enum Launch {
    Standard,
    #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
    Fixture,
}

fn exchange<R: serde::de::DeserializeOwned, T>(
    launch: Launch,
    grant: Grant<'_>,
    request: &impl serde::Serialize,
    live: &(dyn Fn() -> bool + Sync),
    confirm: impl Fn() -> Result<()>,
    validate: impl FnOnce(R, &dyn Fn() -> bool) -> Result<T>,
) -> Result<T> {
    let (socket, peer) = UnixStream::pair().map_err(channel)?;
    socket
        .set_read_timeout(Some(Duration::from_secs(LIFETIME as u64)))
        .map_err(channel)?;
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(channel)?;
    #[cfg(target_os = "linux")]
    let executable = PathBuf::from("/proc/self/exe");
    #[cfg(target_os = "macos")]
    let executable = rlq_vault::fsx::trusted_worker_path()?;
    let switch = [grant.purpose.switch()];
    let arguments: &[&str] = match launch {
        Launch::Standard => &switch,
        #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
        Launch::Fixture => &[
            "--ignored",
            "--exact",
            "local::fit::sizing::convert::native::fixture::worker",
            "--nocapture",
        ],
    };
    confirm()?;
    let mut child = Command::new(executable)
        .args(arguments)
        .env_clear()
        .env("RELIQUARY_OFFLINE", "1")
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
        .stderr(Stdio::null())
        .spawn()
        .map_err(channel)?;
    let pid = child.id();
    supervise(&mut child, &socket, live, |owner, child| {
        let mut socket = &socket;
        #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
        if matches!(launch, Launch::Fixture) {
            read_fixture_marker(&mut socket)?;
            owner.check()?;
        }
        send(&mut socket, request)?;
        let mut nonce = [0; 64];
        socket.read_exact(&mut nonce).map_err(channel)?;
        owner.check()?;
        let key = DiagnosticKey::generate().map_err(channel)?;
        let bound =
            grant
                .purpose
                .binding(process::id(), pid, &nonce, grant.hash, &key.fingerprint())?;
        let local = grant.cx.local(false)?.ok_or(Fault::Changed)?;
        if !matches!(grant.purpose, Purpose::Diagnostic) {
            confirm()?;
        }
        owner.check()?;
        let proof = local.sign_diagnostic(&bound)?;
        local.verify_diagnostic(grant.signer, &bound, &proof)?;
        local.verify()?;
        confirm()?;
        owner.check()?;
        socket.write_all(&proof).map_err(channel)?;
        socket.shutdown(Shutdown::Write).map_err(channel)?;
        owner.provision(&key)?;
        drop(key);
        complete(grant.purpose, owner, child, validate)
    })
}

fn complete<R: serde::de::DeserializeOwned, T>(
    purpose: Purpose,
    owner: &Ownership<'_>,
    child: &mut Child,
    validate: impl FnOnce(R, &dyn Fn() -> bool) -> Result<T>,
) -> Result<T> {
    let mut socket = owner.socket;
    let receipt = receive(&mut socket)?;
    socket_end(socket)?;
    if matches!(purpose, Purpose::Serving) {
        // The receipt's EOF is a half-close, not evidence of process exit.
        // The callback owns the live session only while it holds the pipe.
        if child.try_wait().map_err(channel)?.is_some() {
            return Err(Fault::Restricted);
        }
        owner.check()?;
        // A dead watcher may leave a perfectly valid credential file behind.
        // Require the same unreaped child as well as current file evidence.
        let process = std::cell::RefCell::new(child);
        let current = || {
            owner.check().is_ok()
                && process
                    .try_borrow_mut()
                    .is_ok_and(|mut child| matches!(child.try_wait(), Ok(None)))
        };
        let result = validate(receipt, &current);
        let running = current();
        owner.close();
        result.and_then(|value| {
            if running {
                Ok(value)
            } else {
                Err(Fault::Cancelled)
            }
        })
    } else {
        validate(receipt, &|| false)
    }
}

fn offline_policy(cx: &Context, hash: &str) -> Result<()> {
    if !cx.offline || cx.kit.is_some() || !matches!(cx.caller.as_str(), "cli" | "desktop") {
        return Err(Fault::Restricted);
    }
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

fn confirm_live(live: &(dyn Fn() -> bool + Sync), confirm: &impl Fn() -> Result<()>) -> Result<()> {
    if !live() {
        return Err(Fault::Cancelled);
    }
    confirm()?;
    if !live() {
        return Err(Fault::Cancelled);
    }
    Ok(())
}

/// The owner validates the worker's private readiness receipt and retains
/// control of the serving lifetime until the callback returns.
pub(super) fn serve<R: serde::de::DeserializeOwned>(
    cx: &Context,
    signer: &str,
    hash: &str,
    request: &impl serde::Serialize,
    live: &(dyn Fn() -> bool + Sync),
    confirm: impl Fn() -> Result<()>,
    ready: impl FnOnce(R, &dyn Fn() -> bool) -> Result<()>,
) -> Result<()> {
    offline_policy(cx, hash)?;
    exchange(
        Launch::Standard,
        Grant {
            purpose: Purpose::Serving,
            cx,
            signer,
            hash,
        },
        request,
        live,
        || confirm_live(live, &confirm),
        ready,
    )
}

pub(super) fn serving_channel<Q: serde::de::DeserializeOwned>() -> Result<(UnixStream, Q)> {
    let mut socket = control()?;
    let request = receive(&mut socket)?;
    Ok((socket, request))
}

pub(super) fn serving_authenticate(
    socket: UnixStream,
    cx: &Context,
    signer: &str,
    parent: u32,
    hash: &str,
) -> Result<Watcher> {
    offline_policy(cx, hash)?;
    let watcher = authenticate(Purpose::Serving, socket, cx, signer, parent, hash)?;
    watcher.ensure_owner().map_err(channel)?;
    Ok(watcher)
}

/// Runs on the watcher's event loop. The control socket must never block
/// serving or revocation, including if the owner stopped reading.
pub(super) fn serving_ready(receipt: &impl serde::Serialize) -> Result<()> {
    let mut socket = control()?;
    socket.set_nonblocking(true).map_err(channel)?;
    send(&mut socket, receipt)?;
    socket.shutdown(Shutdown::Write).map_err(channel)
}

/// The caller owns the live plan and compares the typed receipt to it.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(in crate::local) fn convert<R: serde::de::DeserializeOwned>(
    cx: &Context,
    signer: &str,
    request: &impl serde::Serialize,
    hash: &str,
    live: &(dyn Fn() -> bool + Sync),
    confirm: impl Fn() -> Result<()>,
) -> Result<R> {
    conversion_exchange(Launch::Standard, cx, signer, request, hash, live, confirm)
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
pub(in crate::local) fn fixture_convert<R: serde::de::DeserializeOwned>(
    cx: &Context,
    signer: &str,
    request: &impl serde::Serialize,
    hash: &str,
    live: &(dyn Fn() -> bool + Sync),
    confirm: impl Fn() -> Result<()>,
) -> Result<R> {
    conversion_exchange(Launch::Fixture, cx, signer, request, hash, live, confirm)
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
pub(in crate::local) fn fixture_marker() -> Result<()> {
    control()?.write_all(&[255]).map_err(channel)
}

#[cfg(test)]
fn read_fixture_marker(input: &mut impl Read) -> Result<()> {
    // Only libtest emits a banner. Leave all subsequent bytes to the normal
    // exchange, including its strict end-of-stream check after the receipt.
    let mut byte = [0];
    for _ in 0..1024 {
        input.read_exact(&mut byte).map_err(channel)?;
        if byte == [255] {
            return Ok(());
        }
    }
    Err(Fault::Invalid)
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[test]
fn conversion_fixture_banner_is_bounded() -> Result<()> {
    let mut bytes = vec![b' '; 1023];
    bytes.extend([255, 1, 2]);
    let mut input = bytes.as_slice();
    read_fixture_marker(&mut input)?;
    assert_eq!(input, [1, 2]);
    bytes.insert(0, b' ');
    assert_eq!(
        read_fixture_marker(&mut bytes.as_slice()),
        Err(Fault::Invalid)
    );
    assert!(read_fixture_marker(&mut b"missing".as_slice()).is_err());
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn conversion_exchange<R: serde::de::DeserializeOwned>(
    launch: Launch,
    cx: &Context,
    signer: &str,
    request: &impl serde::Serialize,
    hash: &str,
    live: &(dyn Fn() -> bool + Sync),
    confirm: impl Fn() -> Result<()>,
) -> Result<R> {
    offline_policy(cx, hash)?;
    exchange(
        launch,
        Grant {
            purpose: Purpose::Conversion,
            cx,
            signer,
            hash,
        },
        request,
        live,
        || confirm_live(live, &confirm),
        |receipt, _| Ok(receipt),
    )
}

/// The worker reconstructs the reviewed hash before requesting its watcher.
/// Only the first authentication attempt may read the proof. Even a handler
/// that ignores a failed or repeated attempt cannot send a success reply.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(in crate::local) fn conversion_worker<Q: serde::de::DeserializeOwned, R: serde::Serialize>(
    handle: impl FnOnce(Q, &mut dyn FnMut(&Context, &str, u32, &str) -> Result<Watcher>) -> Result<R>,
) -> Result<()> {
    let mut socket = control()?;
    let request = receive(&mut socket)?;
    let mut challenge = Some(socket);
    let mut authorized = false;
    let receipt = handle(request, &mut |cx, signer, parent, hash| {
        authorized = false;
        let socket = challenge.take().ok_or(Fault::Replay)?;
        offline_policy(cx, hash)?;
        let watch = authenticate(Purpose::Conversion, socket, cx, signer, parent, hash)?;
        watch.ensure_owner().map_err(channel)?;
        authorized = true;
        Ok(watch)
    })?;
    if !authorized {
        return Err(Fault::Restricted);
    }
    send(&mut control()?, &receipt)
}

fn worker(desktop: bool) -> Result<()> {
    let mut socket = control()?;
    let request: Request = receive(&mut socket)?;
    let cx = if desktop {
        Context::desktop(request.home, request.vault)?
    } else {
        Context::new(request.home, request.vault, true)?
    };
    let mut review = cx.review_diagnostic(
        &request.vault_id,
        &request.model_id,
        request.context,
        &request.version,
        &request.key,
    )?;
    review
        .consent
        .match_original(&request.plan_id, request.created_at, &request.hash)?;
    let watcher = authenticate(
        Purpose::Diagnostic,
        socket,
        &review.cx,
        &review.signer,
        request.parent,
        &request.hash,
    )?;
    let receipt = review.execute(&request.hash, true, watcher)?;
    send(&mut control()?, &receipt)
}

fn authenticate(
    purpose: Purpose,
    mut socket: UnixStream,
    cx: &Context,
    signer: &str,
    parent: u32,
    hash: &str,
) -> Result<Watcher> {
    if !matches!(purpose, Purpose::Diagnostic) {
        // The owner checks the complete reviewed snapshot on removable
        // storage before signing. The original approval deadline still applies.
        socket
            .set_read_timeout(Some(Duration::from_secs(300)))
            .map_err(channel)?;
    }
    let challenge = DiagnosticKey::generate().map_err(channel)?.fingerprint();
    let nonce: &[u8; 64] = challenge
        .as_bytes()
        .try_into()
        .map_err(|_| Fault::Invalid)?;
    socket.write_all(nonce).map_err(channel)?;
    let mut proof = [0; 64];
    socket.read_exact(&mut proof).map_err(channel)?;
    socket_end(&socket)?;
    drop(socket);
    let watcher = Watcher::arm(parent).map_err(channel)?;
    let bound = purpose.binding(
        parent,
        process::id(),
        nonce,
        hash,
        &watcher.credential_fingerprint(),
    )?;
    cx.local(false)?
        .ok_or(Fault::Changed)?
        .verify_diagnostic(signer, &bound, &proof)?;
    Ok(watcher)
}

pub fn diagnostic_worker(desktop: bool) -> u8 {
    match worker(desktop) {
        Ok(()) => 0,
        Err(f) => f.status().0,
    }
}

#[cfg(all(
    test,
    any(
        target_arch = "aarch64",
        all(target_os = "linux", target_arch = "x86_64")
    )
))]
pub(super) fn exercise(local: &Directory, original: &Consent, mut second: Consent) -> Result<()> {
    let p = &original.plan;
    second.match_original(&p.plan_id, p.created_at, &p.plan_hash)?;
    let hash = &p.plan_hash;
    let nonce = [1; 64];
    let bound = Purpose::Diagnostic.binding(5, 6, &nonce, hash, "first")?;
    let proof = local.sign_diagnostic(&bound)?;
    let expected = local.identity_key(false)?.public_key();
    local.verify_diagnostic(&expected, &bound, &proof)?;
    for different in [
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        Purpose::Conversion.binding(5, 6, &nonce, hash, "first")?,
        Purpose::Serving.binding(5, 6, &nonce, hash, "first")?,
        Purpose::Relay.binding(5, 6, &nonce, hash, "first")?,
        Purpose::Chat.binding(5, 6, &nonce, hash, "first")?,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        Purpose::DesktopComparison.binding(5, 6, &nonce, hash, "first")?,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        Purpose::DesktopChat.binding(5, 6, &nonce, hash, "first")?,
        Purpose::Comparison.binding(5, 6, &nonce, hash, "first")?,
        Purpose::Diagnostic.binding(4, 6, &nonce, hash, "first")?,
        Purpose::Diagnostic.binding(5, 7, &nonce, hash, "first")?,
        Purpose::Diagnostic.binding(5, 6, &[2; 64], hash, "first")?,
        Purpose::Diagnostic.binding(5, 6, &nonce, hash, "second")?,
        Purpose::Diagnostic.binding(5, 6, &nonce, "other", "first")?,
    ] {
        assert!(
            local
                .verify_diagnostic(&expected, &different, &proof)
                .is_err()
        )
    }
    second.plan.inputs.context += 1;
    assert_eq!(
        second.match_original(&p.plan_id, p.created_at, hash),
        Err(Fault::Changed)
    );
    Ok(())
}

#[test]
fn diagnostic_measured_receipt_requires_bound_offline_evidence() -> Result<()> {
    use serde_json::json;
    let request = Request {
        parent: process::id(),
        home: PathBuf::new(),
        vault: PathBuf::new(),
        vault_id: Uuid::now_v7().to_string(),
        model_id: Uuid::now_v7().to_string(),
        context: 512,
        version: "v1.0.0".into(),
        key: String::new(),
        plan_id: Uuid::now_v7().to_string(),
        created_at: 0,
        hash: "a".repeat(64),
    };
    let (method, other) = if cfg!(target_os = "macos") {
        ("mac_sandbox", "namespace")
    } else {
        ("namespace", "mac_sandbox")
    };
    let receipt = json!({
        "plan_id": request.plan_id, "plan_hash": request.hash,
        "vault_id": request.vault_id, "model_id": request.model_id,
        "visible_tokens": 10, "measured_millitokens_per_second": 9000,
        "chat_passed": false
    });
    let evidence = json!({
        "application_offline": true, "private_ipc": true, "method": method,
        "tcp4": "blocked", "tcp6": "blocked", "udp4": "blocked", "udp6": "blocked",
        "dns": "blocked", "resolver_socket": "blocked", "inherited": "blocked",
        "unrelated_ipc": "blocked"
    });
    let validate = |message: &serde_json::Value| {
        let mut frame = vec![];
        send(&mut frame, message)?;
        request.validate(receive(&mut frame.as_slice())?, method, 64)
    };
    let (saved, observed) = validate(&json!([receipt, evidence]))?;
    assert!(!saved.chat_passed);
    assert_eq!(json!(saved), receipt);
    assert_eq!(json!(observed), evidence);
    for missing in [receipt.clone(), json!([receipt]), json!([receipt, null])] {
        assert!(validate(&missing).is_err());
    }
    for (field, value) in [
        ("plan_id", json!(request.vault_id)),
        ("plan_hash", json!("b".repeat(64))),
        ("model_id", json!(request.plan_id)),
        ("vault_id", json!(request.model_id)),
        ("visible_tokens", json!(7)),
        ("visible_tokens", json!(65)),
        ("measured_millitokens_per_second", json!(0)),
    ] {
        let mut changed = receipt.clone();
        *changed.get_mut(field).ok_or(Fault::Invalid)? = value;
        assert!(matches!(
            validate(&json!([changed, evidence])),
            Err(Fault::Changed)
        ));
    }
    for (field, value) in [
        ("method", json!(other)),
        ("private_ipc", json!(false)),
        ("application_offline", json!(false)),
        ("resolver_socket", json!("untested")),
        ("udp6", json!("reachable")),
    ] {
        let mut changed = evidence.clone();
        *changed.get_mut(field).ok_or(Fault::Invalid)? = value;
        assert!(matches!(
            validate(&json!([receipt, changed])),
            Err(Fault::Restricted)
        ));
    }
    let mut malformed = evidence.clone();
    let object = malformed.as_object_mut().ok_or(Fault::Invalid)?;
    object.insert("unreviewed".into(), json!(true));
    assert!(validate(&json!([receipt, malformed])).is_err());
    let mut malformed = evidence;
    malformed
        .as_object_mut()
        .ok_or(Fault::Invalid)?
        .remove("dns");
    assert!(validate(&json!([receipt, malformed])).is_err());
    Ok(())
}

#[test]
fn diagnostic_framing_rejects_partial_or_extra_data() -> Result<()> {
    let mut data = vec![];
    send(&mut data, &"test")?;
    for n in 0..data.len() {
        assert!(receive::<String>(&mut data.get(..n).ok_or(Fault::Invalid)?).is_err());
    }
    data.push(0);
    let mut stream = data.as_slice();
    assert_eq!(receive::<String>(&mut stream)?, "test");
    assert_eq!(stream, [0]);
    assert_eq!(send(&mut vec![], &"a".repeat(65536)), Err(Fault::Invalid));
    Ok(())
}

#[test]
fn diagnostic_cancellation_during_blocking_handoff()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_BLOCK_DIAGNOSTIC";
    if let Ok(parent) = std::env::var(CHILD) {
        let mut socket = control().map_err(|f| format!("{f:?}"))?;
        let watch = Watcher::arm(parent.parse()?)?;
        watch.ensure_owner()?;
        socket.write_all(&[255])?;
        let start = Instant::now();
        while watch.ensure_owner().is_ok() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        // The test harness cannot print its summary on the closed socket.
        std::process::exit(0);
    }
    for block_on_socket in [true, false] {
        let (socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "local::diagnostic::handoff::diagnostic_cancellation_during_blocking_handoff",
                "--nocapture",
            ])
            .env_clear()
            .env(CHILD, process::id().to_string())
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
            .spawn()?;
        let armed = std::sync::OnceLock::<Instant>::new();
        let lost = AtomicBool::new(false);
        // Simulate a single cancellation event, then return true again.
        let live = || {
            armed
                .get()
                .is_none_or(|at| at.elapsed() < Duration::from_millis(100))
                || lost.swap(true, Ordering::AcqRel)
        };
        let result = supervise(&mut child, &socket, &live, |owner, _| {
            owner.provision(&DiagnosticKey::generate().map_err(channel)?)?;
            let mut input = &socket;
            let mut marker = [0];
            for _ in 0..1024 {
                input.read_exact(&mut marker).map_err(channel)?;
                if marker == [255] {
                    break;
                }
            }
            if marker != [255] {
                return Err(Fault::Invalid);
            }
            armed.set(Instant::now()).map_err(|_| Fault::Invalid)?;
            if block_on_socket {
                input.read_exact(&mut marker).map_err(channel)?;
            }
            Ok(())
        });
        assert_eq!(result, Err(Fault::Cancelled));
        assert!(lost.load(Ordering::Acquire));
        assert!(
            armed
                .get()
                .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        );
        assert!(child.try_wait()?.is_some_and(|status| status.success()));
    }
    Ok(())
}

#[test]
fn serving_private_channel() -> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_SERVING_TEST_CHILD";
    let hash = records::digest(b"inert serving plan");
    if let Ok(case) = std::env::var(CHILD) {
        control().map_err(|f| format!("{f:?}"))?.write_all(&[255])?;
        let (socket, (home, parent, signer)) =
            serving_channel::<(PathBuf, u32, String)>().map_err(|f| format!("{f:?}"))?;
        let cx = Context::new(home.clone(), home.with_file_name("vault"), true)
            .map_err(|f| format!("{f:?}"))?;
        let result = serving_authenticate(socket, &cx, &signer, parent, &hash);
        if case == "diagnostic" {
            assert!(result.is_err());
        } else {
            let watcher = result.map_err(|f| format!("{f:?}"))?;
            watcher.ensure_owner()?;
            if case == "trailing" {
                let mut out = control().map_err(|f| format!("{f:?}"))?;
                send(&mut out, &42u8).map_err(|f| format!("{f:?}"))?;
                out.write_all(&[0])?;
                out.shutdown(Shutdown::Write)?;
            } else {
                serving_ready(&42u8).map_err(|f| format!("{f:?}"))?;
            }
            // A parent that waits for child exit before releasing its pipe
            // cannot complete this handshake.
            let started = Instant::now();
            while watcher.ensure_owner().is_ok() {
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        std::process::exit(0);
    }
    let mut session = DiagnosticSession::create()?;
    let home = session.path().join("work");
    let local = Directory::absolute(&home)?;
    let signer = local.identity_key(true)?.public_key();
    for case in ["valid", "decline", "lost", "trailing", "diagnostic"] {
        let (socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "local::diagnostic::handoff::serving_private_channel",
                "--nocapture",
            ])
            .env_clear()
            .env(CHILD, case)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
            .spawn()?;
        let mut announced = false;
        let result = supervise(&mut child, &socket, &|| true, |owner, child| {
            let mut io = &socket;
            read_fixture_marker(&mut io)?;
            send(&mut io, &(&home, process::id(), &signer))?;
            let mut nonce = [0; 64];
            io.read_exact(&mut nonce).map_err(channel)?;
            let key = DiagnosticKey::generate().map_err(channel)?;
            let purpose = if case == "diagnostic" {
                Purpose::Diagnostic
            } else {
                Purpose::Serving
            };
            let challenge =
                purpose.binding(process::id(), child.id(), &nonce, &hash, &key.fingerprint())?;
            io.write_all(&local.sign_diagnostic(&challenge)?)
                .map_err(channel)?;
            io.shutdown(Shutdown::Write).map_err(channel)?;
            owner.provision(&key)?;
            complete(Purpose::Serving, owner, child, |receipt: u8, current| {
                assert!(current());
                assert_eq!(receipt, 42);
                assert!(owner.pipe.lock().is_ok_and(|p| p.is_some()));
                announced = true;
                if case == "lost" {
                    owner.close();
                    let deadline = Instant::now() + Duration::from_secs(3);
                    while current() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert!(!current());
                }
                if case == "decline" {
                    return Err(Fault::Changed);
                }
                Ok(())
            })
        });
        assert!(
            child.try_wait()?.is_some_and(|status| status.success()),
            "{case}"
        );
        assert_eq!(announced, matches!(case, "valid" | "decline" | "lost"));
        assert_eq!(
            result,
            match case {
                "valid" => Ok(()),
                "decline" => Err(Fault::Changed),
                "lost" => Err(Fault::Cancelled),
                "trailing" => Err(Fault::Invalid),
                _ => Err(Fault::Restricted),
            }
        );
    }
    std::fs::remove_file(home.join("identity.key"))?;
    session.remove()?;
    Ok(())
}

#[test]
fn diagnostic_private_channel() -> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_DIAGNOSTIC_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut socket = control().map_err(|f| format!("{f:?}"))?;
        socket.write_all(&[255])?;
        let (home, parent, signer, case): (PathBuf, u32, String, String) =
            receive(&mut socket).map_err(|f| format!("{f:?}"))?;
        let cx = Context::new(home.clone(), home.with_file_name("vault"), true)
            .map_err(|f| format!("{f:?}"))?;
        let result = authenticate(
            Purpose::Diagnostic,
            socket,
            &cx,
            &signer,
            parent,
            "test-plan",
        );
        let expected = match case.as_str() {
            "valid" => None,
            "trailing-proof" => Some(Fault::Invalid),
            "different-key" | "wrong-process" => Some(Fault::Storage),
            _ => return Err("unknown fixture case".into()),
        };
        assert_eq!(result.as_ref().err(), expected.as_ref(), "{case}");
        if let Ok(watch) = result {
            watch.ensure_owner()?;
            control().map_err(|f| format!("{f:?}"))?.write_all(&[42])?;
            let started = Instant::now();
            while watch.ensure_owner().is_ok() {
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // Never append the libtest summary to the protocol socket.
        process::exit(0);
    }
    // Retain ownership through the handshake and reap even on a failed read.
    struct FixtureChild(Child);
    impl Drop for FixtureChild {
        fn drop(&mut self) {
            if !matches!(self.0.try_wait(), Ok(Some(_))) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }
    let mut session = DiagnosticSession::create()?;
    let home = session.path().join("work");
    let local = Directory::absolute(&home)?;
    let signer = local.identity_key(true)?.public_key();
    for case in ["valid", "different-key", "wrong-process", "trailing-proof"] {
        let (mut channel, peer) = UnixStream::pair()?;
        // Give the child time to report its own ten-second protocol timeout
        // before the test parent closes the ownership pipe.
        channel.set_read_timeout(Some(Duration::from_secs(20)))?;
        let started = Instant::now();
        let failed = |stage: &str, error: io::Error| {
            format!("{case} {stage} after {:?}: {error}", started.elapsed())
        };
        let mut worker = FixtureChild(
            Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "local::diagnostic::handoff::diagnostic_private_channel",
                    "--nocapture",
                ])
                .env_clear()
                .env(CHILD, "1")
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
                .spawn()?,
        );
        let child = &mut worker.0;
        let mut pipe = child.stdin.take().ok_or("no pipe")?;
        // Skip the test harness banner, which precedes the worker.
        let mut marker = [0];
        for _ in 0..1024 {
            channel
                .read_exact(&mut marker)
                .map_err(|e| failed("banner", e))?;
            if marker == [255] {
                break;
            }
        }
        assert_eq!(marker, [255]);
        send(&mut channel, &(&home, process::id(), &signer, case)).map_err(|f| format!("{f:?}"))?;
        let mut nonce = [0; 64];
        channel
            .read_exact(&mut nonce)
            .map_err(|e| failed("nonce", e))?;
        let challenged = started.elapsed();
        let key = DiagnosticKey::generate()?;
        let pid = if case == "wrong-process" {
            process::id()
        } else {
            child.id()
        };
        let bound = Purpose::Diagnostic
            .binding(process::id(), pid, &nonce, "test-plan", &key.fingerprint())
            .map_err(|f| format!("{f:?}"))?;
        channel.write_all(&local.sign_diagnostic(&bound)?)?;
        if case == "different-key" {
            DiagnosticKey::generate()?.provision(&mut pipe)?
        } else {
            key.provision(&mut pipe)?
        }
        if case == "trailing-proof" {
            channel.write_all(&[0])?
        }
        channel.shutdown(Shutdown::Write)?;
        let sent = started.elapsed();
        if case == "valid" {
            channel
                .read_exact(&mut marker)
                .map_err(|e| failed("ready", e))?;
            assert_eq!(
                marker,
                [42],
                "challenge at {challenged:?}, response at {sent:?}, ready at {:?}",
                started.elapsed()
            );
            pipe.write_all(&[0])?;
        }
        assert!(child.wait()?.success(), "{case}");
        // The worker owns stdout exclusively, even after refusal.
        assert_eq!(channel.read(&mut marker)?, 0, "{case}: trailing output");
    }
    std::fs::remove_file(home.join("identity.key"))?;
    session.remove()?;
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn conversion_private_channel() -> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_CONVERSION_TEST_CHILD";
    let hash = records::digest(b"inert conversion plan");
    if let Ok(case) = std::env::var(CHILD) {
        control().map_err(|f| format!("{f:?}"))?.write_all(&[255])?;
        let result = conversion_worker(|(home, parent, signer): (PathBuf, u32, String), auth| {
            let cx = Context::new(home.clone(), home.with_file_name("vault"), true)?;
            if case != "skip" {
                let watcher = auth(&cx, &signer, parent, &hash);
                assert_eq!(watcher.is_ok(), matches!(case.as_str(), "valid" | "twice"));
                if case == "twice" {
                    assert!(matches!(
                        auth(&cx, &signer, parent, &hash),
                        Err(Fault::Replay)
                    ));
                }
            }
            // Ignore a missing, failed or repeated authentication. The worker
            // must independently prevent this apparent success from escaping.
            Ok(42u8)
        });
        if case == "valid" {
            assert_eq!(result, Ok(()));
        } else {
            assert_eq!(result, Err(Fault::Restricted));
        }
        // Leave stdout entirely to the private channel, not the test harness.
        std::process::exit(0);
    }
    let mut session = DiagnosticSession::create()?;
    let home = session.path().join("work");
    let local = Directory::absolute(&home)?;
    let signer = local.identity_key(true)?.public_key();
    for case in ["valid", "skip", "twice", "diagnostic", "other-plan"] {
        let (mut socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "local::diagnostic::handoff::conversion_private_channel",
                "--nocapture",
            ])
            .env_clear()
            .env(CHILD, case)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(std::os::fd::OwnedFd::from(peer)))
            .spawn()?;
        let mut pipe = child.stdin.take().ok_or("no pipe")?;
        let mut marker = [0];
        for _ in 0..1024 {
            socket.read_exact(&mut marker)?;
            if marker == [255] {
                break;
            }
        }
        assert_eq!(marker, [255]);
        send(&mut socket, &(&home, process::id(), &signer)).map_err(|f| format!("{f:?}"))?;
        if case != "skip" {
            let mut nonce = [0; 64];
            socket.read_exact(&mut nonce)?;
            let key = DiagnosticKey::generate()?;
            let purpose = if case == "diagnostic" {
                Purpose::Diagnostic
            } else {
                Purpose::Conversion
            };
            let approved = if case == "other-plan" {
                records::digest(b"another plan")
            } else {
                hash.clone()
            };
            let bound = purpose
                .binding(
                    process::id(),
                    child.id(),
                    &nonce,
                    &approved,
                    &key.fingerprint(),
                )
                .map_err(|f| format!("{f:?}"))?;
            socket.write_all(&local.sign_diagnostic(&bound)?)?;
            socket.shutdown(Shutdown::Write)?;
            key.provision(&mut pipe)?;
        }
        if case == "valid" {
            assert_eq!(
                receive::<u8>(&mut socket).map_err(|f| format!("{f:?}"))?,
                42
            );
        }
        socket_end(&socket).map_err(|f| format!("{f:?}"))?;
        assert!(child.wait()?.success(), "{case}");
    }
    std::fs::remove_file(home.join("identity.key"))?;
    session.remove()?;
    Ok(())
}
