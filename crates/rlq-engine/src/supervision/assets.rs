//! Expected bytes come from the owner's reviewed inventories. A watcher
//! cannot grant trust by hashing whatever happens to occupy a path.
use super::*;
use rlq_vault::fsx::Stamp;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs::File, io::Read, os::unix::fs::MetadataExt};

#[cfg(all(feature = "gateway-http", any(target_os = "linux", test)))]
mod linux;
#[cfg(all(feature = "gateway-http", target_os = "macos"))]
mod mappings;

type Stage = Option<(rlq_vault::fsx::SessionTree, PathBuf)>;

struct Held {
    path: PathBuf,
    file: File,
    stamp: Stamp,
    #[cfg(all(feature = "gateway-http", target_os = "linux"))]
    code: bool,
}

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;
impl Held {
    fn check(&self) -> io::Result<()> {
        let meta = self.path.symlink_metadata()?;
        if !meta.is_file()
            || meta.dev() != self.stamp.device
            || meta.ino() != self.stamp.inode
            || self.path.canonicalize()?.as_os_str() != self.path.as_os_str()
            || Stamp::read(&self.file).map_err(|_| DENY)? != self.stamp
        {
            return Err(DENY.into());
        }
        Ok(())
    }
}

pub(super) struct Assets {
    #[cfg(target_os = "linux")]
    system: linux_files::System,
    files: Vec<Held>,
    trust: Option<rlq_vault::disk::ModelTrust>,
    stage: Stage,
    #[cfg(feature = "gateway-http")]
    rejected: std::sync::OnceLock<()>,
    #[cfg(feature = "gateway-http")]
    required: BTreeSet<String>,
    pub(super) generation: rlq_vault::layout::Generation,
}
fn initial_program_mode(staged: bool, mode: u32) -> bool {
    if staged {
        mode & 0o7777 == 0o600
    } else {
        cfg!(test) && mode & 0o111 != 0
    }
}

#[test]
fn executable_cache_is_not_a_stage() {
    assert!(!initial_program_mode(true, 0o500));
    assert!(!initial_program_mode(true, 0o700));
    assert!(!initial_program_mode(true, 0o644));
    assert!(initial_program_mode(true, 0o600));
    assert!(!initial_program_mode(false, 0o600));
}

