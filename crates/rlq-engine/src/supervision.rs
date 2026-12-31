//! Unix watcher-side lifecycle. Run in a dedicated process with its own
//! process group. The owner holds the only writer of the stdin control pipe.
//! Launch requires an independently qualified release and fresh local checks.
use rlq_vault::fsx::{AccessFile, Directory, Object};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    process::{self, Pid, Signal, WaitId, WaitIdOptions},
};
use std::{
    ffi::OsString,
    io,
    os::unix::{fs::FileTypeExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

#[cfg(feature = "gateway-http")]
mod comparison;
#[cfg(feature = "gateway-http")]
mod contract;
#[cfg(feature = "gateway-http")]
pub use contract::review_server_contract;
#[cfg(feature = "gateway-http")]
mod vault_chat;
#[cfg(feature = "gateway-http")]
pub use vault_chat::VaultChat;
#[cfg(feature = "gateway-http")]
mod forward;
#[cfg(feature = "gateway-http")]
pub use comparison::Turn as ComparisonTurn;
#[cfg(feature = "gateway-http")]
mod generation;
#[cfg(feature = "gateway-http")]
pub use generation::{ChatMeasurement, PendingChat};
#[cfg(feature = "gateway-http")]
pub mod coordinator;
#[cfg(feature = "gateway-http")]
pub mod relay;
#[cfg(feature = "gateway-http")]
mod session;
#[cfg(feature = "gateway-http")]
pub use session::{Session, SessionEnd};
#[cfg(feature = "gateway-http")]
mod readiness;
#[cfg(feature = "gateway-http")]
struct Scope {
    private_turns: bool,
    recording: Option<generation::Recording>,
    model: String,
    routes: Vec<String>,
}

// A dedicated watcher requires only standard I/O. Account for
// the directory stream itself while its descriptor is still live.
fn standard_descriptors() -> io::Result<()> {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "macos")]
    let stream = std::fs::File::open("/dev/fd")?;
    #[cfg(target_os = "linux")]
    let stream = {
        let dir = std::fs::File::open("/proc/self/fd")?;
        if rustix::fs::fstatfs(&dir)?.f_type != rustix::fs::PROC_SUPER_MAGIC {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        dir
    };
    let directory = rustix::fs::Dir::new(stream)?;
    let own = directory.fd()?.as_raw_fd().to_string();
    let mut expected = std::collections::BTreeSet::from(["0", "1", "2", own.as_str()]);
    for entry in directory {
        let item = entry?;
        let fd = item
            .file_name()
            .to_str()
            .map_err(|_| io::ErrorKind::InvalidData)?;
        if !matches!(fd, "." | "..") && !expected.remove(fd) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    if !expected.is_empty() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
fn no_new_privs(bytes: &[u8]) -> bool {
    bytes.len() <= 65536
        && bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| line.strip_prefix(b"NoNewPrivs:"))
            .map(|value| value.trim_ascii())
            .eq([b"1".as_slice()])
}

mod probe;
#[cfg(target_os = "macos")]
mod quantizer_child;
#[cfg(target_os = "macos")]
mod quantizer_summary;
#[cfg(target_os = "macos")]
pub(crate) use probe::QuantizerSizing;
#[cfg(target_os = "macos")]
mod signature;
pub use probe::network_probe_exit;
#[cfg(target_os = "macos")]
pub use probe::quantizer_probe_exit;
#[cfg(target_os = "macos")]
pub(crate) use probe::{check_quantizer, check_quantizer_output, check_quantizer_parent};
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
pub(crate) use signature::verify_fixture_images;
#[cfg(target_os = "macos")]
pub(crate) use signature::verify_quantizer_images;

#[cfg(target_os = "linux")]
mod landlock;
#[cfg(any(test, target_os = "linux"))]
mod linux_files;
#[cfg(any(test, target_os = "linux"))]
mod namespace;
mod owner_release;
#[cfg(feature = "gateway-http")]
pub(crate) use owner_release::capabilities;
pub(crate) use owner_release::{qualification, strict_target};

#[cfg(target_os = "linux")]
pub(crate) fn system_compatible(target: &str, names: &std::collections::BTreeSet<String>) -> bool {
    // The archive reviewer has no profile or session storage.
    check_system(target, names, || Ok(()))
}

#[cfg(target_os = "linux")]
pub(crate) fn session_compatible(
    home: &Directory,
    target: &str,
    names: &std::collections::BTreeSet<String>,
) -> bool {
    check_system(target, names, || {
        home.require_server_storage()
            .map_err(|e| io::Error::from(e.0))
    })
}

#[cfg(target_os = "linux")]
fn check_system(
    target: &str,
    names: &std::collections::BTreeSet<String>,
    check_storage: impl Fn() -> io::Result<()>,
) -> bool {
    linux_files::System::preflight(
        (std::env::consts::OS, std::env::consts::ARCH),
        target,
        names,
        linux_files::System::capture,
        check_storage,
    )
    .is_ok()
}

#[cfg(feature = "gateway-http")]
mod prepare;
#[cfg(target_os = "linux")]
use namespace::native::Boundary;
#[cfg(feature = "gateway-http")]
pub use prepare::{
    ChatLaunch, ClientLaunch, ComparisonLaunch, OfflineDiagnostic, ReviewedChat, ReviewedClient,
    ReviewedComparison, ReviewedDiagnostic,
};

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "gateway-http"))]
mod ollama;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "gateway-http"))]
pub use ollama::{import, import_probe_exit};

