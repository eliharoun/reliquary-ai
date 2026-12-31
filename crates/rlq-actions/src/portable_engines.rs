//! Read-only runtime integrity checks. Recovery is checked independently
//! for each signed set. Neither this nor static imports authorize execution.
use super::{Fault, Result, evidence_error, export_path};
use rlq_engine::archive::{
    PortableError, PortableInspectionError, inspect_portable_engine, verify_portable_source,
};
use rlq_engine::release::{EXTRA, STANDARD, stable_tag};
use rlq_vault::{EngineSnapshot, fsx::Failure};
use serde_json::{Value, json};
use std::path::Path;

fn inventory_error(error: PortableError) -> Fault {
    match error {
        PortableError::Authentication => Fault::UnknownIdentity,
        PortableError::Payload => Fault::Damage,
    }
}

fn manifest_error(error: Failure) -> Fault {
    if error.0 == std::io::ErrorKind::NotFound {
        Fault::UnknownIdentity
    } else {
        evidence_error(error)
    }
}

fn package_error(error: Failure) -> Fault {
    if error.0 == std::io::ErrorKind::NotFound {
        Fault::Damage
    } else {
        evidence_error(error)
    }
}

/// Check all present sources and targets. Discard the entire result on
/// failure, including a change to an earlier package during a later read.
pub fn portable_verified_engines(path: &Path, key: &str) -> Result<Value> {
    rlq_vault::records::public(key).map_err(|_| Fault::UnknownIdentity)?;
    let path = export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let mut reader = EngineSnapshot::open(path, stable_tag, |name| {
        STANDARD.iter().chain(EXTRA).any(|(id, _)| *id == name)
    })
    .map_err(evidence_error)?;
    let mut versions = Vec::new();
    for (version, (directories, source_present)) in reader.folders().clone() {
        let mut commit = None;
        let mut source = None;
        if source_present {
            let (raw, sig) = reader.manifest(&version, None).map_err(manifest_error)?;
            let archive = reader.source(&version).map_err(package_error)?;
            let checked = verify_portable_source(&version, key, &raw, &sig, archive)
                .map_err(inventory_error)?;
            let (bytes, digest) = checked.files.get("source.tar.gz").ok_or(Fault::Damage)?;
            let recovery = reader
                .recovery(&version, None, &checked.files)
                .map_err(package_error)?;
            source = Some(json!({
                "manifest_sha256":checked.manifest_sha256,"commit":checked.commit,
                "asset_bytes":bytes, "asset_sha256":digest,
                "publisher_digest":checked.publisher_digest, "execution":false,"recovery_verified":recovery
            }));
            commit = Some(checked.commit);
        }
        let mut inventories = Vec::new();
        for target in &directories {
            let (checked, dependencies) =
                inspect_portable_engine(&version, target, key, &mut reader).map_err(
                    |err| match err {
                        PortableInspectionError::Inventory(error) => inventory_error(error),
                        PortableInspectionError::Manifest(error) => manifest_error(error),
                        PortableInspectionError::Storage(error) => package_error(error),
                    },
                )?;
            if commit
                .as_ref()
                .is_some_and(|expected| expected != &checked.commit)
            {
                return Err(Fault::Damage);
            }
            let recovery = reader
                .recovery(&version, Some(target), &checked.files)
                .map_err(package_error)?;
            inventories.push(json!({
                "target":target, "manifest_sha256":checked.manifest_sha256,
                "static_dependencies":dependencies,
                "commit":checked.commit, "files":checked.files.len(),
                "publisher_digest":checked.publisher_digest, "execution":false,"recovery_verified":recovery
            }));
            commit = Some(checked.commit);
        }
        versions.push(json!({
            "version":version,"directories":directories,"source_present":source_present,
            "verified":false,"inventories":inventories,"source":source
        }));
    }
    reader.verify().map_err(evidence_error)?;
    Ok(
        json!({"engine_versions":versions,"checked_online":false,"metadata_only":false,"execution":false}),
    )
}