impl Assets {
    pub(super) fn verify(
        watcher: &Watcher,
        spec: &Launch,
        stage: Stage,
        trust: Option<rlq_vault::disk::ModelTrust>,
    ) -> io::Result<Self> {
        spec.inputs.generation.verify().map_err(|_| DENY)?;
        if spec.inputs.files().is_empty() {
            return Err(DENY.into());
        }
        if let Some(pin) = &trust {
            pin.verify().map_err(|_| DENY)?;
        } else if stage.is_some() {
            return Err(DENY.into());
        }
        let mut files = vec![];
        let mut identities = BTreeSet::new();
        let mut buf = vec![0u8; 256 * 1024];
        for (i, asset) in std::iter::once(spec.code.program())
            .chain(spec.inputs.files())
            .chain(spec.code.libraries())
            .enumerate()
        {
            watcher.check()?;
            let path = &asset.path;
            if !path.is_absolute()
                || path.starts_with(&spec.cwd)
                || path.starts_with(spec.cwd.with_file_name("keys"))
                || path.canonicalize()?.as_os_str() != path.as_os_str()
                || !valid_key(asset.digest.as_bytes())
                || asset.size == 0
            {
                return Err(DENY.into());
            }
            let parent = Directory::absolute(path.parent().ok_or(DENY)?).map_err(|_| DENY)?;
            let mut file = parent
                .read(path.file_name().and_then(|s| s.to_str()).ok_or(DENY)?)
                .map_err(|_| DENY)?;
            let stamp = Stamp::read(&file).map_err(|_| DENY)?;
            if !identities.insert((stamp.device, stamp.inode))
                || stamp.len != asset.size
                || (i == 0 && !initial_program_mode(stage.is_some(), file.metadata()?.mode()))
            {
                return Err(DENY.into());
            }
            let mut digest = Sha256::new();
            let mut remaining = stamp.len;
            loop {
                watcher.check()?;
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                remaining = remaining.checked_sub(n as u64).ok_or(DENY)?;
                digest.update(buf.get(..n).ok_or(DENY)?);
            }
            if remaining != 0
                || rlq_vault::records::hex_digest(digest.finalize().into()) != asset.digest
            {
                return Err(DENY.into());
            }
            files.push(Held {
                #[cfg(all(feature = "gateway-http", target_os = "linux"))]
                code: i == 0 || i > spec.inputs.files().len(),
                path: path.clone(),
                file,
                stamp,
            });
        }
        #[cfg(target_os = "linux")]
        let system = linux_files::System::capture()?;
        #[cfg(target_os = "linux")]
        let system_paths = system.required(spec.code.required_system())?;
        #[cfg(all(target_os = "linux", not(feature = "gateway-http")))]
        drop(system_paths);
        #[cfg(feature = "gateway-http")]
        let required = {
            #[cfg(target_os = "linux")]
            let mut paths = system_paths;
            #[cfg(not(target_os = "linux"))]
            let mut paths = BTreeSet::new();
            for lib in spec.code.required_libraries() {
                if !paths.insert(lib.path.to_str().ok_or(DENY)?.to_owned()) {
                    return Err(DENY.into());
                }
            }
            paths
        };
        let assets = Self {
            #[cfg(target_os = "linux")]
            system,
            #[cfg(feature = "gateway-http")]
            rejected: std::sync::OnceLock::new(),
            #[cfg(feature = "gateway-http")]
            required,
            stage,
            trust,
            files,
            generation: spec.inputs.generation.clone(),
        };
        assets.check()?;
        Ok(assets)
    }
    #[cfg(target_os = "linux")]
    pub(super) fn read_policy(
        &self,
        key: &std::path::Path,
        credential: &AccessFile,
    ) -> io::Result<linux_files::Policy> {
        self.system.check()?;
        let mut policy = self.system.policy.clone();
        for (i, held) in self.files.iter().enumerate() {
            held.check()?;
            policy.add(
                &held.path,
                Object {
                    device: held.stamp.device,
                    inode: held.stamp.inode,
                },
                i == 0,
            )?;
        }
        policy.add(key, credential.identity().map_err(|_| DENY)?, false)?;
        Ok(policy)
    }
    pub(super) fn recheck_inputs(&self, spec: &Launch) -> io::Result<()> {
        #[cfg(test)]
        if self.stage.is_none() {
            return Ok(());
        }
        Self::check_selection(spec)
    }
    fn check_selection(spec: &Launch) -> io::Result<()> {
        let base = spec
            .payload
            .parent()
            .and_then(std::path::Path::parent)
            .ok_or(DENY)?;
        let home = Directory::absolute(base).map_err(|_| DENY)?;
        spec.inputs.recheck(&home).map_err(|_| DENY)?;
        if Directory::absolute(base).map_err(|_| DENY)?.identity() != home.identity() {
            return Err(DENY.into());
        }
        Ok(())
    }
    // Consume the preflight state. Errors drop the tree and revoke via the
    // original held file, including errors between activation and spawn.
    pub(super) fn authorize_server(
        mut self,
        watcher: &Watcher,
        spec: &Launch,
        method: &crate::isolation::Method,
    ) -> io::Result<Self> {
        self.check()?;
        let Some((tree, root)) = &mut self.stage else {
            #[cfg(test)]
            return Ok(self);
            #[cfg(not(test))]
            return Err(DENY.into());
        };
        let held = self.files.first_mut().ok_or(DENY)?;
        if held.path != spec.code.program().path {
            return Err(DENY.into());
        }
        #[cfg(target_os = "linux")]
        namespace::native::require_user()?;
        #[cfg(target_os = "linux")]
        let accepted_landlock = spec.accepted_landlock;
        #[cfg(target_os = "macos")]
        let accepted_landlock = false;
        watcher.check()?;
        {
            // Repeat the signed selection after probing. The approved
            // fingerprints are independent of all vault and cache inputs.
            let versions = self.generation.runtime_versions().map_err(|_| DENY)?;
            let base = spec
                .payload
                .parent()
                .and_then(std::path::Path::parent)
                .ok_or(DENY)?;
            let home = Directory::absolute(base).map_err(|_| DENY)?;
            let candidate = spec
                .code
                .recheck_selection(&versions, &home, &spec.payload)?;
            if !spec.release.matches(
                &candidate,
                (std::env::consts::OS, std::env::consts::ARCH),
                method,
                accepted_landlock,
            ) {
                return Err(DENY.into());
            }
        }
        watcher.check()?;
        #[cfg(target_os = "macos")]
        signature::verify(
            &spec.code,
            tree,
            root,
            spec.release.developer_team()?,
            || watcher.check(),
        )?;
        spec.code.verify_cache(&spec.payload)?;
        Self::check_selection(spec)?;
        self.generation.verify().map_err(|_| DENY)?;
        held.check()?;
        watcher.check()?;
        let relative = held
            .path
            .strip_prefix(&*root)
            .map_err(|_| DENY)?
            .to_str()
            .ok_or(DENY)?;
        #[cfg(target_os = "linux")]
        self.system.check()?;
        held.stamp = tree
            .arm_session_server(
                root,
                relative,
                held.stamp,
                &spec.code.program().digest,
                || watcher.check().is_err(),
            )
            .map_err(|e| e.0)?;
        self.check()?;
        spec.code.verify_cache(&spec.payload)?;
        Ok(self)
    }
    #[cfg(feature = "gateway-http")]
    pub(super) fn after_server_response(&mut self) -> Result<(), Reason> {
        if let Some((tree, _)) = &mut self.stage
            && let Some(stamp) = tree.disarm_session_server().map_err(|_| Reason::Identity)?
        {
            let held = self.files.first_mut().ok_or(Reason::Identity)?;
            if (held.stamp.device, held.stamp.inode) != (stamp.device, stamp.inode) {
                return Err(Reason::Identity);
            }
            held.stamp = stamp;
            self.check().map_err(|_| Reason::Identity)?;
        }
        Ok(())
    }
    #[cfg(feature = "gateway-http")]
    pub(super) fn take_stopped_trust(&mut self) -> io::Result<rlq_vault::disk::ModelTrust> {
        if self.stage.is_some() {
            return Err(DENY.into());
        }
        let trust = self.trust.take().ok_or(DENY)?;
        trust.verify().map_err(|_| DENY)?;
        Ok(trust)
    }
    pub(super) fn cleanup(&mut self) -> io::Result<()> {
        if let Some((stage, _)) = &mut self.stage {
            stage.remove().map_err(|_| DENY)?;
            self.stage = None;
        }
        Ok(())
    }
    #[cfg(all(test, feature = "gateway-http"))]
    pub(super) fn require_unmapped_fixture(&mut self) {
        self.required.insert("/missing/fixture.dylib".into());
    }
    pub(super) fn check(&self) -> io::Result<()> {
        #[cfg(feature = "gateway-http")]
        if self.rejected.get().is_some() {
            return Err(DENY.into());
        }
        if let Some((stage, path)) = &self.stage {
            stage.verify(path).map_err(|_| DENY)?;
        }
        if let Some(trust) = &self.trust {
            trust.verify().map_err(|_| DENY)?;
        }
        #[cfg(target_os = "linux")]
        self.system.check()?;
        self.files.iter().try_for_each(Held::check)?;
        self.generation.verify().map_err(|_| DENY.into())
    }
}