mod assets;
use crate::archive::stored::SelectedCode;
use crate::inputs::SelectedInputs;
use assets::Assets;
pub struct Launch {
    // Must come from the independent launch review, never the payload.
    release: owner_release::Approved,
    #[cfg(feature = "gateway-http")]
    prepared: Option<prepare::Binding>,
    // Only an explicit acceptance of limited isolation can select this.
    #[cfg(target_os = "linux")]
    accepted_landlock: bool,
    #[cfg(all(test, target_os = "linux"))]
    lifecycle_only: bool,
    application_offline: bool,
    #[cfg(feature = "gateway-http")]
    routes: Vec<String>,
    inputs: SelectedInputs,
    code: SelectedCode,
    payload: PathBuf,
    cwd: PathBuf,
    expected: Object,
    keys: Object,
}
impl Launch {
    fn verify_workspace(&self) -> io::Result<Directory> {
        let cwd = workspace(&self.cwd, self.expected)?;
        if !cwd
            .entries()
            .map_err(|_| io::ErrorKind::PermissionDenied)?
            .is_empty()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(cwd)
    }

    #[cfg(target_os = "linux")]
    fn linux_command(
        &self,
        policy: &linux_files::Policy,
    ) -> io::Result<(Option<Boundary>, Command)> {
        #[cfg(test)]
        if self.lifecycle_only {
            return Ok((None, Command::new(std::env::current_exe()?)));
        }
        self.restricted_command(&self.code.program().path, policy)
    }
    #[cfg(target_os = "linux")]
    fn restricted_command(
        &self,
        program: &std::path::Path,
        policy: &linux_files::Policy,
    ) -> io::Result<(Option<Boundary>, Command)> {
        if !program.is_absolute() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if self.accepted_landlock {
            return Ok((None, Command::new(program)));
        }
        Ok((
            Some(Boundary::new()?),
            namespace::native::command(program, policy)?,
        ))
    }

