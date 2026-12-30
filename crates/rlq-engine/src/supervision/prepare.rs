//! Assemble the watcher request from the observed vault and the independent
//! host policy. Never accept executable paths, cache locations or route lists.
use super::*;
use crate::archive::stored::selection::select_files;
use owner_release::Approved;
mod client;
pub use client::{ClientLaunch, ReviewedClient};
use std::{io::ErrorKind::PermissionDenied as DENY, path::Path};

#[derive(PartialEq, Eq)]
pub(super) struct SessionDirs {
    root: Object,
    work: Object,
    keys: Object,
}

impl SessionDirs {
    fn capture(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.canonicalize()?.as_os_str() != path.as_os_str() {
            return Err(DENY.into());
        }
        std::os::unix::net::SocketAddr::from_pathname(path.join("work/engine.sock"))?;
        let root = Directory::absolute(path).map_err(|_| DENY)?;
        root.require_local_write().map_err(|_| DENY)?;
        let entries = root.entries().map_err(|_| DENY)?;
        if entries != [("keys".into(), true), ("work".into(), true)] {
            return Err(DENY.into());
        }
        let empty = |name| -> io::Result<Object> {
            let dir = root.child(name).map_err(|_| DENY)?;
            dir.require_local_write().map_err(|_| DENY)?;
            if !dir.entries().map_err(|_| DENY)?.is_empty() {
                return Err(DENY.into());
            }
            dir.verify().map_err(|_| DENY)?;
            Ok(dir.identity())
        };
        let work = empty("work")?;
        let keys = empty("keys")?;
        if work == keys || entries != root.entries().map_err(|_| DENY)? {
            return Err(DENY.into());
        }
        root.verify().map_err(|_| DENY)?;
        Ok(Self {
            root: root.identity(),
            work,
            keys,
        })
    }
}

pub(super) struct Binding {
    pub(super) session: SessionDirs,
    pub(super) trust: rlq_vault::disk::ModelTrust,
}

impl Binding {
    pub(super) fn verify(&self, launch: &Launch) -> io::Result<()> {
        self.trust.verify().map_err(|_| DENY)?;
        self.session.verify(launch)
    }
}

impl SessionDirs {
    pub(super) fn verify(&self, launch: &Launch) -> io::Result<()> {
        if *self != Self::capture(launch.cwd.parent().ok_or(DENY)?)? {
            return Err(DENY.into());
        }
        Ok(())
    }
}

/// One-use request. The caller can never extract a job or supply a prompt.
pub struct OfflineDiagnostic(Launch);

impl OfflineDiagnostic {
    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(super) fn into_launch(self) -> Launch {
        self.0
    }

    /// Run only on the dedicated blocking watcher. Create the async runtime
    /// after the strict descriptor check. Consume the job before returning.
    pub fn run(self, watcher: Watcher) -> io::Result<PendingChat> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(DENY.into());
        }
        let job = watcher.spawn(self.0)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async move {
            let ready = job.wait_ready().await.map_err(|_| DENY)?;
            ready.finish_chat().await.map_err(|_| DENY.into())
        })
    }
}

/// Descriptor-free evidence held during approval. Only binding a fresh
/// private session can turn this review into a one-use watcher request.
pub struct ReviewedDiagnostic {
    release: Approved,
    inputs: SelectedInputs,
    trust: rlq_vault::disk::ModelTrust,
    code: SelectedCode,
    payload: PathBuf,
    candidate: crate::release::Candidate,
}

impl ReviewedDiagnostic {
    /// Check the host policy, signed runtime, private cache and pinned model
    /// without creating a session. No approved releases are shipped yet.
    pub fn review(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
    ) -> io::Result<Self> {
        if cfg!(target_os = "linux") && sysinfo::System::distribution_id() != "ubuntu" {
            return Err(DENY.into());
        }
        let (target, method) =
            owner_release::strict_target((std::env::consts::OS, std::env::consts::ARCH))
                .ok_or(DENY)?;
        let release = Approved::for_host(version, target, &method, false)?;
        Self::review_with(inputs, profile, version, key, target, release)
    }

