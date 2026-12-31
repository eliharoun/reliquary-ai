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

// Compare only the signed target label with this CLI build. An emulated
// process need not share the hardware architecture. This checks neither
// OS versions nor CPU features, drivers, GPU availability or launch policy.
struct Platform<'a> {
    os: &'a str,
    arch: Option<&'static str>,
    engine: &'static str,
}

impl<'a> Platform<'a> {
    fn new(os: &'a str, arch: &str) -> Self {
        let arch = match (os, arch) {
            ("windows" | "linux" | "macos", "aarch64") => Some("arm64"),
            ("windows" | "linux" | "macos", "x86_64") => Some("x64"),
            _ => None,
        };
        Self {
            os,
            arch,
            engine: if arch.is_some() { "absent" } else { "unknown" },
        }
    }

    // Called only for authenticated members of the known target matrix.
    fn observe(&mut self, target: &str) -> (&'static str, bool) {
        let companion = target.ends_with("-cudart");
        let status = match (self.arch, target.split_once('-')) {
            (Some(_), Some((os, _))) if os != self.os => "different_os",
            (Some(arch), Some((_, rest))) => match rest.split_once('-') {
                Some((name, _)) if name == arch => {
                    if !companion {
                        self.engine = "same_platform";
                    }
                    "same_platform"
                }
                Some(_) => "different_arch",
                None => "unknown",
            },
            _ => "unknown",
        };
        (status, companion)
    }
}

/// Check all present sources and targets. Discard the entire result on
/// failure, including a change to an earlier package during a later read.
pub fn portable_verified_engines(path: &Path, key: &str) -> Result<Value> {
    let (reader, inventory) = inspect(path, key)?;
    reader.verify().map_err(evidence_error)?;
    Ok(inventory)
}

/// Read the signed runtime sets and estimate unconfirmed model headers.
/// Neither result grants launch permission or confirms model identity.
pub fn portable_open(path: &Path, key: &str) -> Result<Value> {
    let (reader, inventory) = inspect(path, key)?;
    let fit = super::fit::portable_fit_with(path, None, None, None, None, Some(&reader))?;
    let mut result = serde_json::to_value(fit).map_err(|_| Fault::Damage)?;
    let fields = result.as_object_mut().ok_or(Fault::Damage)?;
    fields.insert("runtime_inventory".into(), inventory);
    fields.insert("execution".into(), Value::Bool(false));
    Ok(result)
}

// The caller must recheck the held snapshot before returning any report.
fn inspect(path: &Path, key: &str) -> Result<(EngineSnapshot, Value)> {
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
        let mut platform = Platform::new(std::env::consts::OS, std::env::consts::ARCH);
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
            let minimum_os = checked.minimum_os.ok_or(Fault::Damage)?;
            let (platform_match, companion) = platform.observe(target);
            inventories.push(json!({
                "minimum_os":minimum_os, "platform_match":platform_match, "runtime_companion":companion,
                "target":target, "manifest_sha256":checked.manifest_sha256,
                "static_dependencies":dependencies,
                "commit":checked.commit, "files":checked.files.len(),
                "publisher_digest":checked.publisher_digest, "execution":false,"recovery_verified":recovery
            }));
            commit = Some(checked.commit);
        }
        versions.push(json!({
            "version":version,"directories":directories,"source_present":source_present,
            "platform_engine":platform.engine, "verified":false,"inventories":inventories,"source":source
        }));
    }
    Ok((
        reader,
        json!({"engine_versions":versions,"checked_online":false,"metadata_only":false,"execution":false}),
    ))
}

#[test]
fn portable_platform_compares_binary_only_and_excludes_companions() {
    let mut x64 = Platform::new("windows", "x86_64");
    assert_eq!(x64.observe("windows-x64-cudart"), ("same_platform", true));
    assert_eq!(x64.observe("windows-arm64-cpu"), ("different_arch", false));
    assert_eq!(x64.observe("linux-x64-cpu"), ("different_os", false));
    assert_eq!(x64.engine, "absent");
    assert_eq!(x64.observe("windows-x64-cuda"), ("same_platform", false));
    assert_eq!(x64.observe("macos-arm64-metal"), ("different_os", false));
    assert_eq!(x64.engine, "same_platform");

    let mut arm = Platform::new("windows", "aarch64");
    assert_eq!(arm.observe("windows-x64-cpu"), ("different_arch", false));
    assert_eq!(arm.engine, "absent");
    assert_eq!(
        arm.observe("windows-arm64-vulkan"),
        ("same_platform", false)
    );
    assert_eq!(arm.engine, "same_platform");

    for mut platform in [
        Platform::new("windows", "x86"),
        Platform::new("other", "x86_64"),
    ] {
        assert_eq!(platform.observe("windows-x64-cpu"), ("unknown", false));
        assert_eq!(platform.engine, "unknown");
    }
}