    // Intended Unix text contract only. No release has yet been qualified.
    // A socket endpoint has no TCP port and must never fall back to TCP.
    fn server_args(&self, key: &std::path::Path) -> io::Result<[OsString; 16]> {
        let model = &self
            .inputs
            .files()
            .first()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .path;
        let endpoint = self.cwd.join("engine.sock");
        std::os::unix::net::SocketAddr::from_pathname(&endpoint)?;
        if !model.is_absolute()
            || !endpoint.is_absolute()
            || !key.is_absolute()
            || key.parent() != Some(self.cwd.with_file_name("keys").as_path())
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        use crate::release::ServerArgument::{Fixed, None as Switch, Value};
        let [
            (model_flag, Value),
            (host_flag, Value),
            (cors_origins_flag, Fixed(origin)),
            (offline_flag, Switch),
            (no_ui_flag, Switch),
            (fit_flag, Fixed(fit)),
            (ctx_size_flag, Value),
            (alias_flag, Value),
            (api_key_file_flag, Value),
        ] = crate::release::SERVER_OPTIONS
        else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        Ok([
            model_flag.into(),
            model.into(),
            host_flag.into(),
            endpoint.into(),
            cors_origins_flag.into(),
            origin.into(),
            offline_flag.into(),
            no_ui_flag.into(),
            fit_flag.into(),
            fit.into(),
            ctx_size_flag.into(),
            self.inputs.context().to_string().into(),
            alias_flag.into(),
            self.inputs.alias().into(),
            api_key_file_flag.into(),
            key.into(),
        ])
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    OwnerLost,
    Cancelled,
    Exited,
}

fn valid_key(bytes: &[u8]) -> bool {
    bytes.len() == 64
        && bytes
            .iter()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
/// Write the reviewed gateway model's private upstream credential once.
/// Keep the writer open to maintain ownership. Any subsequent byte cancels.
pub fn provision(input: &mut std::process::ChildStdin, key: &str) -> io::Result<()> {
    use std::io::Write;
    if !valid_key(key.as_bytes()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    input.write_all(key.as_bytes())
}

pub struct Watcher {
    key: Zeroizing<String>,
    owner: Pid,
    #[cfg(target_os = "linux")]
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[test]
fn diagnostic_key_binds_watcher_without_disclosing_secret() -> io::Result<()> {
    let key = DiagnosticKey::generate()?;
    let other = DiagnosticKey::generate()?;
    let watcher = Watcher {
        key: key.0.clone(),
        owner: process::getpid(),
        #[cfg(target_os = "linux")]
        lost: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let fingerprint = key.fingerprint();
    assert!(valid_key(key.0.as_bytes()) && valid_key(fingerprint.as_bytes()));
    assert!(fingerprint != key.0.as_str());
    assert_ne!(fingerprint, rlq_vault::records::digest(key.0.as_bytes()));
    assert_ne!(fingerprint, other.fingerprint());
    assert_eq!(fingerprint, watcher.credential_fingerprint());
    Ok(())
}

/// Private upstream credential for one diagnostic. Only the fingerprint
/// belongs in the review. Provision the credential over the watcher pipe.
pub struct DiagnosticKey(Zeroizing<String>);

impl DiagnosticKey {
    pub fn generate() -> io::Result<Self> {
        // The gateway generator uses 32 fresh getrandom bytes and clears them.
        let secret = crate::gateway::secret().map_err(|_| io::ErrorKind::Other)?;
        Ok(Self(Zeroizing::new(secret)))
    }

    pub fn provision(&self, input: &mut std::process::ChildStdin) -> io::Result<()> {
        provision(input, &self.0)
    }

    pub fn fingerprint(&self) -> String {
        diagnostic_fingerprint(&self.0)
    }
}

fn diagnostic_fingerprint(key: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(b"reliquary-diagnostic-credential-v1\0")
        .chain_update(key.as_bytes())
        .finalize();
    rlq_vault::records::hex_digest(digest.into())
}

// The engine is a Unix listener. It needs no outbound socket permission.
// Keep the socket name out of profile syntax and never fall back to a bare
// launch if the system sandbox tool or profile is unavailable.
#[cfg(target_os = "macos")]
fn mac_server(
    spec: &Launch,
    key: &std::path::Path,
    executable: &std::path::Path,
) -> io::Result<Command> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // The isolation probe executes the trusted worker while the session
    // server is still private data. Check the actual command in both phases.
    let program = executable.symlink_metadata()?;
    if !program.is_file() || program.permissions().mode() & 0o111 == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    let mut param = |name: &str, path: &std::path::Path| {
        let mut assignment = OsString::from(name);
        assignment.push("=");
        assignment.push(path);
        cmd.arg("-D").arg(assignment);
    };
    param("RLQ_SOCKET", &spec.cwd.join("engine.sock"));
    param("RLQ_WORK", &spec.cwd);
    param("RLQ_PROGRAM", executable);
    param("RLQ_KEY", key);
    let mut profile = String::from(include_str!("supervision/macos.sb"));
    // Only internal numeric identifiers enter the policy. File names,
    // including quotes, remain literal parameter values. Deny aliases.
    let mut seen = std::collections::BTreeSet::new();
    for (kind, paths, permissions) in [
        ("INPUT", spec.inputs.files(), "file-read-data"),
        (
            "LIB",
            spec.code.libraries(),
            "file-read-data file-map-executable",
        ),
    ] {
        for (i, path) in paths.iter().enumerate() {
            let name = format!("RLQ_{kind}_{i}");
            param(&name, &path.path);
            profile.push_str(&format!(
                "(allow {permissions} (literal (param \"{name}\")))\n"
            ));
        }
    }
    for path in std::iter::once(spec.code.program())
        .chain(spec.inputs.files())
        .chain(spec.code.libraries())
        .map(|asset| asset.path.as_path())
        .chain([key])
    {
        if !path.is_absolute()
            || path.starts_with(&spec.cwd)
            || path.canonicalize()?.as_os_str() != path.as_os_str()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || !seen.insert((meta.dev(), meta.ino())) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    cmd.arg("-p").arg(profile).arg(executable);
    Ok(cmd)
}

// Capture the original model pin before the potentially expensive signed
// runtime scan. Carry this same observation into the running job.
fn before_staging(
    inputs: &SelectedInputs,
    code: &SelectedCode,
    payload: &std::path::Path,
    approved: impl FnOnce(&crate::release::Candidate) -> bool,
) -> io::Result<Option<rlq_vault::disk::ModelTrust>> {
    let deny = io::ErrorKind::PermissionDenied;
    inputs.generation.verify().map_err(|_| deny)?;
    let trust = inputs.watch_pin(payload).map_err(|_| deny)?;
    code.recheck_launch(&inputs.generation, payload, |candidate, home| {
        if !approved(candidate) {
            return Err(deny.into());
        }
        inputs.recheck(home).map_err(|_| deny)?;
        trust
            .as_ref()
            .ok_or(deny)?
            .verify()
            .map_err(|_| deny.into())
    })?;
    Ok(trust)
}

impl Watcher {
    /// Compare to the review binding before creating the private workspace.
    pub fn credential_fingerprint(&self) -> String {
        diagnostic_fingerprint(&self.key)
    }

    pub fn arm(expected: u32) -> io::Result<Self> {
        let owner = process::getppid()
            .filter(|pid| pid.as_raw_pid() as u32 == expected && !pid.is_init())
            .ok_or(io::ErrorKind::PermissionDenied)?;
        if process::getpgrp() != process::getpid()
            || !std::fs::metadata("/dev/fd/0")?.file_type().is_fifo()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(target_os = "linux")]
        let lost = {
            let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            signal_hook::flag::register(signal_hook::consts::SIGUSR1, flag.clone())?;
            process::set_parent_process_death_signal(Some(Signal::USR1))?;
            process::set_child_subreaper(Some(Pid::INIT))?;
            flag
        };
        let mut watch = Self {
            key: Zeroizing::new(String::new()),
            owner,
            #[cfg(target_os = "linux")]
            lost,
        };
        watch.key = watch.receive()?;
        watch.check()?;
        Ok(watch)
    }
    fn receive(&self) -> io::Result<Zeroizing<String>> {
        let start = Instant::now();
        let mut bytes = Zeroizing::new([0u8; 64]);
        let mut remaining = bytes.as_mut_slice();
        while !remaining.is_empty() {
            if start.elapsed() >= Duration::from_secs(2) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let events = self.pipe_events(40)?;
            if events.is_empty() {
                continue;
            }
            if events != PollFlags::IN {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            // Read exactly the remaining bytes without buffering a following cancellation.
            match rustix::io::read(io::stdin(), &mut *remaining) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => remaining = remaining.get_mut(n..).ok_or(io::ErrorKind::InvalidData)?,
                Err(Errno::INTR | Errno::AGAIN) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        if !valid_key(bytes.as_ref()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let key = std::str::from_utf8(bytes.as_ref()).map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(Zeroizing::new(key.to_owned()))
    }
    fn lost(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        process::getppid() != Some(self.owner)
    }
    fn pipe_events(&self, ms: i64) -> io::Result<PollFlags> {
        if self.lost() {
            return Ok(PollFlags::HUP);
        }
        let input = io::stdin();
        let mut fds = [PollFd::new(&input, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: ms * 1_000_000,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) | Err(Errno::INTR) => (),
            Err(e) => return Err(e.into()),
        }
        let [fd] = fds;
        Ok(if self.lost() {
            PollFlags::HUP
        } else {
            fd.revents()
        })
    }
    fn control(&self, ms: i64) -> io::Result<Option<End>> {
        let events = self.pipe_events(ms)?;
        Ok(if events.contains(PollFlags::HUP) {
            Some(End::OwnerLost)
        } else if !events.is_empty() {
            Some(End::Cancelled)
        } else {
            None
        })
    }
    fn check(&self) -> io::Result<()> {
        if self.control(0)?.is_some() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
    /// Check the original parent and cancellation pipe before allocating a session.
    #[cfg(feature = "gateway-http")]
    pub fn ensure_owner(&self) -> io::Result<()> {
        self.check()
    }
    /// A closed control pipe or lost parent ends the session normally.
    /// Data on the control pipe is a protocol error.
    #[cfg(feature = "gateway-http")]
    pub fn owner_closed(&self) -> io::Result<bool> {
        Ok(self.control(0)? == Some(End::OwnerLost))
    }
    pub fn spawn(mut self, mut spec: Launch) -> io::Result<Job> {
        self.check()?;
        spec.code.bind(&spec.payload)?;
        if !spec.code.program().path.is_absolute() || !spec.cwd.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        standard_descriptors()?;
        #[cfg(feature = "gateway-http")]
        if let Some(binding) = &spec.prepared {
            binding.verify(&spec)?;
        }
        let cwd = spec.verify_workspace()?;
        #[cfg(target_os = "linux")]
        let accepted_landlock = spec.accepted_landlock;
        #[cfg(target_os = "macos")]
        let accepted_landlock = false;
        let launch_trust = before_staging(&spec.inputs, &spec.code, &spec.payload, |candidate| {
            spec.release.preflight(
                candidate,
                (std::env::consts::OS, std::env::consts::ARCH),
                accepted_landlock,
            )
        })?;
        self.check()?;
        #[cfg(feature = "gateway-http")]
        let (trust, session) = match spec.prepared.take() {
            Some(binding) => {
                launch_trust
                    .ok_or(io::ErrorKind::PermissionDenied)?
                    .verify()
                    .map_err(|_| io::ErrorKind::PermissionDenied)?;
                binding.verify(&spec)?;
                (Some(binding.trust), Some(binding.session))
            }
            #[cfg(test)]
            None => (launch_trust, None),
            #[cfg(not(test))]
            None => return Err(io::ErrorKind::PermissionDenied.into()),
        };
        #[cfg(not(feature = "gateway-http"))]
        let trust = launch_trust;
        let stage = spec.code.stage(&spec.payload, || self.check().is_err())?;
        let assets = Assets::verify(&self, &spec, stage, trust)?;
        #[cfg(feature = "gateway-http")]
        if let Some(dirs) = &session {
            dirs.verify(&spec)?;
        }
        let directory = spec.cwd.with_file_name("keys");
        let keys = Directory::absolute(&directory).map_err(|_| io::ErrorKind::PermissionDenied)?;
        if keys.identity() != spec.keys || keys.identity() == cwd.identity() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let file = keys
            .engine_file(&self.key)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        let path = directory.join(file.name());
        let credential = Credential {
            directory,
            file,
            key: std::mem::take(&mut self.key),
        };
        credential.verify()?;
        self.check()?;
        let evidence = probe::check(&self, &spec, &path)?;
        credential.verify()?;
        self.check()?;
        #[cfg(feature = "gateway-http")]
        if session.is_some() && !evidence.offline_boundary() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let assets = assets.authorize_server(&self, &spec, &evidence.method)?;
        credential.verify()?;
        #[cfg(target_os = "macos")]
        let mut command = mac_server(&spec, &path, &spec.code.program().path)?;
        #[cfg(target_os = "linux")]
        let policy = assets.read_policy(&path, &credential.file)?;
        #[cfg(target_os = "linux")]
        let (boundary, mut command) = spec.linux_command(&policy)?;
        #[cfg(target_os = "macos")]
        probe::bounded_descriptors()?;
        spec.code.verify_cache(&spec.payload)?;
        assets.recheck_inputs(&spec)?;
        assets.check()?;
        spec.verify_workspace()?;
        self.check()?;
        #[cfg(test)]
        command.args(["--ignored", "--exact", "supervision::tests::leader", "--"]);
        command
            .args(spec.server_args(&path)?)
            .current_dir(&spec.cwd)
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        #[cfg(target_os = "macos")]
        let child = command.spawn()?;
        #[cfg(target_os = "linux")]
        let child = if spec.accepted_landlock {
            landlock::spawn(
                command,
                spec.expected,
                &policy,
                landlock::Target::Server(&evidence.method),
            )?
            .0
        } else if boundary.is_some() {
            landlock::spawn_namespace(command, spec.expected, &policy)?
        } else {
            #[cfg(not(test))]
            return Err(io::ErrorKind::PermissionDenied.into());
            #[cfg(test)]
            command.spawn()?
        };
        let group = Pid::from_child(&child);
        let job = Job {
            #[cfg(target_os = "linux")]
            boundary,
            assets,
            evidence,
            #[cfg(feature = "gateway-http")]
            scope: Scope {
                private_turns: false,
                model: spec.inputs.alias().to_owned(),
                recording: None,
                routes: spec.routes,
            },
            #[cfg(feature = "gateway-http")]
            ready: false,
            #[cfg(feature = "gateway-http")]
            socket: std::sync::OnceLock::new(),
            workspace: cwd,
            endpoint: (spec.cwd.clone(), spec.expected, Instant::now()),
            watch: std::sync::Arc::new(self),
            group,
            child: Some(child),
            credential: Some(credential),
        };
        #[cfg(target_os = "linux")]
        if let Some(boundary) = &job.boundary {
            boundary.wait(job.pid(), || {
                job.watch.check()?;
                if job.exited()? {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Ok(())
            })?;
        }
        job.watch.check()?;
        job.verify_launch()?;
        spec.code.verify_cache(&spec.payload)?;
        if process::getpgid(Some(group))? != group {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(feature = "gateway-http")]
        let job = {
            let mut ready_to_poll = job;
            ready_to_poll.scope.recording =
                generation::Recording::take(spec.inputs, spec.code, spec.payload);
            ready_to_poll
        };
        Ok(job)
    }
}
struct Credential {
    directory: PathBuf,
    file: AccessFile,
    key: Zeroizing<String>,
}
impl Credential {
    fn verify(&self) -> io::Result<()> {
        let dir =
            Directory::absolute(&self.directory).map_err(|_| io::ErrorKind::PermissionDenied)?;
        let bytes = self
            .file
            .read(&dir)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        if !bool::from(bytes.as_ref().ct_eq(self.key.as_bytes())) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}
pub struct Job {
    #[cfg(target_os = "linux")]
    boundary: Option<Boundary>,
    assets: Assets,
    evidence: crate::isolation::Evidence,
    #[cfg(feature = "gateway-http")]
    scope: Scope,
    #[cfg(feature = "gateway-http")]
    ready: bool,
    // Retain the original directory to prevent inode reuse while supervising.
    workspace: Directory,
    endpoint: (PathBuf, Object, Instant),
    #[cfg(feature = "gateway-http")]
    socket: std::sync::OnceLock<rlq_vault::fsx::EngineSocket>,
    credential: Option<Credential>,
    watch: std::sync::Arc<Watcher>,
    group: Pid,
    child: Option<Child>,
}
// macOS can return EPERM to signal zero while a killed group is
// disappearing. Retry only that observation. Only ESRCH proves absence.
fn group_gone(probe: Result<(), Errno>, elapsed: Duration) -> io::Result<bool> {
    match probe {
        Err(Errno::SRCH) => Ok(true),
        #[cfg(target_os = "macos")]
        Err(Errno::PERM) if elapsed < Duration::from_secs(2) => Ok(false),
        Err(e) => Err(e.into()),
        Ok(()) if elapsed >= Duration::from_secs(2) => Err(io::ErrorKind::TimedOut.into()),
        Ok(()) => Ok(false),
    }
}
fn workspace(path: &std::path::Path, expected: Object) -> io::Result<Directory> {
    let dir = Directory::absolute(path).map_err(|_| io::ErrorKind::PermissionDenied)?;
    dir.require_local_write()
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    if dir.identity() != expected {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}
impl Job {
    pub fn isolation(&self) -> &crate::isolation::Evidence {
        &self.evidence
    }
    fn verify_launch(&self) -> io::Result<Directory> {
        #[cfg(target_os = "linux")]
        if let Some(boundary) = &self.boundary {
            boundary.verify(self.pid())?;
        } else if matches!(
            self.evidence.method,
            crate::isolation::Method::LandlockTcp | crate::isolation::Method::LandlockTcpUdp
        ) {
            landlock::check_child(self.pid())?;
        }
        self.assets.check()?;
        self.credential
            .as_ref()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .verify()?;
        self.workspace
            .verify()
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        let dir = workspace(&self.endpoint.0, self.endpoint.1)?;
        #[cfg(feature = "gateway-http")]
        if self.socket.get().is_some_and(
            |expected| !matches!(dir.engine_socket(),Ok(Some(current)) if &current == expected),
        ) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(dir)
    }
    pub fn pid(&self) -> u32 {
        self.group.as_raw_pid() as u32
    }
    // Never reap the leader until the group has been signalled. Its PID
    // must stay reserved even when it exits before its descendants.
    fn exited(&self) -> io::Result<bool> {
        loop {
            match process::waitid(
                WaitId::Pid(self.group),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            ) {
                Err(Errno::INTR) => continue,
                other => return Ok(other?.is_some()),
            }
        }
    }
    pub fn tick(&mut self) -> io::Result<Option<End>> {
        if self.child.is_none() {
            self.stop()?;
            return Ok(Some(End::Exited));
        }
        #[cfg(target_os = "linux")]
        if self.exited()? {
            self.stop()?;
            return Ok(Some(End::Exited));
        }
        if let Err(error) = self.verify_launch() {
            self.stop()?;
            return Err(error);
        }
        let reason = if self.exited()? {
            Some(End::Exited)
        } else {
            self.watch.control(40)?
        };
        if reason.is_some() {
            self.stop()?
        }
        Ok(reason)
    }
    fn remove_credential(&mut self) -> io::Result<()> {
        if let Some(credential) = self.credential.as_mut() {
            credential
                .file
                .remove()
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            self.credential = None;
        }
        Ok(())
    }
    #[cfg(feature = "gateway-http")]
    fn remove_socket(&mut self) -> io::Result<()> {
        if let Some(socket) = self.socket.get() {
            workspace(&self.endpoint.0, self.endpoint.1)?
                .remove_engine_socket(*socket)
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            self.socket.take();
        }
        Ok(())
    }
    pub fn stop(&mut self) -> io::Result<()> {
        let start = Instant::now();
        if self.child.is_some() {
            self.exited()?;
            match process::kill_process_group(self.group, Signal::KILL) {
                Ok(()) | Err(Errno::SRCH) => (),
                Err(e) => return Err(e.into()),
            }
            if let Some(child) = &mut self.child {
                while child.try_wait()?.is_none() {
                    if start.elapsed() >= Duration::from_secs(2) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                self.child = None;
            }
        }
        loop {
            #[cfg(target_os = "linux")]
            loop {
                match process::waitpgid(self.group, process::WaitOptions::NOHANG) {
                    Ok(Some(_)) | Err(Errno::INTR) => continue,
                    Ok(None) | Err(Errno::CHILD) => break,
                    Err(e) => return Err(e.into()),
                }
            }
            if group_gone(
                process::test_kill_process_group(self.group),
                start.elapsed(),
            )? {
                // Evaluate every independent cleanup even when a name was
                // replaced. Keep failed handles for retry and the first error.
                let result = self.remove_credential();
                #[cfg(feature = "gateway-http")]
                let result = result.and(self.remove_socket());
                return result.and(self.assets.cleanup());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.stop();
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(test, target_os = "linux"))]
mod nvidia;
#[cfg(target_os = "linux")]
pub use nvidia::Nvidia;

/// An idle owner pipe must remain open and silent throughout native review.
/// The command reader is suspended while this guard is in use.
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "gateway-http"))]
pub struct GalleryOwner(Pid);

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "gateway-http"))]
impl GalleryOwner {
    pub fn capture() -> io::Result<Self> {
        let parent = process::getppid()
            .filter(|p| !p.is_init())
            .ok_or(io::ErrorKind::PermissionDenied)?;
        if !std::fs::metadata("/dev/fd/0")?.file_type().is_fifo() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let owner = Self(parent);
        if !owner.live() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(owner)
    }

    pub fn live(&self) -> bool {
        let input = io::stdin();
        let mut fds = [PollFd::new(&input, PollFlags::IN)];
        process::getppid() == Some(self.0)
            && matches!(
                poll(
                    &mut fds,
                    Some(&Timespec {
                        tv_sec: 0,
                        tv_nsec: 0
                    })
                ),
                Ok(0)
            )
    }
}

#[cfg(all(feature = "gateway-http", target_os = "macos", target_arch = "aarch64"))]
mod client;
#[cfg(all(feature = "gateway-http", target_os = "macos", target_arch = "aarch64"))]
pub use client::ClientTurn;