    pub(super) fn review_with(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
        target: &str,
        release: Approved,
    ) -> io::Result<Self> {
        let os = sysinfo::System::os_version().map_err(|_| DENY)?;
        let home = Directory::absolute(profile).map_err(|_| DENY)?;
        home.require_local_write().map_err(|_| DENY)?;
        let trust = inputs.profile_trust(profile).map_err(|_| DENY)?;
        inputs.recheck(&home).map_err(|_| DENY)?;
        let versions = inputs.generation.runtime_versions().map_err(|_| DENY)?;
        let (candidate, code) = select_files(&versions, &home, target, &os, key, Some(version))
            .map_err(|_| DENY)?
            .ok_or(DENY)?;
        if !release.preflight(
            &candidate,
            (std::env::consts::OS, std::env::consts::ARCH),
            false,
        ) {
            return Err(DENY.into());
        }
        let payload = code.cache_payload(profile)?;
        inputs.recheck(&home).map_err(|_| DENY)?;
        versions.verify().map_err(|_| DENY)?;
        home.verify().map_err(|_| DENY)?;
        trust.verify().map_err(|_| DENY)?;
        Ok(Self {
            release,
            inputs,
            trust,
            code,
            payload,
            candidate,
        })
    }

    pub fn candidate(&self) -> &crate::release::Candidate {
        &self.candidate
    }

    /// Revalidate the original pin and selected files. Replacing either
    /// with an otherwise valid copy must not refresh an outstanding review.
    pub fn verify(&self) -> io::Result<()> {
        self.trust.verify().map_err(|_| DENY)?;
        self.code
            .recheck_launch(&self.inputs.generation, &self.payload, |candidate, home| {
                home.require_local_write().map_err(|_| DENY)?;
                if !self.release.preflight(
                    candidate,
                    (std::env::consts::OS, std::env::consts::ARCH),
                    false,
                ) {
                    return Err(DENY.into());
                }
                self.inputs.recheck(home).map_err(|_| DENY.into())
            })?;
        self.trust.verify().map_err(|_| DENY.into())
    }

    /// Consume this review after approval. Require a fresh private session
    /// with empty work and keys directories on both sides of verification.
    pub fn bind(self, session: &Path) -> io::Result<OfflineDiagnostic> {
        self.prepare(session, generation::ROUTE)
            .map(OfflineDiagnostic)
    }

    // Private to the sealed review paths. Neither public API accepts routes.
    fn prepare(self, session: &Path, route: &'static str) -> io::Result<Launch> {
        let dirs = SessionDirs::capture(session)?;
        self.verify()?;
        let spec = Launch {
            release: self.release,
            #[cfg(target_os = "linux")]
            accepted_landlock: false,
            #[cfg(all(test, target_os = "linux"))]
            lifecycle_only: false,
            application_offline: true,
            routes: vec![route.into()],
            inputs: self.inputs,
            code: self.code,
            payload: self.payload,
            cwd: session.join("work"),
            expected: dirs.work,
            keys: dirs.keys,
            prepared: Some(Binding {
                session: dirs,
                trust: self.trust,
            }),
        };
        spec.prepared.as_ref().ok_or(DENY)?.verify(&spec)?;
        Ok(spec)
    }
}

/// Interactive chat is independently approved. Neither the caller nor the
/// chat session can exchange this capability for a general gateway job.
pub struct ReviewedChat(ReviewedDiagnostic);
pub struct ChatLaunch(Launch);

impl ReviewedChat {
    pub fn review(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
    ) -> io::Result<Self> {
        if cfg!(target_os = "linux") && sysinfo::System::distribution_id() != "ubuntu" {
            return Err(DENY.into());
        }
        let (target, method) =
            owner_release::strict_target((std::env::consts::OS, std::env::consts::ARCH))
                .ok_or(DENY)?;
        let release = Approved::for_chat(version, target, &method)?;
        ReviewedDiagnostic::review_with(inputs, profile, version, key, target, release).map(Self)
    }

    pub fn candidate(&self) -> &crate::release::Candidate {
        self.0.candidate()
    }

    pub fn verify(&self) -> io::Result<()> {
        self.0.verify()
    }

    pub fn bind(self, session: &Path) -> io::Result<ChatLaunch> {
        self.0.prepare(session, comparison::ROUTE).map(ChatLaunch)
    }

    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(in crate::supervision) fn fixture(verified: ReviewedDiagnostic) -> Self {
        Self(verified)
    }
}

