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

pub(crate) struct SelectedCode {
    location: Location,
    server: Asset,
    libraries: Vec<Asset>,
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
                Role::Library => libraries.push(asset),
                Role::Cli | Role::Notice => (),
            }
        }
        Ok(Self {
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
    pub(crate) fn verify_cache(&self, root: &Path) -> std::io::Result<()> {
        use std::io::ErrorKind::PermissionDenied;
        match &self.location {
            Location::Missing => Err(PermissionDenied.into()),
            Location::Cache(snapshot) => snapshot
                .check_path(root)
                .map_err(|_| PermissionDenied.into()),
            #[cfg(test)]
            Location::Fixture => Ok(()),
        }
    }

    pub(crate) fn program(&self) -> &Asset {
        &self.server
    }
    pub(crate) fn libraries(&self) -> &[Asset] {
        &self.libraries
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

    #[cfg(test)]
    pub(crate) fn fixture(server: Asset, libraries: Vec<Asset>) -> Self {
        Self {
            server,
            libraries,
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
    missing.location = Location::Missing;
    assert!(missing.bind(&root).is_err());
    let mut set = code("lib/leaf.dylib");
    set.bind(&root)?;
    assert_eq!(set.program().path, root.join("bin/llama-server"));
    assert!(matches!(set.libraries(),[lib] if lib.path==root.join("lib/leaf.dylib")));
    assert!(set.bind(&root).is_err());
    Ok(())
}
