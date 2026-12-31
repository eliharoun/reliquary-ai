//! Private role projection of an authenticated and checked server payload.
//! No serialization, executable permission, or public construction.
use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub(crate) struct Asset {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) digest: String,
}

enum Location {
    Missing,
    Cache(Box<cache::Snapshot>),
    #[cfg(test)]
    Fixture,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) struct Review {
    pub(super) runtime: crate::release::Candidate,
    pub(super) key: String,
    pub(super) os: String,
    pub(super) versions: rlq_vault::fsx::Object,
}

pub(crate) struct SelectedCode {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) review: Option<Review>,
    location: Location,
    server: Asset,
    libraries: Vec<Asset>,
    required: BTreeSet<usize>,
    required_system: BTreeSet<String>,
}

impl SelectedCode {
    pub(super) fn from_checked(data: &Checked) -> Result<Self, Failure> {
        if !data.evidence.recovery_verified
            || data.evidence.static_dependencies != DependencyStatus::Matched
        {
            return Err(Payload);
        }
        let mut server = None;
        let mut libraries = Vec::new();
        let mut required = BTreeSet::new();
        for file in &data.roles {
            let asset = Asset {
                path: PathBuf::from(&file.path),
                size: file.size,
                digest: file.sha256.clone(),
            };
            match file.role {
                Role::Server => {
                    if server.replace(asset).is_some() {
                        return Err(Payload);
                    }
                }
                Role::Library => {
                    if data.required.contains(&file.path) {
                        required.insert(libraries.len());
                    }
                    libraries.push(asset);
                }
                Role::Cli | Role::Quantizer | Role::Notice => (),
            }
        }
        if required.len() != data.required.len() {
            return Err(Payload);
        }
        Ok(Self {
            required,
            required_system: data.required_system.clone(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            review: None,
            location: Location::Missing,
            server: server.ok_or(Payload)?,
            libraries,
        })
    }

    pub(super) fn with_cache(mut self, plan: CachePlan<'_>) -> Self {
        if let Some(snapshot) = plan.snapshot {
            self.location = Location::Cache(snapshot);
        }
        self
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn cache_payload(&self, home: &Path) -> std::io::Result<PathBuf> {
        use std::io::ErrorKind::PermissionDenied;
        let Location::Cache(snapshot) = &self.location else {
            return Err(PermissionDenied.into());
        };
        snapshot
            .payload_path(home)
            .map_err(|_| PermissionDenied.into())
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn verify_cache(&self, root: &Path) -> std::io::Result<()> {
        use std::io::ErrorKind::PermissionDenied;
        match &self.location {
            Location::Missing => Err(PermissionDenied.into()),
            Location::Cache(_) => {
                let home = root
                    .parent()
                    .and_then(Path::parent)
                    .ok_or(PermissionDenied)?;
                if self.cache_payload(home)?.as_os_str() != root.as_os_str() {
                    return Err(PermissionDenied.into());
                }
                Ok(())
            }
            #[cfg(test)]
            Location::Fixture => Ok(()),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn recheck_launch(
        &self,
        generation: &rlq_vault::layout::Generation,
        payload: &Path,
        review: impl FnOnce(&crate::release::Candidate, &Directory) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        use std::io::ErrorKind::PermissionDenied as Deny;
        #[cfg(test)]
        if matches!(self.location, Location::Fixture) {
            return Ok(());
        }
        let versions = generation.runtime_versions().map_err(|_| Deny)?;
        let base = payload.parent().and_then(Path::parent).ok_or(Deny)?;
        let home = Directory::absolute(base).map_err(|_| Deny)?;
        let candidate = self.recheck_selection(&versions, &home, payload)?;
        review(&candidate, &home)?;
        home.verify().map_err(|_| Deny)?;
        self.verify_cache(payload)?;
        generation.verify().map_err(|_| Deny.into())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn recheck_selection(
        &self,
        versions: &Directory,
        home: &Directory,
        payload: &Path,
    ) -> std::io::Result<crate::release::Candidate> {
        use std::io::ErrorKind::PermissionDenied as Deny;
        let review = self.review.as_ref().ok_or(Deny)?;
        let old = &review.runtime;
        let Location::Cache(snapshot) = &self.location else {
            return Err(Deny.into());
        };
        if !old.cache_verified
            || review.versions != versions.identity()
            || old.server_sha256 != self.server.digest
        {
            return Err(Deny.into());
        }
        self.verify_cache(payload)?;
        snapshot.check_home(home).map_err(|_| Deny)?;
        let (current, code) = selection::select_files(
            versions,
            home,
            &old.target,
            &review.os,
            &review.key,
            Some(&old.version),
        )
        .map_err(|_| Deny)?
        .ok_or(Deny)?;
        if !current.cache_verified
            || code.required_system() != self.required_system()
            || current.commit != old.commit
            || current.version != old.version
            || current.target != old.target
            || current.signer != old.signer
            || current.server_sha256 != old.server_sha256
            || current.manifest_sha256 != old.manifest_sha256
            || current.source_manifest_sha256 != old.source_manifest_sha256
        {
            return Err(Deny.into());
        }
        versions.verify().map_err(|_| Deny)?;
        self.verify_cache(payload)?;
        Ok(current)
    }

    #[cfg(all(
        feature = "gateway-http",
        any(target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn recordable(&self) -> bool {
        self.review.as_ref().is_some_and(|r| {
            r.runtime.cache_verified && r.runtime.server_sha256 == self.server.digest
        })
    }

    #[cfg(all(
        feature = "gateway-http",
        any(target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn reviewed_manifest(&self) -> Option<&str> {
        Some(&self.review.as_ref()?.runtime.manifest_sha256)
    }

    pub(crate) fn program(&self) -> &Asset {
        &self.server
    }
    pub(crate) fn libraries(&self) -> &[Asset] {
        &self.libraries
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn required_system(&self) -> &BTreeSet<String> {
        &self.required_system
    }
    // Indices survive rebinding from the cache to the disposable session.
    pub(crate) fn required_libraries(&self) -> impl Iterator<Item = &Asset> {
        self.libraries
            .iter()
            .enumerate()
            .filter_map(|(i, asset)| self.required.contains(&i).then_some(asset))
    }
    pub(super) fn size(&self) -> Result<u64, Failure> {
        self.libraries
            .iter()
            .try_fold(self.server.size, |n, f| n.checked_add(f.size))
            .ok_or(Payload)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn bind(&mut self, root: &Path) -> std::io::Result<()> {
        use std::io::ErrorKind::PermissionDenied;
        if !root.is_absolute() || root.canonicalize()?.as_os_str() != root.as_os_str() {
            return Err(PermissionDenied.into());
        }
        self.verify_cache(root)?;
        for asset in std::iter::once(&mut self.server).chain(&mut self.libraries) {
            if !asset
                .path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
                || asset.path.as_os_str().is_empty()
            {
                return Err(PermissionDenied.into());
            }
            asset.path = root.join(&asset.path);
        }
        Ok(())
    }

    // Budget one allocation unit per distinct directory, including the
    // session root. Only the signed server and its libraries are copied.
    pub(super) fn stage_peak(&self, unit: u64, root: &Path) -> Result<u64, Failure> {
        if unit == 0 {
            return Err(Payload);
        }
        let mut dirs = std::collections::BTreeSet::new();
        let mut units = 0u64;
        for asset in std::iter::once(&self.server).chain(&self.libraries) {
            let relative = asset.path.strip_prefix(root).map_err(|_| Payload)?;
            if relative.is_absolute() {
                return Err(Payload);
            }
            dirs.extend(relative.ancestors().skip(1));
            units = units
                .checked_add(asset.size.div_ceil(unit))
                .ok_or(Payload)?;
        }
        units
            .checked_add(dirs.len() as u64)
            .and_then(|v| v.checked_mul(unit))
            .ok_or(Payload)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn stage(
        &mut self,
        root: &Path,
        mut cancelled: impl FnMut() -> bool,
    ) -> std::io::Result<Option<(rlq_vault::fsx::SessionTree, PathBuf)>> {
        use std::io::ErrorKind::{PermissionDenied as Denied, StorageFull};
        let snapshot = match &self.location {
            Location::Missing => return Err(Denied.into()),
            Location::Cache(s) => s,
            #[cfg(test)]
            Location::Fixture => return Ok(None),
        };
        self.verify_cache(root)?;
        let base = root.parent().and_then(Path::parent).ok_or(Denied)?;
        let home = Directory::absolute(base).map_err(|_| Denied)?;
        snapshot.check_home(&home).map_err(|_| Denied)?;
        let (unit, free) = home.available().map_err(|_| Denied)?;
        let source = Directory::absolute(root).map_err(|_| Denied)?;
        let peak = self.stage_peak(unit, root).map_err(|_| Denied)?;
        if peak.checked_add(2 << 30).is_none_or(|n| n > free) {
            return Err(StorageFull.into());
        }
        // Selection may predate a remount. Check the held parent before
        // creating the first session directory, not the vault or /tmp.
        #[cfg(target_os = "linux")]
        home.require_server_storage().map_err(|_| Denied)?;
        let mut stage = rlq_vault::fsx::SessionTree::new(&home).map_err(|e| e.0)?;
        let path = base.join(stage.name());
        for asset in std::iter::once(&self.server).chain(&self.libraries) {
            let relative = asset
                .path
                .strip_prefix(root)
                .map_err(|_| Denied)?
                .to_str()
                .ok_or(Denied)?;
            let stamp = snapshot
                .stamps
                .get(&format!("payload/{relative}"))
                .ok_or(Denied)?;
            if stamp.len != asset.size {
                return Err(Denied.into());
            }
            stage
                .copy(
                    relative,
                    source.read_path(relative).map_err(|_| Denied)?,
                    *stamp,
                    &asset.digest,
                    &mut cancelled,
                )
                .map_err(|e| e.0)?;
        }
        self.verify_cache(root)?;
        stage.verify(&path).map_err(|_| Denied)?;
        for asset in std::iter::once(&mut self.server).chain(&mut self.libraries) {
            asset.path = path.join(asset.path.strip_prefix(root).map_err(|_| Denied)?);
        }
        Ok(Some((stage, path)))
    }

    #[cfg(test)]
    pub(crate) fn fixture(server: Asset, libraries: Vec<Asset>) -> Self {
        Self {
            server,
            libraries,
            required: BTreeSet::new(),
            required_system: BTreeSet::new(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            review: None,
            location: Location::Fixture,
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn code_paths_are_relative_and_bound_once() -> std::io::Result<()> {
    let root = std::env::current_dir()?.canonicalize()?;
    let asset = |path: &str| Asset {
        path: path.into(),
        size: 9,
        digest: "a".repeat(64),
    };
    let code = |path: &str| SelectedCode::fixture(asset("bin/llama-server"), vec![asset(path)]);
    for path in ["", "/tmp/unapproved", "../outside", "bin/../other"] {
        assert!(code(path).bind(&root).is_err());
    }
    let mut missing = code("lib/leaf.dylib");
    assert!(missing.cache_payload(&root).is_err());
    missing.location = Location::Missing;
    assert!(missing.cache_payload(&root).is_err());
    assert!(missing.bind(&root).is_err());
    let mut set = code("lib/leaf.dylib");
    assert_eq!(set.stage_peak(4096, Path::new("")).ok(), Some(5 * 4096));
    assert!(set.stage_peak(0, Path::new("")).is_err());
    assert!(set.stage_peak(u64::MAX, Path::new("")).is_err());
    set.required.insert(0);
    set.required_system.insert("libc.so.6".into());
    set.bind(&root)?;
    assert_eq!(set.required_system(), &BTreeSet::from(["libc.so.6".into()]));
    assert!(
        set.required_libraries()
            .map(|a| &a.path)
            .eq([&root.join("lib/leaf.dylib")])
    );
    assert_eq!(set.program().path, root.join("bin/llama-server"));
    assert!(matches!(set.libraries(),[lib] if lib.path==root.join("lib/leaf.dylib")));
    assert!(set.bind(&root).is_err());
    Ok(())
}