impl ChatLaunch {
    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(in crate::supervision) fn into_launch(self) -> Launch {
        self.0
    }

    /// Enter on a dedicated blocking watcher before creating an async runtime.
    pub fn start(self, watcher: Watcher, content: &str) -> io::Result<super::VaultChat> {
        let job = self.0.start_private_turns(watcher, content)?;
        super::VaultChat::new(job, content)
    }
}

/// A timed comparison needs a separate owner grant even when the identical
/// signed build and model are already eligible for the fixed diagnostic.
pub struct ReviewedComparison(ReviewedDiagnostic);
pub struct ComparisonLaunch(Launch);

impl ReviewedComparison {
    pub fn review(
        inputs: SelectedInputs,
        profile: &Path,
        version: &str,
        key: &str,
    ) -> io::Result<Self> {
        if cfg!(target_os = "linux") && sysinfo::System::distribution_id() != "ubuntu" {
            return Err(DENY.into());
        }
        let (target, method) =
            owner_release::strict_target((std::env::consts::OS, std::env::consts::ARCH))
                .ok_or(DENY)?;
        let release = Approved::for_comparison(version, target, &method)?;
        ReviewedDiagnostic::review_with(inputs, profile, version, key, target, release).map(Self)
    }

    pub fn candidate(&self) -> &crate::release::Candidate {
        self.0.candidate()
    }

    pub fn verify(&self) -> io::Result<()> {
        self.0.verify()
    }

    pub fn bind(self, session: &Path) -> io::Result<ComparisonLaunch> {
        self.0
            .prepare(session, comparison::ROUTE)
            .map(ComparisonLaunch)
    }

    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(in crate::supervision) fn fixture(verified: ReviewedDiagnostic) -> Self {
        Self(verified)
    }
}

impl ComparisonLaunch {
    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    pub(in crate::supervision) fn into_launch(self) -> Launch {
        self.0
    }

    /// Blocking watcher entry point. Spawn with standard descriptors only,
    /// then drive authenticated readiness before accepting comparison prompts.
    pub fn start(self, watcher: Watcher, content: &str) -> io::Result<Job> {
        let job = self.0.start_private_turns(watcher, content)?;
        job.comparison_identity(content).map_err(|_| DENY)?;
        Ok(job)
    }
}

impl Launch {
    fn start_private_turns(self, watcher: Watcher, content: &str) -> io::Result<Job> {
        if tokio::runtime::Handle::try_current().is_ok()
            || !valid_key(content.as_bytes())
            || !self.application_offline
            || self.routes.as_slice() != [comparison::ROUTE]
        {
            return Err(DENY.into());
        }
        watcher.ensure_owner()?;
        let mut job = watcher.spawn(self)?;
        job.scope.private_turns = true;
        let job = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(job.wait_ready())
            .map_err(|_| DENY)?;
        // Each typed caller must bind its own content before returning the handle.
        Ok(job)
    }
}

#[test]
fn require_private_empty_session_and_short_socket() -> Result<(), Box<dyn std::error::Error>> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let base = Path::new("/tmp").canonicalize()?;
    let leaf = crate::gateway::secret().map_err(|_| "session")?;
    let session = base.join(&leaf);
    let root = Directory::absolute(&base)?.mkdir(&leaf)?;
    let work = root.mkdir("work")?;
    assert!(SessionDirs::capture(&session).is_err());
    root.mkdir("keys")?;
    let held = SessionDirs::capture(&session)?;
    assert!(SessionDirs::capture(&session.join(".")).is_err());
    fs::set_permissions(session.join("keys"), fs::Permissions::from_mode(0o755))?;
    assert!(SessionDirs::capture(&session).is_err());
    fs::set_permissions(session.join("keys"), fs::Permissions::from_mode(0o700))?;
    assert!(held == SessionDirs::capture(&session)?);
    let long = "a".repeat(42);
    let nested = work.mkdir(&long)?;
    nested.mkdir("work")?;
    nested.mkdir("keys")?;
    assert!(SessionDirs::capture(&session.join("work").join(long)).is_err());
    assert!(SessionDirs::capture(&session).is_err());
    fs::remove_dir_all(session)?;
    Ok(())
}
