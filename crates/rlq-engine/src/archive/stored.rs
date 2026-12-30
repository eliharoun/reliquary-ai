//! Verify the isolated payload tree on every request. No result is a
//! reusable launch token or evidence of which libraries the OS will load.
use super::*;
mod cache;
mod prepare;
pub use prepare::unsigned_inventory;
mod conversion;
pub use conversion::{ConversionEvidence, ConversionPlan, verify_conversion};
mod fetch;
pub use fetch::{FetchSet, FetchSnapshot};
mod code;
pub(crate) use code::{Asset, SelectedCode};
mod quantizer;
#[cfg(target_os = "macos")]
pub use quantizer::{
    QuantizedCandidate, QuantizerBinding, SizingEstimate, SizingPair, SizingParent,
};
pub(crate) mod selection;
pub use quantizer::{QuantizerPlan, QuantizerSession};
mod reviewer;
pub use reviewer::review_runtime_set;
mod set;
pub use selection::select;
mod source;
pub use set::{
    BundlePlan, PendingVersion, QuantizerInventory, StoredSelection, quantizer_inventory,
    review_installed,
};
mod stage;
pub use source::{SourceEvidence, SourcePlan, verify_source};
pub use stage::{StagePlan, Staged};
pub(crate) const ELF_SYSTEM: &[&str] = &[
    "libc.so.6",
    "libpthread.so.0",
    "libm.so.6",
    "libdl.so.2",
    "librt.so.1",
    "libgcc_s.so.1",
    "libstdc++.so.6",
];
mod imports;
mod macho;
pub use cache::CachePlan;
use rlq_vault::fsx::{Directory, Stamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    release: String,
    commit: String,
    target: String,
    minimum_os: String,
    asset: String,
    asset_bytes: u64,
    asset_sha256: String,
    publisher_sha256: Option<String>,
    files: Vec<File>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: String,
    role: Role,
    size: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Server,
    Cli,
    Quantizer,
    Library,
    Notice,
}
#[derive(Serialize)]
pub struct Evidence {
    target: String,
    minimum_os: String,
    commit: String,
    asset: String,
    asset_bytes: u64,
    asset_sha256: String,
    manifest_sha256: String,
    publisher_digest: bool,
    files: usize,
    bytes: u64,
    execution: bool,
    recovery_verified: bool,
    static_dependencies: DependencyStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    quantizer_sha256: Option<String>,
    #[serde(skip)]
    quantizer_startup_bytes: Option<u64>,
}
#[derive(Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum DependencyStatus {
    Matched,
    Unresolved,
    Unsupported,
}

#[derive(Debug)]
pub enum Failure {
    Space,
    Authentication,
    Payload,
}
impl From<rlq_vault::fsx::Failure> for Failure {
    fn from(error: rlq_vault::fsx::Failure) -> Self {
        if error.0 == std::io::ErrorKind::StorageFull {
            Self::Space
        } else {
            Self::Payload
        }
    }
}
use Failure::{Authentication, Payload};
type StageGuard<'a> = &'a dyn Fn() -> Result<(), rlq_vault::fsx::Failure>;

// Missing trust material at first inspection cannot authenticate an
// inventory. A later change to an observed file still invalidates the plan.
fn inventory_stamp(dir: &Directory, name: &str) -> Result<Stamp, Failure> {
    let file = dir.read(name).map_err(|error| match error.0 {
        std::io::ErrorKind::NotFound => Authentication,
        _ => Failure::from(error),
    })?;
    Ok(Stamp::read(&file)?)
}