#[cfg(feature = "gateway-http")]
use crate::health::Reason;
#[cfg(feature = "gateway-http")]
impl Job {
    // An identity failure in any request invalidates the entire job, even
    // when another request sees the original object again.
    pub(super) fn checked_identity<T>(&self, result: Result<T, Reason>) -> Result<T, Reason> {
        if matches!(result, Err(Reason::Identity)) {
            let _ = self.assets.rejected.set(());
        }
        if self.assets.rejected.get().is_some() {
            return Err(Reason::Identity);
        }
        result
    }
    pub(super) async fn monitor_mappings(&self) -> io::Result<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            self.check_mappings()
                .await
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
        }
    }
    pub(super) async fn check_mappings(&self) -> Result<(), Reason> {
        self.checked_identity(self.inspect_images().await)
    }
    #[cfg(all(test, target_os = "macos", target_arch = "x86_64"))]
    pub(in crate::supervision) async fn missing_loader(&mut self) -> bool {
        match self.mapping_review().await {
            Ok(()) => false,
            Err(mappings::Rejection::Loader) => {
                // A substituted program must still fail independently of dyld.
                self.assets.files.reverse();
                assert_eq!(
                    self.mapping_review().await,
                    Err(mappings::Rejection::Program)
                );
                self.assets.files.reverse();
                assert_eq!(
                    self.mapping_review().await,
                    Err(mappings::Rejection::Loader)
                );
                true
            }
            Err(other) => panic!("unexpected mapping rejection: {other:?}"),
        }
    }
    #[cfg(test)]
    pub(in crate::supervision) async fn reject_wrong_program(&mut self) {
        #[cfg(target_os = "macos")]
        assert_eq!(self.mapping_review().await, Ok(()));
        assert_eq!(self.check_mappings().await, Ok(()));
        self.assets.files.reverse();
        assert_eq!(self.check_mappings().await, Err(Reason::Identity));
        self.assets.files.reverse();
        assert_eq!(self.alive(), Err(Reason::Identity));
    }
}
