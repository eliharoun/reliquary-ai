//! One static image policy for signed payloads, without invoking a host loader.
#[cfg(unix)]
use super::portable::File;
use super::portable::{Manifest, Role, authenticated};
use super::*;
use PortableError::{self as Failure, Payload};
use std::collections::BTreeSet;

pub(super) mod dependencies;
mod imports;
mod macho;

pub(crate) const ELF_SYSTEM: &[&str] = &[
    "libc.so.6",
    "libpthread.so.0",
    "libm.so.6",
    "libdl.so.2",
    "librt.so.1",
    "libgcc_s.so.1",
    "libstdc++.so.6",
];

#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DependencyStatus {
    Matched,
    Unresolved,
    Unsupported,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PortableInspectionError {
    Inventory(PortableError),
    Manifest(rlq_vault::fsx::Failure),
    Storage(rlq_vault::fsx::Failure),
}

/// Authenticate and inspect the same held payload files. The caller must
/// still verify the complete snapshot before reporting any results.
pub fn inspect_portable_engine(
    version: &str,
    target: &str,
    key: &str,
    reader: &mut rlq_vault::EngineSnapshot,
) -> Result<(PortableManifest, DependencyStatus), PortableInspectionError> {
    use PortableInspectionError::{Inventory, Storage};
    let (raw, sig) = reader
        .manifest(version, Some(target))
        .map_err(PortableInspectionError::Manifest)?;
    let manifest: Manifest = authenticated(key, &raw, &sig).map_err(Inventory)?;
    manifest.inventory(version, target).map_err(Inventory)?;
    let checked = manifest.portable(&raw);
    let mut graph = dependencies::Graph::new(&manifest).map_err(Inventory)?;
    // Borrow names from the authenticated inventory, never from directory
    // enumeration. Count each notice as well as every executable and library.
    let mut pending: BTreeSet<_> = checked.files.keys().map(String::as_str).collect();
    let mut unexpected = false;
    reader
        .inspect_payload(version, target, &checked.files, &mut |path, file| {
            if let Some(name) = pending.take(path) {
                graph.inspect(name, file);
            } else {
                unexpected = true;
            }
        })
        .map_err(Storage)?;
    if unexpected || !pending.is_empty() {
        return Err(Inventory(Payload));
    }
    let status = graph.status().map_err(Inventory)?;
    Ok((checked, status))
}