fn bounded(d: &Directory, name: &str, max: u64) -> Result<Vec<u8>, Failure> {
    let file = d.read(name).map_err(|_| Authentication)?;
    let mut data = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut data)
        .map_err(|_| Authentication)?;
    if data.len() as u64 > max {
        return Err(Authentication);
    }
    Ok(data)
}
fn closure(d: &Directory, prefix: &str, inv: &Inventory, private: bool) -> Result<usize, Failure> {
    if private {
        d.require_local_write()?;
    }
    let mut count = 0;
    for (name, dir) in d.entries()? {
        let path = format!("{prefix}{name}");
        if dir {
            if inv.directories.get(&path.to_ascii_lowercase()) != Some(&path) {
                return Err(Payload);
            }
            count += closure(&d.child(&name)?, &format!("{path}/"), inv, private)?;
        } else if inv.files.contains_key(&path) {
            if private {
                d.require_private_data(&name)?;
            }
            count += 1;
        } else {
            return Err(Payload);
        }
    }
    d.verify()?;
    Ok(count)
}
impl Manifest {
    fn assets(&self) -> Result<rlq_vault::disk::assets::Assets, Failure> {
        Ok(rlq_vault::disk::assets::Assets::new(
            self.files
                .iter()
                .map(|f| (f.path.clone(), (f.size, f.sha256.clone())))
                .collect(),
        )?)
    }
    fn inventory(&self, version: &str, target: &str) -> Result<Inventory, Failure> {
        if self.version != 1
            || self.release != version
            || self.target != target
            || !crate::release::matches_asset(version, target, &self.asset)
            || !crate::release::hex(&self.commit, 40)
            || !crate::release::hex(&self.asset_sha256, 64)
            || self.asset_bytes == 0
            || self.asset_bytes > 8 << 30
            || self
                .publisher_sha256
                .as_ref()
                .is_some_and(|s| s != &self.asset_sha256)
            || self.minimum_os.len() > 32
            || self.minimum_os.split('.').count() > 4
            || !self
                .minimum_os
                .split('.')
                .all(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok())
            || self.files.is_empty()
            || self.files.len() > 4096
        {
            return Err(Payload);
        }
        let windows = target.starts_with("windows-");
        let server_name = if windows {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let cli_name = if windows {
            "llama-cli.exe"
        } else {
            "llama-cli"
        };
        let mut inv = Inventory::default();
        let companion = target.ends_with("-cudart");
        let mut runtime = false;
        let mut servers = 0;
        let mut notices = 0;
        let quantizer_name = if windows {
            "llama-quantize.exe"
        } else {
            "llama-quantize"
        };
        let mut quantizer = false;
        let mut cli = false;
        for item in &self.files {
            if item.size == 0 {
                return Err(Payload);
            }
            let leaf = item.path.rsplit('/').next().ok_or(Payload)?;
            let kind = match item.role {
                Role::Server if leaf == server_name => {
                    servers += 1;
                    Kind::Executable
                }
                Role::Cli if !cli && leaf == cli_name => {
                    cli = true;
                    Kind::Executable
                }
                Role::Quantizer if !quantizer && leaf == quantizer_name && !companion => {
                    quantizer = true;
                    Kind::Executable
                }
                Role::Library if library(leaf, target) => {
                    runtime |= if windows {
                        leaf.eq_ignore_ascii_case("cudart64_13.dll")
                    } else {
                        leaf == "libcudart.so.13" || leaf.starts_with("libcudart.so.13.")
                    };
                    Kind::File
                }
                Role::Notice
                    if ["LICENSE", "NOTICE", "COPYING", "LICENCE"]
                        .iter()
                        .any(|v| leaf.to_ascii_uppercase().starts_with(v))
                        && !library(leaf, target) =>
                {
                    notices += 1;
                    Kind::File
                }
                _ => return Err(Payload),
            };
            inv.add_signed_member(
                &item.path,
                kind,
                item.size,
                &item.sha256,
                matches!(item.role, Role::Quantizer),
            )
            .map_err(|_| Payload)?;
        }
        if notices == 0
            || if companion {
                servers != 0 || cli || !runtime
            } else {
                servers != 1
            }
        {
            return Err(Payload);
        }
        Ok(inv)
    }
}
fn library(name: &str, target: &str) -> bool {
    if target.starts_with("windows-") {
        return name.to_ascii_lowercase().ends_with(".dll");
    }
    if target.starts_with("macos-") {
        return name.ends_with(".dylib");
    }
    name.ends_with(".so")
        || name.rsplit_once(".so.").is_some_and(|(_, v)| {
            v.split('.')
                .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
}
/// Authenticate the original manifest even if the archive or payload is
/// missing. A separate host receipt is required before using either index.
pub struct RepairInventory {
    pub commit: String,
    pub manifest_sha256: String,
    pub assets: rlq_vault::disk::assets::Assets,
}
pub fn repair_inventory(
    root: &Directory,
    version: &str,
    target: &str,
    key: &str,
) -> Result<RepairInventory, Failure> {
    let is_source = target == "source";
    let (name, signature) = if is_source {
        ("source.json", "source.json.sig")
    } else {
        ("engine.json", "engine.json.sig")
    };
    let raw = bounded(root, name, 4 << 20)?;
    let sig = bounded(root, signature, 88)?;
    records::authenticate_runtime(key, &raw, &sig).map_err(|_| Authentication)?;
    root.require_private_data(name)?;
    root.require_private_data(signature)?;
    let (commit, assets) = if is_source {
        source::repair(&raw, version)?
    } else {
        for (entry, folder) in root.entries()? {
            if !matches!(
                (entry.as_str(), folder),
                ("payload" | "repair", true)
                    | ("engine.json" | "engine.json.sig" | "SHA256SUMS", false)
            ) {
                return Err(Payload);
            }
        }
        let m: Manifest = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
        m.inventory(version, target)?;
        let assets = m.assets()?;
        (m.commit, assets)
    };
    Ok(RepairInventory {
        commit,
        manifest_sha256: records::digest(&raw),
        assets,
    })
}
pub fn verified_manifest(
    root: &Directory,
    version: &str,
    target: &str,
    key: &str,
) -> Result<String, Failure> {
    let check = checked(root, version, target, key)?;
    if !check.evidence.recovery_verified
        || closure(&root.child("payload")?, "", &check.inv, true)? != check.inv.files.len()
    {
        return Err(Payload);
    }
    for name in ["engine.json", "engine.json.sig"] {
        root.require_private_data(name)?;
    }
    Ok(check.evidence.manifest_sha256)
}
pub fn verify(
    root: &Directory,
    version: &str,
    target: &str,
    key: &str,
) -> Result<Evidence, Failure> {
    Ok(checked(root, version, target, key)?.evidence)
}
// Follow only eager imports reachable from one executable. Other
// signed payloads are verified but cannot add requirements to this process.
fn startup_imports(
    executable: &str,
    edges: &BTreeMap<&str, BTreeSet<&str>>,
) -> Option<BTreeSet<String>> {
    let mut pending = BTreeSet::from([executable]);
    let mut seen = BTreeSet::new();
    while let Some(image) = pending.pop_first() {
        if seen.insert(image) {
            pending.extend(edges.get(image)?.iter().copied());
        }
    }
    seen.remove(executable);
    Some(seen.into_iter().map(str::to_owned).collect())
}
#[test]
fn startup_imports_are_transitive_and_cycle_safe() {
    let mut edges = BTreeMap::from([
        ("server", BTreeSet::from(["a", "b"])),
        ("a", BTreeSet::from(["b"])),
        ("b", BTreeSet::from(["a", "leaf"])),
        ("cli", BTreeSet::from(["tool"])),
        ("tool", BTreeSet::new()),
    ]);
    assert!(startup_imports("server", &edges).is_none());
    edges.insert("leaf", BTreeSet::new());
    assert_eq!(
        startup_imports("server", &edges),
        Some(BTreeSet::from(["a".into(), "b".into(), "leaf".into()]))
    );
}

struct Checked {
    quantizer_imports: Option<BTreeSet<String>>,
    required: BTreeSet<String>,
    roles: Vec<File>,
    proof: Option<rlq_vault::disk::assets::AssetProof>,
    stamps: BTreeMap<String, Stamp>,
    evidence: Evidence,
    raw: Vec<u8>,
    sig: Vec<u8>,
    inv: Inventory,
}
fn checked(root: &Directory, version: &str, target: &str, key: &str) -> Result<Checked, Failure> {
    let mut stamps = BTreeMap::new();
    for name in ["engine.json", "engine.json.sig"] {
        stamps.insert(name.to_owned(), inventory_stamp(root, name)?);
    }
    let raw = bounded(root, "engine.json", 4 << 20)?;
    let sig = bounded(root, "engine.json.sig", 88)?;
    records::authenticate_runtime(key, &raw, &sig).map_err(|_| Authentication)?;
    let m: Manifest =
        serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?).map_err(|_| Payload)?;
    let inv = m.inventory(version, target)?;
    let entries = root.entries()?;
    let recovery_verified = match entries.len() {
        3 => false,
        5 if entries.iter().any(|(name, dir)| name == "repair" && *dir)
            && entries
                .iter()
                .any(|(name, dir)| name == "SHA256SUMS" && !*dir) =>
        {
            true
        }
        _ => return Err(Payload),
    };
    let payload = root.child("payload")?;
    if closure(&payload, "", &inv, false)? != inv.files.len() {
        return Err(Payload);
    }
    let supported = target == "macos-arm64-metal"
        || target.starts_with("linux-")
        || target.starts_with("windows-");
    let mut review = imports::Review::new(&m);
    // Mach-O resolves @executable_path separately for each process.
    let quantizer = m.files.iter().find(|f| matches!(f.role, Role::Quantizer));
    let mut tool_review = match (&review, quantizer) {
        (Some(imports::Review::Apple(_)), Some(_)) => {
            Some(macho::Review::new(&m, Role::Quantizer).ok_or(Payload)?)
        }
        _ => None,
    };
    let mut tool_edges = BTreeMap::new();
    let mut tool_budget = 65536usize;
    let mut edges = BTreeMap::new();
    let mut remaining_edges = 65536usize;

    for (path, size) in &inv.files {
        let file = payload.read_path(path)?;
        let stamp = Stamp::read(&file)?;
        if stamp.len != *size {
            return Err(Payload);
        }
        inv.verify(path, &file, Some(inv.hashes.get(path).ok_or(Payload)?))
            .map_err(|_| Payload)?;
        if let Some(parser) = tool_review.as_mut() {
            match parser.inspect(path, &file) {
                Some(required) if required.len() <= tool_budget => {
                    tool_budget -= required.len();
                    tool_edges.insert(path.as_str(), required);
                }
                _ => review = None,
            }
        }
        if let Some(parser) = review.as_mut() {
            match parser.inspect(path, &file) {
                Some(required) if required.len() <= remaining_edges => {
                    remaining_edges -= required.len();
                    edges.insert(path.as_str(), required);
                }
                _ => review = None,
            }
        }
        if Stamp::read(&file)? != stamp {
            return Err(Payload);
        }
        stamps.insert(format!("payload/{path}"), stamp);
    }
    let proof = if recovery_verified {
        let artifacts = [
            "SHA256SUMS",
            "repair/index.bin",
            "repair/index.copy.bin",
            "repair/recovery.bin",
        ];
        let before = artifacts.map(|path| root.read_path(path).and_then(|file| Stamp::read(&file)));
        let proof = m.assets()?.recheck(root)?;
        for (path, stamp) in artifacts.into_iter().zip(before) {
            if stamp? != Stamp::read(&root.read_path(path)?)? {
                return Err(Payload);
            }
        }
        Some(proof)
    } else {
        None
    };
    if root.entries()? != entries {
        return Err(Payload);
    }
    for (path, stamp) in &stamps {
        if Stamp::read(&root.read_path(path)?)? != *stamp {
            return Err(Payload);
        }
    }
    if closure(&payload, "", &inv, false)? != inv.files.len()
        || root.child("payload")?.identity() != payload.identity()
    {
        return Err(Payload);
    }
    if bounded(root, "engine.json", 4 << 20)? != raw || bounded(root, "engine.json.sig", 88)? != sig
    {
        return Err(Authentication);
    }
    root.verify()?;
    let static_dependencies = if review.is_some() {
        DependencyStatus::Matched
    } else if supported {
        DependencyStatus::Unresolved
    } else {
        DependencyStatus::Unsupported
    };
    let required = match m.files.iter().find(|f| matches!(f.role, Role::Server)) {
        Some(server) if review.is_some() => startup_imports(&server.path, &edges).ok_or(Payload)?,
        _ => BTreeSet::new(),
    };
    let quantizer_sha256 = quantizer.map(|f| f.sha256.clone());
    // Separate executables in one signed archive have different import graphs.
    // A companion archive needs cross-archive resolution before we can count it.
    let (quantizer_imports, quantizer_startup_bytes) = match quantizer {
        Some(tool) if review.is_some() && !target.ends_with("-cuda") => {
            let graph = if tool_review.is_some() {
                &tool_edges
            } else {
                &edges
            };
            let imports = startup_imports(&tool.path, graph).ok_or(Payload)?;
            let size = imports
                .iter()
                .try_fold(tool.size, |total, path| {
                    total.checked_add(*inv.files.get(path)?)
                })
                .ok_or(Payload)?;
            (Some(imports), Some(size))
        }
        _ => (None, None),
    };
    Ok(Checked {
        quantizer_imports,
        required,
        roles: m.files,
        proof,
        stamps,
        evidence: Evidence {
            target: m.target,
            minimum_os: m.minimum_os,
            commit: m.commit,
            asset: m.asset,
            asset_bytes: m.asset_bytes,
            asset_sha256: m.asset_sha256,
            manifest_sha256: records::digest(&raw),
            publisher_digest: m.publisher_sha256.is_some(),
            files: inv.files.len(),
            bytes: inv.total,
            execution: false,
            recovery_verified,
            static_dependencies,
            quantizer_sha256,
            quantizer_startup_bytes,
        },
        inv,
        raw,
        sig,
    })
}

#[test]
fn signed_metadata_does_not_override_role_or_target_policy() {
    let target = "linux-x64-cpu";
    let version = "v1.2.3";
    let item = |path: &str, role| File {
        path: path.into(),
        role,
        size: 1,
        sha256: "e".repeat(64),
    };
    let mut m = Manifest {
        version: 1,
        release: version.into(),
        commit: "a".repeat(40),
        target: target.into(),
        minimum_os: "22.+04".into(),
        asset: "llama-v1.2.3-bin-ubuntu-x64.tar.gz".into(),
        asset_bytes: 5,
        asset_sha256: "d".repeat(64),
        publisher_sha256: None,
        files: vec![
            item("llama-server", Role::Server),
            item("LICENSE", Role::Notice),
        ],
    };
    assert!(m.inventory(version, target).is_err());
    m.minimum_os = "22.04".into();
    assert!(m.inventory(version, target).is_ok());
    assert!(
        Inventory::default()
            .add("llama-quantize", Kind::Executable, 1)
            .is_err()
    );
    m.files.push(item("llama-quantize", Role::Quantizer));
    assert!(m.inventory(version, target).is_ok());
    for extra in [
        item("bin/llama-quantize", Role::Quantizer),
        item("bin/llama-server", Role::Server),
        item("readme", Role::Library),
        item("../escape.so", Role::Library),
        item("LICENSE.so", Role::Notice),
        item("license", Role::Notice),
        item("bad.dll", Role::Library),
    ] {
        m.files.push(extra);
        assert!(m.inventory(version, target).is_err());
        m.files.pop();
    }
    m.files.pop();
    for wrong in [
        item("other", Role::Quantizer),
        item("llama-quantize.exe", Role::Quantizer),
        item("llama-quantize", Role::Cli),
    ] {
        m.files.push(wrong);
        assert!(m.inventory(version, target).is_err());
        m.files.pop();
    }
    m.files.push(item("lib/libggml.so.1.2", Role::Library));
    m.publisher_sha256 = Some(m.asset_sha256.clone());
    assert!(m.inventory(version, target).is_ok());
    m.publisher_sha256 = Some("a".repeat(64));
    assert!(m.inventory(version, target).is_err());

    m.publisher_sha256 = None;
    for (id, asset, lib) in [
        (
            "linux-x64-cudart",
            "cudart-llama-v1.2.3-bin-ubuntu-cuda-13.5-x64.tar.gz",
            "libcudart.so.13.5",
        ),
        (
            "windows-x64-cudart",
            "cudart-llama-bin-win-cuda-13.5-x64.zip",
            "cudart64_13.dll",
        ),
    ] {
        m.target = id.into();
        m.asset = asset.into();
        m.files = vec![item("LICENSE", Role::Notice)];
        assert!(m.inventory(version, id).is_err());
        m.files.push(item(lib, Role::Library));
        assert!(m.inventory(version, id).is_ok());
        let windows = id.starts_with("windows-");
        m.files.push(item(
            if windows {
                "llama-quantize.exe"
            } else {
                "llama-quantize"
            },
            Role::Quantizer,
        ));
        assert!(m.inventory(version, id).is_err());
        m.files.pop();
        m.files.push(item(
            if windows {
                "llama-server.exe"
            } else {
                "llama-server"
            },
            Role::Server,
        ));
        assert!(m.inventory(version, id).is_err());
    }
}
