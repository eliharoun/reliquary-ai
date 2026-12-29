//! Assemble the watcher request from the observed vault and the independent
//! host policy. Never accept executable paths, cache locations or route lists.
use super::*;
use crate::{archive::stored::selection::select_files, isolation::Method};
use owner_release::Approved;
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

impl Launch {
    /// Prepare a strict, offline chat diagnostic in the dedicated watcher.
    /// The caller provides a fresh private session with empty work and keys
    /// directories. No approved releases are shipped yet.
    pub fn offline_chat(
        inputs: SelectedInputs,
        profile: &Path,
        session: &Path,
        version: &str,
        key: &str,
    ) -> io::Result<Self> {
        let (target, method) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => ("macos-arm64-metal", Method::MacSandbox),
            ("linux", arch) if sysinfo::System::distribution_id() == "ubuntu" => {
                let target = match arch {
                    "x86_64" => "linux-x64-cpu",
                    "aarch64" => "linux-arm64-cpu",
                    _ => return Err(DENY.into()),
                };
                (target, Method::Namespace)
            }
            _ => return Err(DENY.into()),
        };
        let release = Approved::for_host(version, target, &method, false)?;
        Self::prepare_chat(inputs, profile, session, version, key, target, release)
    }

    pub(super) fn prepare_chat(
        inputs: SelectedInputs,
        profile: &Path,
        session: &Path,
        version: &str,
        key: &str,
        target: &str,
        release: Approved,
    ) -> io::Result<Self> {
        let dirs = SessionDirs::capture(session)?;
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
        let spec = Self {
            release,
            #[cfg(target_os = "linux")]
            accepted_landlock: false,
            #[cfg(all(test, target_os = "linux"))]
            lifecycle_only: false,
            application_offline: true,
            routes: vec![generation::ROUTE.into()],
            inputs,
            code,
            payload,
            cwd: session.join("work"),
            expected: dirs.work,
            keys: dirs.keys,
            prepared: Some(Binding {
                session: dirs,
                trust,
            }),
        };
        spec.prepared.as_ref().ok_or(DENY)?.verify(&spec)?;
        Ok(spec)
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
