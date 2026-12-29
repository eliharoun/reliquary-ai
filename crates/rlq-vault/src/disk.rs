//! Native disk operations for exclusively controlled local directories.
use crate::{
    fsx::{Directory, Failure, Phase, Stamp},
    inspect::{self as scan, Assessment, Reference, Replica, Snapshot},
    layout::Vault,
    records::{self, Pin, hex_digest},
};
use serde_json::json;
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::os::unix::fs::FileExt;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
use uuid::Uuid;
pub mod assets;
mod chat;
pub use chat::ChatInputs;
#[cfg(target_os = "macos")]
mod derived;
mod sizing;
#[cfg(target_os = "macos")]
pub use derived::{DerivedSeal, archive_derived};
#[cfg(target_os = "macos")]
pub use sizing::CalibratedOutput;
pub use sizing::{SizingInput, SizingMatrix};
mod generation_copy;
pub use generation_copy::{
    GenerationBinding, GenerationCopy, GenerationEvidence, MeasuredRun, ModelTrust, generations,
};
mod rate;
mod repair_streams;
use repair_streams::write_repair;
mod replica_space;
pub use replica_space::replica_budget;
mod archive_space;
pub use archive_space::{ArchiveBudget, archive_budget};
mod restore_space;
pub use restore_space::RestoreSpace;
mod tails;
pub use rate::{RunReads, SAMPLE_BYTES, inspect_run};
pub use tails::Tails;
mod runtime_removal;
pub use runtime_removal::{
    KitRemoval, ModelCleanup, RetainedRepair, RuntimeCleanup, RuntimeRemoval,
};
mod publish;
#[cfg(test)]
pub(crate) fn crash_reader(action: &str, phase: &str) {
    publish::crash(action, phase)
}
pub use publish::{DownloadHint, unfinished};
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(BAD) }
}
pub use crate::proof::Proof;
use crate::proof::{EvidenceFiles, check_acceptance, limited, maybe};
pub use crate::reader::Check;
use crate::reader::{COPY, INDEX, Pages, Tree, observations, page, standalone_observation, walk};
/// Digest exactly the observed bytes through the handle used for parsing.
pub fn checked_digest(file: File, stamp: Stamp) -> Result<String> {
    Ok(hex_digest(digest_prefix(file, stamp, stamp.len)?))
}

fn digest_prefix(file: File, stamp: Stamp, remaining: u64) -> Result<[u8; 32]> {
    digest_prefix_guarded(file, stamp, remaining, || Ok(()))
}

pub(crate) fn digest_prefix_guarded(
    mut file: File,
    stamp: Stamp,
    mut remaining: u64,
    mut check: impl FnMut() -> io::Result<()>,
) -> Result<[u8; 32]> {
    ensure(remaining <= stamp.len)?;
    ensure(Stamp::read(&file)? == stamp)?;
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut until_check = 0;
    while remaining > 0 {
        if until_check == 0 {
            check()?;
            until_check = 128; // 128 full 64 KiB reads per 8 MiB.
        }
        until_check -= 1;
        let n = remaining.min(buf.len() as u64) as usize;
        let part = buf.get_mut(..n).ok_or(BAD)?;
        file.read_exact(part)?;
        hash.update(&*part);
        remaining -= n as u64;
    }
    ensure(Stamp::read(&file)? == stamp)?;
    Ok(hash.finalize().into())
}
pub(crate) fn sha(mut file: File) -> Result<[u8; 32]> {
    let stamp = Stamp::read(&file)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(buf.get(..n).ok_or(BAD)?);
    }
    ensure(stamp == Stamp::read(&file)?)?;
    Ok(hash.finalize().into())
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OriginInfo {
    pub variant: String,
    pub missing: Vec<String>,
    pub repo: String,
    pub revision: String,
    pub requested: String,
    pub licence: Option<String>,
    pub evidence: BTreeMap<String, (String, String)>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Inventory {
    // Preserve the exact approval and resume identity of ordinary archives.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    folder_chat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache: Option<(String, u64, u64)>,
    // Logical lengths live in files. Retain the full source stamp for every
    // staged file whose uncommitted suffix is excluded from the archive.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    oversized: BTreeMap<String, Stamp>,
    origin: Option<OriginInfo>,
    kind: String,
    mapping: BTreeMap<String, String>,
    pub files: BTreeMap<String, (Stamp, [u8; 32])>,
}
type GitBlob = fn(&mut dyn Read, u64, &str) -> Result<[u8; 32]>;
impl Inventory {
    pub fn scan(source: &Directory) -> Result<Self> {
        let mut entries = BTreeMap::new();
        walk(source, "", &mut entries, crate::paths::PAYLOAD_DEPTH)?;
        ensure(crate::paths::payload_set(
            entries.keys().map(String::as_str),
        ))?;
        let mut files = BTreeMap::new();
        for (path, stamp) in entries {
            let f = source.read_path(&path)?;
            ensure(Stamp::read(&f)? == stamp)?;
            files.insert(path, (stamp, sha(f)?));
        }
        ensure(!files.is_empty())?;
        Ok(Self {
            folder_chat: false,
            files,
            oversized: BTreeMap::new(),
            cache: None,
            kind: "folder".into(),
            mapping: BTreeMap::new(),
            origin: None,
        })
    }
    /// An explicit local choice only. Preserve the entire folder, while
    /// selecting exactly one structurally complete embedded chat input.
    pub fn scan_chat(source: &Directory) -> Result<Self> {
        let mut plan = Self::scan(source)?;
        plan.folder_chat = true;
        plan.chat_selection(source).map_err(|err| {
            if err == BAD {
                Failure::io(io::ErrorKind::InvalidInput)
            } else {
                err
            }
        })?;
        plan.verify_source(source)?;
        Ok(plan)
    }

    fn chat_selection(&self, payload: &Directory) -> Result<Selected> {
        ensure(self.kind == "folder" && self.origin.is_none() && self.mapping.is_empty())?;
        let selected = select_gguf(payload, self.files.keys().map(String::as_str))?;
        ensure(selected.tokenizer && selected.template && selected.template_sha256.is_some())?;
        Ok(selected)
    }

    pub fn selected(
        source: &Directory,
        kind: &str,
        mapping: BTreeMap<String, String>,
    ) -> Result<Self> {
        ensure(matches!(
            kind,
            "ollama" | "lmstudio" | "huggingface" | "web"
        ))?;
        Self::mapped(source, kind, mapping, None, &BTreeMap::new())
    }
    /// Only for completed pinned downloads. The caller must compare every
    /// digest with the transfer result before handing this inventory to archive.
    pub fn downloaded(
        source: &Directory,
        kind: &str,
        mapping: BTreeMap<String, String>,
        lengths: &BTreeMap<String, u64>,
    ) -> Result<Self> {
        ensure(
            matches!(kind, "web" | "huggingface")
                && mapping.keys().eq(lengths.keys())
                && mapping
                    .values()
                    .all(|path| path.rsplit('/').next() == Some("data.part")),
        )?;
        Self::mapped(source, kind, mapping, None, lengths)
    }

    fn source_stamp(&self, name: &str, stamp: Stamp) -> Stamp {
        self.oversized.get(name).copied().unwrap_or(stamp)
    }

    /// Hash a provider selection without following links. The source adapter
    /// checks Git object IDs during the initial SHA-256 pass. All later reads
    /// must match those exact bytes and the original snapshot selection.
    pub fn cached_snapshot(source: &Directory, commit: &str, git: GitBlob) -> Result<Self> {
        ensure(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let snapshot = source.child("snapshots")?.child(commit)?;
        let id = snapshot.identity();
        let mapping = source.snapshot_objects(commit)?;
        let mut inv = Self::mapped(source, "hf_cache", mapping, Some(git), &BTreeMap::new())?;
        inv.cache = Some((commit.into(), id.device, id.inode));
        inv.verify_source(source)?;
        snapshot.verify()?;
        Ok(inv)
    }
    /// Recheck the source file identities and stamps after a read-only review.
    /// This does not replace byte verification or establish publisher trust.
    pub fn verify_source(&self, source: &Directory) -> Result<()> {
        if matches!(self.kind.as_str(), "folder" | "lmstudio") {
            let mut entries = BTreeMap::new();
            walk(source, "", &mut entries, crate::paths::PAYLOAD_DEPTH)?;
            ensure(
                entries.len() == self.files.len()
                    && entries.iter().all(|(name, stamp)| {
                        self.files.get(name).is_some_and(|(old, _)| old == stamp)
                    }),
            )?;
        } else {
            for (name, path) in &self.mapping {
                ensure(
                    Stamp::read(&source.read_path(path)?)?
                        == self.source_stamp(name, self.files.get(name).ok_or(BAD)?.0),
                )?;
            }
        }
        if let Some((commit, device, inode)) = &self.cache {
            let dir = source.child("snapshots")?.child(commit)?;
            let id = dir.identity();
            ensure(
                (id.device, id.inode) == (*device, *inode)
                    && source.snapshot_objects(commit)? == self.mapping,
            )?;
            dir.verify()?;
        }
        Ok(())
    }
    fn mapped(
        source: &Directory,
        kind: &str,
        mapping: BTreeMap<String, String>,
        git: Option<GitBlob>,
        lengths: &BTreeMap<String, u64>,
    ) -> Result<Self> {
        ensure(crate::paths::payload_set(
            mapping.keys().map(String::as_str),
        ))?;
        let mut files = BTreeMap::new();
        let mut oversized = BTreeMap::new();
        for (name, origin) in &mapping {
            let mut file = source.read_path(origin)?;
            let stamp = Stamp::read(&file)?;
            let len = lengths.get(name).copied().unwrap_or(stamp.len);
            ensure(len <= stamp.len)?;
            let digest = match (git, origin.strip_prefix("blobs/")) {
                (None, _) if len < stamp.len => {
                    oversized.insert(name.clone(), stamp);
                    digest_prefix(file, stamp, len)?
                }
                (Some(check), Some(id)) if id.len() == 40 => check(&mut file, stamp.len, id)?,
                (Some(_), Some(id)) => {
                    let hash = sha(file)?;
                    ensure(hex_digest(hash) == id)?;
                    hash
                }
                _ => sha(file)?,
            };
            ensure(Stamp::read(&source.read_path(origin)?)? == stamp)?;
            files.insert(name.clone(), (Stamp { len, ..stamp }, digest));
        }
        Ok(Self {
            folder_chat: false,
            files,
            oversized,
            kind: kind.into(),
            cache: None,
            origin: None,
            mapping,
        })
    }
    pub fn with_origin(mut self, origin: OriginInfo) -> Result<Self> {
        ensure(self.kind == "huggingface" && self.files.keys().eq(origin.evidence.keys()))?;
        self.origin = Some(origin);
        Ok(self)
    }
    fn refresh(&self, source: &Directory) -> Result<Self> {
        if self.folder_chat {
            Self::scan_chat(source)
        } else if self.mapping.is_empty() {
            Self::scan(source)
        } else {
            self.verify_source(source)?;
            let lengths = self
                .oversized
                .keys()
                .map(|name| Ok((name.clone(), self.files.get(name).ok_or(BAD)?.0.len)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            let mut updated =
                Self::mapped(source, &self.kind, self.mapping.clone(), None, &lengths)?;
            self.verify_source(source)?;
            updated.cache = self.cache.clone();
            updated.origin = self.origin.clone();
            Ok(updated)
        }
    }
    pub fn validate_provider(&self, root: &Directory) -> Result<()> {
        use rlq_model::{Candidate, Role, role};
        let mut ggufs = vec![];
        let mut shards = rlq_model::ShardNames::default();
        let mut safe = false;
        for path in self.files.keys() {
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".gguf") {
                let (facts, names) =
                    rlq_model::gguf_named(root.read_path(path)?).map_err(|_| BAD)?;
                if role(path, None) == Role::Weights {
                    ensure(role(path, Some(&facts)) == Role::Weights && facts.tensors > 0)?;
                    shards.observe(path, names).map_err(|_| BAD)?;
                    ggufs.push(Candidate { path, facts });
                }
            } else if lower.ends_with(".safetensors") {
                if role(path, None) == Role::Weights {
                    safe = true;
                } else {
                    rlq_model::safetensors(root.read_path(path)?).map_err(|_| BAD)?;
                }
            }
        }
        if safe {
            verify_selection(root, self, "original")?;
        }
        ensure(safe || !ggufs.is_empty())?;
        if !ggufs.is_empty() {
            ensure(!rlq_model::variants(&ggufs).map_err(|_| BAD)?.is_empty())?;
        }
        Ok(())
    }
    pub fn sizes(&self) -> Vec<u64> {
        self.files.values().map(|(stamp, _)| stamp.len).collect()
    }
    pub fn total(&self) -> Result<u64> {
        self.sizes()
            .into_iter()
            .try_fold(0u64, |a, b| a.checked_add(b).ok_or(BAD))
    }
}

/// Temporary file identities for a read-only inspection, including missing,
/// damaged and unconfirmed members. This is not proof of integrity or trust.
#[derive(PartialEq, Eq)]
pub struct InspectionSnapshot(String);

pub fn inspection_snapshot(dir: &Directory) -> Result<InspectionSnapshot> {
    let meta = observations(dir)?;
    let tree = Tree::open(dir)?;
    let snapshot = stamp_digest(dir, &meta, &tree)?;
    tree.stable()?;
    ensure(meta == observations(dir)?)?;
    dir.verify()?;
    Ok(InspectionSnapshot(snapshot))
}

impl Check {
    /// Compare the files observed by the full scan without granting reuse.
    pub fn matches_snapshot(&self, expected: &InspectionSnapshot) -> bool {
        self.snapshot == expected.0
    }

    /// Reconcile a completed scan after reading input headers.
    pub fn verify_snapshot(&self, vault: &Vault, local: &Directory, dir: &Directory) -> Result<()> {
        ensure(self.intact())?;
        self.verify_observation(vault, local, dir)
    }
    fn verify_observation(&self, vault: &Vault, local: &Directory, dir: &Directory) -> Result<()> {
        ensure(self.report.identity_confirmed && self.pin.vault == vault.id)?;
        vault.unchanged()?;
        let tree = Tree::open(dir)?;
        let meta = observations(dir)?;
        ensure(stamp_digest(dir, &meta, &tree)? == self.snapshot)?;
        ensure(local.pin(vault.id, self.pin.model)?.as_ref() == Some(&self.pin))?;
        tree.stable()?;
        ensure(meta == observations(dir)?)?;
        dir.verify()?;
        vault.unchanged()
    }
}
fn auth(vault: &Vault, dir: &Directory, known: Option<&Pin>) -> Result<(Reference, [Replica; 4])> {
    crate::reader::read_reference(dir, vault.id, &vault.public_key, known)
}
// Select each exact component from a previously diagnosed replica. Never
// fall back on an access failure or on a readable but conflicting member.
struct SealBytes {
    record: Vec<u8>,
    signature: Vec<u8>,
}

fn seal_bytes(dir: &Directory, key: &str, pin: &Pin, replicas: [Replica; 4]) -> Result<SealBytes> {
    ensure(!replicas.contains(&Replica::Altered))?;
    let [primary, sig, copy, sig_copy] = replicas;
    let choose = |a, b, name, backup, max| {
        let path = match (a, b) {
            (Replica::Valid, _) => name,
            (Replica::Absent, Replica::Valid) => backup,
            _ => return Err(BAD),
        };
        limited(dir, path, max)?.ok_or(BAD)
    };
    let record = choose(
        primary,
        copy,
        "model.json",
        "repair/model.json.copy",
        16 << 20,
    )?;
    let signature = choose(
        sig,
        sig_copy,
        "model.json.sig",
        "repair/model.json.sig.copy",
        1024,
    )?;
    Reference::new(
        pin.vault,
        key,
        &record,
        std::str::from_utf8(&signature).map_err(|_| BAD)?,
        Some(pin),
    )?;
    Ok(SealBytes { record, signature })
}

pub fn metadata(vault: &Vault, dir: &Directory) -> Result<(Reference, [Replica; 4])> {
    auth(vault, dir, None)
}
fn examine(vault: &Vault, dir: &Directory, known: Option<&Pin>) -> Result<Check> {
    examine_progress(vault, dir, known, None, None, |_, _, _| Ok(()))
}

fn examine_progress(
    vault: &Vault,
    dir: &Directory,
    known: Option<&Pin>,
    meter: Option<&std::cell::Cell<rate::Meter>>,
    cancelled: Option<&dyn Fn() -> bool>,
    mut note: impl FnMut(&scan::Damage, &Reference, &str) -> Result<()>,
) -> Result<Check> {
    vault.unchanged()?;
    let start = observations(dir)?;
    let (reference, replicas) = auth(vault, dir, known)?;
    let sums = limited(dir, "SHA256SUMS", 16 << 20)?;
    let tree = Tree::open(dir)?;
    let snapshot = stamp_digest(dir, &start, &tree)?;
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&start).map_err(|_| BAD)?);
    hash.update(serde_json::to_vec(&tree.files).map_err(|_| BAD)?);
    hash.update(dir.identity().inode.to_le_bytes());
    let mut report = reference.check(
        &rate::Observed {
            source: &tree,
            meter,
            cancelled,
        },
        sums.as_deref(),
        [page(dir, INDEX)?, page(dir, COPY)?],
        |damage| {
            note(&damage, &reference, &snapshot)?;
            hash.update(damage.window.to_le_bytes());
            for positions in [damage.missing, damage.recovery] {
                hash.update(positions.len().to_le_bytes());
                for i in positions {
                    hash.update(i.to_le_bytes());
                }
            }
            Ok(())
        },
    )?;
    report.long_files += tails::count_auxiliary(dir, &reference)?;
    tree.stable()?;
    ensure(start == observations(dir)?)?;
    let (again, status) = auth(vault, dir, known)?;
    ensure(
        again.pin() == reference.pin()
            && status == replicas
            && sums == limited(dir, "SHA256SUMS", 16 << 20)?,
    )?;
    vault.unchanged()?;
    Ok(Check {
        sums_absent: sums.is_none(),
        report,
        replicas,
        pin: reference.pin().clone(),
        snapshot,
        observation: hex_digest(hash.finalize().into()),
    })
}
/// An unregistered viewer can check bytes, but never establish trust by reading a seal.
pub fn inspect_unconfirmed(vault: &Vault, dir: &Directory) -> Result<Check> {
    let check = examine(vault, dir, None)?;
    ensure(!check.report.identity_confirmed)?;
    Ok(check)
}
pub fn inspect(vault: &Vault, local: &Directory, dir: &Directory) -> Result<Check> {
    let (r, _) = auth(vault, dir, None)?;
    let pin = local.pin(vault.id, r.pin().model)?;
    examine(vault, dir, pin.as_ref())
}

/// Reusing a completed download requires an independent local pin and
/// a complete, unchanged publication, including its recovery files.
pub fn inspect_reuse(
    v: &Vault,
    local: &Directory,
    dir: &Directory,
    pin: &Pin,
    cancelled: &dyn Fn() -> bool,
) -> Result<Check> {
    ensure(local.pin(v.id, pin.model)?.as_ref() == Some(pin))?;
    publish::shape(dir)?;
    let result = examine_progress(v, dir, Some(pin), None, Some(cancelled), |_, _, _| Ok(()))?;
    publish::shape(dir)?;
    ensure(
        result.intact() && result.pin == *pin && local.pin(v.id, pin.model)?.as_ref() == Some(pin),
    )?;
    dir.verify()?;
    Ok(result)
}

pub struct Sealed {
    pub created: bool,
    pub leaf: String,
    pub pin: Pin,
}
impl Sealed {
    /// Best-effort retirement of only the exact scratch files that produced this seal.
    /// Leave failed retries, unexpected members and uncommitted suffixes alone.
    pub fn finish_transfer(
        &self,
        tx: &crate::layout::Transaction<'_>,
        source: &Directory,
        plan: &Inventory,
        name: &str,
        checkpoints: &BTreeMap<String, Stamp>,
    ) -> Result<()> {
        tx.verify()?;
        let hub = plan.kind == "huggingface";
        ensure((hub && plan.origin.is_some() || plan.kind == "web") && plan.oversized.is_empty())?;
        source.completed_transfer_root(tx.staging_identity(), hub)?;
        let published = tx.vault().models.child(name)?.child(&self.leaf)?;
        let (reference, _) = metadata(tx.vault(), &published)?;
        ensure(
            reference.pin() == &self.pin && archive_locations(plan, name)?.1 == self.pin.content,
        )?;
        let mut exact = BTreeMap::new();
        for (file, (stamp, _)) in &plan.files {
            let path = plan.mapping.get(file).ok_or(BAD)?;
            ensure(if hub {
                path.strip_suffix("/data.part")
                    .is_some_and(|s| records::hex(s, 64))
            } else {
                path == "data.part"
            })?;
            ensure(exact.insert(path.clone(), *stamp).is_none())?;
            if let Some(sidecar) = checkpoints.get(file) {
                exact.insert(format!("{path}.json"), *sidecar);
            }
        }
        source.checked_data_tree(&exact)?;
        source.unlink_checked(&exact, || {
            tx.verify()?;
            published.verify()
        })
    }
}
fn archive_text() -> Result<String> {
    use fluent::{FluentBundle, FluentResource};
    let mut bundle = FluentBundle::new(vec!["en".parse().map_err(|_| BAD)?]);
    bundle
        .add_resource(
            FluentResource::try_new(include_str!("../../../locales/en/archive.ftl").to_owned())
                .map_err(|_| BAD)?,
        )
        .map_err(|_| BAD)?;
    let mut errors = vec![];
    let text = bundle.format_pattern(
        bundle
            .get_message("archive")
            .and_then(|m| m.value())
            .ok_or(BAD)?,
        None,
        &mut errors,
    );
    ensure(errors.is_empty())?;
    Ok(text.into_owned())
}

/// Validate inert payloads after copying and before signing. A generic
/// archive makes no structural claims and can preserve unknown formats.
struct Selected {
    context_limit: Option<u64>,
    weights: Vec<String>,
    tokenizer: bool,
    template: bool,
    template_sha256: Option<String>,
}
/// Validate the complete inert weight set supplied by an authenticated
/// inventory. This is structural evidence only, never execution approval.
pub fn safetensor_set(payload: &Directory, paths: &[&str]) -> Result<usize> {
    let mut shards = BTreeMap::new();
    let mut budget = 100usize << 20;
    let mut count = 1_000_000usize;
    for path in paths.iter().copied().filter(|p| {
        p.ends_with(".safetensors") && rlq_model::role(p, None) == rlq_model::Role::Weights
    }) {
        let names = rlq_model::safetensors(payload.read_path(path)?).map_err(|_| BAD)?;
        ensure(!names.is_empty())?;
        count = count.checked_sub(names.len()).ok_or(BAD)?;
        for name in &names {
            budget = budget.checked_sub(name.len()).ok_or(BAD)?;
        }
        ensure(shards.insert(path, names).is_none())?;
    }
    ensure(!shards.is_empty())?;
    let mut indices = paths
        .iter()
        .copied()
        .filter(|p| p.ends_with(".safetensors.index.json"));
    if let Some(index) = indices.next() {
        ensure(indices.next().is_none())?;
        let parent = index
            .rsplit_once('/')
            .map_or("", |(p, _)| index.get(..=p.len()).unwrap_or_default());
        let relative = shards
            .into_iter()
            .map(|(p, names)| Ok((p.strip_prefix(parent).ok_or(BAD)?, names)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let bytes = limited(payload, index, 100 << 20)?.ok_or(BAD)?;
        rlq_model::validate_index(&bytes, &relative).map_err(|_| BAD)?;
    } else {
        let name = shards.keys().next().ok_or(BAD)?;
        ensure(shards.len() == 1 && !name.rsplit('/').next().ok_or(BAD)?.contains("-of-"))?;
    }

    Ok(1_000_000 - count)
}
// Presence is evidence only. Never interpret template source or enable execution.
fn has_chat_template(bytes: &[u8]) -> bool {
    let Ok(config) = records::parse(bytes) else {
        return false;
    };
    let text = |value: &serde_json::Value| value.as_str().is_some_and(|s| !s.trim().is_empty());
    match config.get("chat_template") {
        Some(serde_json::Value::Array(items)) => {
            !items.is_empty()
                && items.iter().all(|item| {
                    item.get("name").is_some_and(text) && item.get("template").is_some_and(text)
                })
        }
        Some(value) => text(value),
        None => false,
    }
}
#[test]
fn tokenizer_templates_are_data_only() {
    assert!(has_chat_template(br#"{"chat_template":"{{ messages }}"}"#));
    assert!(has_chat_template(
        br#"{"chat_template":[{"name":"default","template":"a"}]}"#
    ));
    for bad in [
        r#"{"chat_template":"  "}"#,
        r#"{"chat_template":"a","chat_template":"b"}"#,
        r#"{"chat_template":[]}"#,
        r#"{"chat_template":true}"#,
        r#"{"chat_template":[{"name":"a"}]}"#,
        "{",
    ] {
        assert!(!has_chat_template(bad.as_bytes()));
    }
}
fn verify_selection(
    payload: &Directory,
    plan: &Inventory,
    variant: &str,
) -> Result<Option<Selected>> {
    if variant == "archive" {
        return Ok(None);
    }
    if variant == "original" {
        safetensor_set(
            payload,
            &plan.files.keys().map(String::as_str).collect::<Vec<_>>(),
        )?;
        return Ok(None);
    }
    select_gguf(payload, plan.files.keys().map(String::as_str)).map(Some)
}

fn select_gguf<'a>(payload: &Directory, files: impl Iterator<Item = &'a str>) -> Result<Selected> {
    use rlq_model::{Candidate, Role, role};
    let weights = files.filter(|path| role(path, None) == Role::Weights);
    let mut candidates = Vec::new();
    let mut templates = BTreeMap::new();
    let mut shards = rlq_model::ShardNames::default();
    for path in weights {
        let (facts, names) = rlq_model::gguf_observe_template(payload.read_path(path)?, |bytes| {
            templates.insert(path, records::digest(bytes));
        })
        .map_err(|err| match err {
            rlq_model::Error::Io(kind) => Failure::io(kind),
            _ => BAD,
        })?;
        ensure(role(path, Some(&facts)) == Role::Weights && facts.tensors > 0)?;
        shards.observe(path, names).map_err(|_| BAD)?;
        candidates.push(Candidate { path, facts });
    }
    let variants = rlq_model::variants(&candidates).map_err(|_| BAD)?;
    ensure(
        variants.len() == 1
            && variants
                .first()
                .is_some_and(|v| v.paths.len() == candidates.len()),
    )?;
    let path = variants.first().and_then(|v| v.paths.first()).ok_or(BAD)?;
    let primary = candidates.iter().find(|c| c.path == *path).ok_or(BAD)?;
    Ok(Selected {
        context_limit: primary.facts.context,
        weights: variants
            .first()
            .ok_or(BAD)?
            .paths
            .iter()
            .map(|p| format!("files/{p}"))
            .collect(),
        tokenizer: primary.facts.tokenizer,
        template: primary.facts.template,
        template_sha256: templates.remove(primary.path),
    })
}

pub use crate::protection;
#[test]
fn archive_counts_shared_directories_and_separate_metadata() -> Result<()> {
    let unit = 1 << 20;
    let cost = |free| {
        archive_cost(
            &[1, 2, 3],
            ["a/b/x", "z/y", "a/b/w"].into_iter(),
            unit,
            free,
        )
    };
    // Three payloads, three fixed and three nested directories, four
    // protection streams including scratch, six individual metadata files.
    let exact = (2 << 30) + 19 * unit;
    assert_eq!(cost(exact)?, exact);
    assert!(cost(exact - 1).is_err());
    assert!(archive_cost(&[1], ["a/b"].into_iter(), u64::MAX, u64::MAX).is_err());
    Ok(())
}

fn archive_cost<'a>(
    sizes: &[u64],
    paths: impl Iterator<Item = &'a str>,
    unit: u64,
    available: u64,
) -> Result<u64> {
    let layout = rlq_repair::Layout::new(sizes).map_err(|_| BAD)?;
    // Retained conversion evidence need not be in lexical order. Sorting
    // borrowed paths keeps all children of each directory contiguous.
    let mut names: Vec<_> = paths.collect();
    ensure(names.len() == sizes.len())?;
    names.sort_unstable();
    let mut previous = "";
    let mut directories = 3u64; // stage, files, repair
    let mut metadata = 1u64 << 16;
    for path in names {
        for (pos, _) in path.match_indices('/') {
            if !previous.starts_with(path.get(..=pos).ok_or(BAD)?) {
                directories = directories.checked_add(1).ok_or(BAD)?;
            }
        }
        previous = path;
        metadata = metadata
            .checked_add(2048 + 4 * path.len() as u64)
            .ok_or(BAD)?;
    }
    let folders = directories
        .checked_mul(unit)
        .ok_or(Failure::io(io::ErrorKind::StorageFull))?;
    // Preserve the four metadata allowances for two manifests, the
    // checksum list and guide. Each signature also has its own allocation.
    crate::fsx::space(
        sizes
            .iter()
            .copied()
            .chain([layout.index_bytes(); 3])
            .chain([layout.recovery_bytes(), folders, 128, 128])
            .chain([metadata; 4]),
        unit,
        available,
        false,
    )
    .map_err(|_| Failure::io(io::ErrorKind::StorageFull))
}
pub fn cost(plan: &Inventory, unit: u64, available: u64) -> Result<u64> {
    archive_cost(
        &plan.sizes(),
        plan.files.keys().map(String::as_str),
        unit,
        available,
    )
}

/// One projected GGUF plus retained evidence. No assumption about tool
/// scratch files. The caller must budget those before any real operation.
pub fn shrink_budget(
    limit: u64,
    retained: &[(&str, u64)],
    unit: u64,
    free: u64,
) -> Result<(u64, u64, u64)> {
    ensure(unit > 0)?;
    let mut sizes: Vec<_> = retained.iter().map(|(_, n)| *n).collect();
    sizes.push(0);
    let mut peak = |weight: u64| -> Result<u64> {
        *sizes.last_mut().ok_or(BAD)? = weight;
        archive_cost(
            &sizes,
            retained.iter().map(|(p, _)| *p).chain(["model.gguf"]),
            unit,
            u64::MAX,
        )
    };
    let mut high = limit.min(free.saturating_sub(2 << 30));
    if high == 0 {
        return Ok((0, 0, 0));
    }
    // An outer budget search asks for the exact cost at each candidate.
    // A representable peak always fits u64::MAX. For overflow, retain the
    // bounded search's original validation order and error classification.
    let (weight, bytes) = if free == u64::MAX
        && let Ok(bytes) = peak(high)
    {
        (high, bytes)
    } else {
        let mut low = 0;
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if peak(mid)? <= free {
                low = mid
            } else {
                high = mid - 1
            }
        }
        if low == 0 {
            return Ok((0, 0, 0));
        }
        (low, peak(low)?)
    };
    let (recovery, indices) = protection(&sizes)?;
    Ok((weight, recovery.checked_add(indices).ok_or(BAD)?, bytes))
}

#[test]
fn exact_shrink_cost_matches_bounded_search() -> Result<()> {
    let retained = [("docs/notice", 65537), ("LICENSE", 13), ("docs/card", 4095)];
    for n in [0, 1, 4095, 4097, 65537, 1 << 40] {
        let exact = shrink_budget(n, &retained, 4096, u64::MAX)?;
        assert_eq!(exact.0, n);
        assert_eq!(exact, shrink_budget(n, &retained, 4096, u64::MAX - 1)?);
        assert_eq!(exact, shrink_budget(n, &retained, 4096, exact.2)?);
    }
    assert_eq!(shrink_budget(0, &[], 4096, u64::MAX)?, (0, 0, 0));
    assert!(shrink_budget(0, &[], 0, u64::MAX).is_err());
    assert!(shrink_budget(1, &[("LICENSE", u64::MAX)], 4096, u64::MAX).is_err());
    assert!(shrink_budget(1, &[], u64::MAX, u64::MAX).is_err());
    Ok(())
}

#[test]
fn shrink_space_accounts_for_source_evidence_and_index_scratch() -> Result<()> {
    let retained = [("LICENSE", 23), ("notice.txt", 65537)];
    for unit in [4096, 65536] {
        for n in [65536, 4096 * 65536, 4097 * 65536] {
            let (weight, repair, peak) = shrink_budget(n, &retained, unit, u64::MAX)?;
            assert_eq!(weight, n);
            let (r, i) = protection(&[23, 65537, n])?;
            assert_eq!(repair, r + i);
            assert!(peak > (2 << 30) + n + repair);
            assert_eq!(shrink_budget(n + unit, &retained, unit, peak)?.0, n);
            assert!(shrink_budget(n, &retained, unit, peak - 1)?.0 < n);
            assert!(shrink_budget(n, &[], unit, peak - 1)?.0 == n);
        }
    }
    assert_eq!(shrink_budget(1024, &[], 4096, 2 << 30)?, (0, 0, 0));
    assert!(shrink_budget(1024, &[], 0, u64::MAX).is_err());
    Ok(())
}

/// Seal an explicitly approved, local archive in an exclusively controlled vault.
/// Payload bytes entering the copy buffer, excluding verification reads,
/// previously verified files, and locally generated protection data.
pub enum TransferStep {
    Payload(u64),
    Publish,
}
pub type Transfer<'a> = &'a dyn Fn(TransferStep) -> Result<()>;
pub fn archive(
    vault: &Vault,
    local: &Directory,
    host: Uuid,
    source: &Directory,
    plan: &Inventory,
    name: &str,
) -> Result<Sealed> {
    archive_tracked(vault, local, host, source, plan, name, &|_| Ok(()))
}
pub fn archive_tracked(
    vault: &Vault,
    local: &Directory,
    host: Uuid,
    source: &Directory,
    plan: &Inventory,
    name: &str,
    transfer: Transfer<'_>,
) -> Result<Sealed> {
    let tx = vault.writer(host)?;
    archive_locked(&tx, local, source, plan, name, transfer)
}
fn archive_locations<'a>(
    plan: &'a Inventory,
    name: &str,
) -> Result<(String, String, &'a str, Vec<String>)> {
    let mut sums = String::new();
    for (path, (_, hash)) in &plan.files {
        sums.push_str(&format!("{}  files/{path}\n", hex_digest(*hash)));
    }
    let content = records::digest(sums.as_bytes());
    let variant = plan
        .origin
        .as_ref()
        .map_or(if plan.folder_chat { "gguf" } else { "original" }, |o| {
            o.variant.as_str()
        });
    let version = plan
        .origin
        .as_ref()
        .map_or(content.as_str(), |o| o.revision.as_str());
    let candidates = crate::paths::locations(name, None, version, variant, &content).ok_or(BAD)?;
    Ok((sums, content, variant, candidates))
}

struct ArchiveCopy<'a> {
    tx: &'a crate::layout::Transaction<'a>,
    payload: &'a Directory,
    verified: &'a publish::Resume,
    transfer: Transfer<'a>,
}
impl ArchiveCopy<'_> {
    fn member(
        &self,
        full: &str,
        f: File,
        physical: Stamp,
        length: u64,
        hash: [u8; 32],
    ) -> Result<()> {
        let (tx, payload, verified, transfer) =
            (self.tx, self.payload, self.verified, self.transfer);
        let path = full.strip_prefix("files/").ok_or(BAD)?;
        let hex = hex_digest(hash);
        if let Some(mut prefix) = verified.prefixes.get(full).copied() {
            let mut f = f;
            f.seek(SeekFrom::Start(prefix.len))?;
            let mut buf = Vec::new();
            buf.try_reserve_exact(8 << 20)
                .map_err(|_| Failure::io(io::ErrorKind::OutOfMemory))?;
            while prefix.len < length {
                tx.verify()?;
                let n = (length - prefix.len).min(8 << 20);
                buf.resize(n as usize, 0);
                f.read_exact(&mut buf)?;
                transfer(TransferStep::Payload(n))?;
                prefix = payload.append_payload(path, prefix, &buf, || tx.verify())?;
            }
            ensure(Stamp::read(&f)? == physical && sha(payload.read_path(path)?)? == hash)?;
        } else if !verified.complete.contains_key(full) {
            let mut remaining = 0u64;
            payload.copy_payload(path, f, physical, length, &hex, |n| {
                transfer(TransferStep::Payload(n))?;
                // Bound repeated profile and vault reads during large private copies.
                if remaining < n {
                    tx.verify()?;
                    remaining = 8 << 20;
                }
                remaining = remaining.checked_sub(n).ok_or(BAD)?;
                Ok(())
            })?;
            #[cfg(test)]
            publish::crash("save", "file");
        }

        Ok(())
    }
}

fn seal_archive(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    signer: &records::Identity,
    stage: &Directory,
    repair: &Directory,
    raw: &[u8],
    sums: &str,
) -> Result<Check> {
    tx.verify()?;
    let vault = tx.vault();
    ensure(local.identity_key(false)?.public_key() == vault.public_key)?;
    let signature = signer.sign(raw).map_err(|_| BAD)?;
    for (dir, record_name, sig_name) in [
        (stage, "model.json", "model.json.sig"),
        (repair, "model.json.copy", "model.json.sig.copy"),
    ] {
        dir.put_new_guarded(record_name, raw, || tx.verify())?;
        dir.put_new_guarded(sig_name, signature.as_bytes(), || tx.verify())?;
    }
    stage.put_new_guarded("SHA256SUMS", sums.as_bytes(), || tx.verify())?;
    let text = archive_text()?;
    stage.put_new_guarded("README.txt", text.as_bytes(), || tx.verify())?;
    ensure(limited(stage, "README.txt", 65536)?.as_deref() == Some(text.as_bytes()))?;
    let pin = records::authenticate(
        vault.id,
        &records::public(&vault.public_key).map_err(|_| BAD)?,
        raw,
        &signature,
    )
    .map_err(|_| BAD)?;
    let checked = examine(vault, stage, Some(&pin))?;
    ensure(checked.intact() && checked.pin == pin)?;

    Ok(checked)
}

pub fn archive_locked(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    source: &Directory,
    plan: &Inventory,
    name: &str,
    transfer: Transfer<'_>,
) -> Result<Sealed> {
    archive_reviewed(tx, local, source, plan, (name, None), transfer)
}
pub fn archive_reviewed(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    source: &Directory,
    plan: &Inventory,
    (name, reviewed): (&str, Option<&ArchiveBudget>),
    transfer: Transfer<'_>,
) -> Result<Sealed> {
    let vault = tx.vault();
    tx.verify()?;
    ensure(crate::paths::slug(name) == name && &plan.refresh(source)? == plan)?;
    vault.root.controlled()?;
    vault.staging.controlled()?;
    vault.models.controlled()?;
    let signer = local.identity_key(false)?;
    ensure(signer.public_key() == vault.public_key)?;
    let (_, free) = vault.staging.available()?;
    if free < 2 << 30 {
        return Err(Failure::io(io::ErrorKind::StorageFull));
    }
    tx.verify()?;
    let (sums, content, variant, candidates) = archive_locations(plan, name)?;
    let mut available = None;
    let parent = maybe(vault.models.child(name))?;
    let inventory = records::digest(&serde_json::to_vec(plan).map_err(|_| BAD)?);
    let target = |leaf| -> Result<publish::Target<'_>> {
        Ok(publish::Target {
            vault,
            local,
            tx,
            action: "save",
            leaf,
            slot: publish::slot(vault, ("save", name, leaf, &inventory))?,
        })
    };
    for candidate in &candidates {
        let leaf = candidate.rsplit('/').next().ok_or(BAD)?;
        let publication = target(leaf)?;
        if let Some(state) = publication.pending()? {
            ensure(state.pin.content == content)?;
            transfer(TransferStep::Publish)?;
            plan.verify_source(source)?;
            publication.finish(parent.as_ref().ok_or(BAD)?, &state, None)?;
            return Ok(Sealed {
                created: false,
                leaf: leaf.into(),
                pin: state.pin,
            });
        }
        let existing = match &parent {
            Some(d) => maybe(d.child(leaf))?,
            None => None,
        };
        let Some(existing) = existing else {
            available.get_or_insert(leaf);
            continue;
        };
        let check = inspect(vault, local, &existing)?;
        if check.pin.content != content {
            continue;
        }
        ensure(check.intact())?;
        let raw = limited(&existing, "model.json", 16 << 20)?.ok_or(BAD)?;
        ensure(records::digest(&raw) == check.pin.record)?;
        let doc = records::parse(&raw).map_err(|_| BAD)?;
        if doc.pointer("/source/kind") != Some(&json!(plan.kind))
            || doc.pointer("/variant/label") != Some(&json!(variant))
        {
            continue;
        }
        if plan.kind == "folder" {
            let purpose = if plan.folder_chat { "ready" } else { "archive" };
            if doc.pointer("/variant/purpose") != Some(&json!(purpose)) {
                continue;
            }
        }
        if let Some(origin) = &plan.origin
            && (doc.pointer("/source/repo") != Some(&json!(origin.repo))
                || doc.pointer("/source/revision") != Some(&json!(origin.revision)))
        {
            continue;
        }
        transfer(TransferStep::Publish)?;
        plan.verify_source(source)?;
        tx.verify()?;
        return Ok(Sealed {
            created: false,
            leaf: leaf.into(),
            pin: check.pin,
        });
    }
    let leaf = available.ok_or(Failure::io(io::ErrorKind::AlreadyExists))?;
    let publish::Work {
        job,
        stage,
        verified,
    } = target(leaf)?.work(
        &plan.expected_payload(),
        |path| plan.original(source, path),
        |_, _| Err(BAD),
        &|prior| {
            let (unit, free) = vault.staging.available()?;
            let current = ArchiveBudget::calculate(plan, unit, free, prior)?;
            ensure(reviewed.is_none_or(|expected| expected == &current))
        },
    )?;
    let payload = stage.child("files")?;
    let repair = stage.child("repair")?;
    let mut files = Vec::new();

    let mut incoming = Vec::new();
    for (path, (stamp, hash)) in &plan.files {
        tx.verify()?;
        let f = source.read_path(plan.mapping.get(path).unwrap_or(path))?;
        let physical = plan.source_stamp(path, *stamp);
        ensure(Stamp::read(&f)? == physical)?;
        let hex = hex_digest(*hash);
        let full = format!("files/{path}");
        ArchiveCopy {
            tx,
            payload: &payload,
            verified: &verified,
            transfer,
        }
        .member(&full, f, physical, stamp.len, *hash)?;
        let evidence = plan
            .origin
            .as_ref()
            .and_then(|o| o.evidence.get(path))
            .map(|(algorithm, value)| json!({"algorithm":algorithm,"value":value}));
        files.push(json!({"path":full,"size":stamp.len,"sha256":hex,"role":rlq_model::role(path,None).label(),"publisher_hash":evidence,"matched_publisher":evidence.is_some()}));
        incoming.push((full, stamp.len, *hash));
    }
    transfer(TransferStep::Publish)?;
    if plan.kind == "lmstudio" {
        plan.validate_provider(&payload)?;
    }
    let selected = match &plan.origin {
        Some(o) => verify_selection(&payload, plan, &o.variant)?,
        None if plan.folder_chat => Some(plan.chat_selection(&payload)?),
        None => None,
    };
    let expected = incoming
        .iter()
        .map(|(path, len, hash)| scan::Incoming {
            path,
            length: *len,
            sha256: *hash,
        })
        .collect::<Vec<_>>();
    tx.verify()?;
    let layout = rlq_repair::Layout::new(&plan.sizes()).map_err(|_| BAD)?;
    let seal = write_repair(
        &repair,
        layout,
        &|| tx.verify(),
        #[cfg(test)]
        "save",
        |parity, index| {
            let seal = scan::protect(
                &Tree::open(&stage)?,
                &expected,
                parity,
                index,
                &mut vault.staging.scratch()?,
            )?;
            let hash = seal.index_hash;
            Ok((seal, hash))
        },
    )?;
    let index_hash = hex_digest(seal.index_hash);

    let id = Uuid::now_v7();
    let origin = plan.origin.as_ref();
    let licence = origin.and_then(|o| o.licence.as_ref());
    let licence_file = plan
        .files
        .keys()
        .find(|k| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "license" | "license.md" | "license.txt" | "licence" | "licence.md" | "licence.txt"
            )
        })
        .map(|k| format!("files/{k}"));
    let mut missing = vec!["publisher"];
    if let Some(o) = origin {
        missing.extend(o.missing.iter().map(String::as_str));
    }
    if licence.is_none() && !missing.contains(&"licence") {
        missing.push("licence");
    }
    if selected.is_none()
        && missing.contains(&"template")
        && let Some((stamp, hash)) = plan.files.get("tokenizer_config.json")
        && stamp.len <= 1 << 20
    {
        let mut raw = Vec::new();
        payload
            .read_path("tokenizer_config.json")?
            .take(stamp.len + 1)
            .read_to_end(&mut raw)?;
        ensure(raw.len() as u64 == stamp.len && records::digest(&raw) == hex_digest(*hash))?;
        if has_chat_template(&raw) {
            missing.retain(|s| *s != "template");
        }
    }
    let (purpose, entry, chat) = if let Some(selected) = selected {
        // A runtime-oriented selection does not confer compatibility.
        // External tokenizer or template execution is never inferred.
        for (key, present) in [
            ("tokenizer", selected.tokenizer),
            ("template", selected.template),
        ] {
            if present {
                missing.retain(|s| *s != key);
            }
        }
        (
            "ready",
            Some(selected.weights.into_iter().next().ok_or(BAD)?),
            if selected.tokenizer && selected.template {
                "unknown"
            } else {
                "incomplete"
            },
        )
    } else if origin.is_some() && variant == "original" {
        ("original", None, "unknown")
    } else {
        ("archive", None, "unknown")
    };
    let record = json!({
    "format":1,"id":id,"name":name,"slug":name,"publisher":null,"original_publisher":null,
    "source":{"kind":plan.kind,"saved_at":jiff::Timestamp::now().to_string(),"repo":origin.map(|o|&o.repo),"revision":origin.map(|o|&o.revision),"requested":origin.map(|o|&o.requested)},
    "variant":{"purpose":purpose,"label":variant,"entry":entry,"projector":null},
    "licence":{"id":licence,"file":licence_file,"allows_sharing":false,"gated":false},
    "files":files,"total_bytes":plan.total()?,"model":{"format":"unknown"},
    "capabilities":{"chat":chat,"vision":"unknown"},"missing":missing,
    "repair":{"format":"rlq-rs-1","index_sha256":index_hash,"recovery_sha256":hex_digest(seal.recovery_hash)},
    "content_id":content,"made_by":concat!("Reliquary AI ",env!("CARGO_PKG_VERSION"))
    });
    let raw = serde_json::to_vec(&record).map_err(|_| BAD)?;
    let checked = seal_archive(tx, local, &signer, &stage, &repair, &raw, &sums)?;
    let pin = checked.pin.clone();
    ensure(plan.refresh(source)? == *plan)?;
    tx.verify()?;
    let destination = match maybe(vault.models.child(name))? {
        Some(d) => d,
        None => vault.models.mkdir(name)?,
    };
    destination.controlled()?;
    target(leaf)?.publish(&destination, &stage, job, &checked)?;
    Ok(Sealed {
        created: true,
        leaf: leaf.into(),
        pin,
    })
}

fn bytes<const N: usize>(f: &mut File) -> Result<[u8; N]> {
    let mut b = [0; N];
    f.read_exact(&mut b)?;
    Ok(b)
}

fn replay_patches(
    mut file: File,
    count: u64,
    mut apply: impl FnMut(&str, u64, &[u8]) -> Result<()>,
) -> Result<()> {
    file.rewind()?;
    let mut buf = [0; 65536];
    for _ in 0..count {
        let len = u16::from_le_bytes(bytes(&mut file)?) as usize;
        ensure(len <= 4096)?;
        let mut name = vec![0; len];
        file.read_exact(&mut name)?;
        let path = std::str::from_utf8(&name).map_err(|_| BAD)?;
        ensure(path.starts_with("files/") && crate::paths::valid(path))?;
        let offset = u64::from_le_bytes(bytes(&mut file)?);
        let n = u32::from_le_bytes(bytes(&mut file)?) as usize;
        let hash = bytes::<32>(&mut file)?;
        let part = buf.get_mut(..n).ok_or(BAD)?;
        file.read_exact(part)?;
        ensure(crate::fsx::patch_hash(path, offset, part).as_bytes() == &hash)?;
        apply(path, offset, part)?;
    }
    ensure(file.stream_position()? == file.metadata()?.len())
}

pub fn repair(
    vault: &Vault,
    local: &Directory,
    host: Uuid,
    dir: &Directory,
    approved: &Check,
) -> Result<Check> {
    dir.belongs_to(&vault.models)?;
    vault.control.controlled()?;
    let tx = vault.writer(host)?;
    repair_locked(&tx, local, dir, approved, Uuid::now_v7())
}
pub fn repair_locked(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    dir: &Directory,
    approved: &Check,
    job: Uuid,
) -> Result<Check> {
    let vault = tx.vault();
    dir.belongs_to(&vault.models)?;
    vault.control.controlled()?;
    // There is no immutable filesystem snapshot on this path. An interrupted
    // scan is evidence of progress only, never authority to skip earlier bytes.
    let generation = Uuid::now_v7();
    let pin = &approved.pin;
    ensure(pin.vault == vault.id && local.pin(vault.id, pin.model)?.as_ref() == Some(pin))?;
    let progress_name = format!("{}-{}.scan", vault.id, pin.model);
    // Invalidate the previous quick result before the first window, including
    // when media I/O fails before a window checkpoint can be written.
    tx.verify()?;
    let start = json!({"v":1,"operation":job,"generation":generation,"record":pin.record,
        "device":dir.identity().device,"directory":dir.identity().inode,
        "scanned_windows":0,"time":jiff::Timestamp::now().to_string(),"full_pass":false});
    local.scan_progress(&progress_name, start.to_string().as_bytes())?;
    #[cfg(test)]
    publish::crash("check", "start");
    let mut missing = 0u64;
    let mut deficit = 0u64;
    let current = examine_progress(
        vault,
        dir,
        Some(pin),
        None,
        None,
        |damage, reference, snapshot| {
            tx.verify()?;
            ensure(reference.pin() == pin && snapshot == approved.snapshot)?;
            missing = missing
                .checked_add(damage.missing.len() as u64)
                .ok_or(BAD)?;
            deficit = deficit.checked_add(damage.deficit() as u64).ok_or(BAD)?;
            let index = reference
                .manifest()
                .data
                .pointer("/repair/index_sha256")
                .and_then(|v| v.as_str())
                .ok_or(BAD)?;
            let state = json!({"v":1,"operation":job,"generation":generation,"record":pin.record,
            "index":index,"device":dir.identity().device,"directory":dir.identity().inode,
            "file_stamps_digest":snapshot,"scanned_windows":damage.window+1,"missing":missing,
            "deficit":deficit,"time":jiff::Timestamp::now().to_string(),"full_pass":false});
            local.scan_progress(&progress_name, state.to_string().as_bytes())?;
            #[cfg(test)]
            {
                publish::crash("check", "progress");
                if damage.window > 0 && deficit > 0 {
                    publish::crash("check", "deficit");
                }
            }
            Ok(())
        },
    )?;
    ensure(
        current == *approved
            && current.report.identity_confirmed
            && !current.replicas.contains(&Replica::Altered),
    )?;
    tx.verify()?;
    if current.intact() {
        current.record_pass(local)?;
        tx.verify()?;
        local.scan_progress(&progress_name, b"done")?;
        return Ok(current);
    }
    let report = &current.report;
    let fault = DamageRecord {
        operation: Some(job),
        v: 1,
        record: pin.record.clone(),
        time: jiff::Timestamp::now().as_second(),
        damaged_blocks: report.damaged_blocks,
        damaged_recovery: report.damaged_recovery,
        lengths_changed: report.lengths_changed,
        metadata_changed: !report.sums_match
            || !report.index_valid.iter().all(|v| *v)
            || current.replicas != [Replica::Valid; 4],
        extra: report.extra,
        recovery_length_changed: report.recovery_length_changed,
        differing_files: report.differing_files,
    };
    tx.verify()?;
    local.record_fault(
        &format!("{}-{}.fault", pin.vault, pin.model),
        &serde_json::to_vec(&fault).map_err(|_| BAD)?,
    )?;
    ensure(!report.extra && report.long_files == 0 && report.deficit == 0)?;
    if !report.index_valid.contains(&true) {
        ensure(report.differing_files == 0 && report.lengths_changed == 0)?;
    }
    let (reference, _) = auth(vault, dir, Some(&current.pin))?;
    let tree = Tree::open(dir)?;
    let SealBytes {
        record: raw,
        signature,
    } = seal_bytes(dir, &vault.public_key, &current.pin, current.replicas)?;
    let manifest = reference.manifest();
    let previous_sums = maybe(dir.read("SHA256SUMS"))?
        .as_ref()
        .map(Stamp::read)
        .transpose()?;
    let sums = manifest.sums.as_bytes();
    let repair = dir.child("repair")?;
    repair.controlled()?;
    let rebuild = report.index_valid != [true, true]
        || report.damaged_recovery > 0
        || report.recovery_length_changed;
    let (unit, free) = dir.available()?;
    let scratch = report.damaged_blocks.checked_mul(65536 + 4200).ok_or(BAD)?;
    let needed = if rebuild {
        manifest.layout.payload_bytes().checked_mul(2).ok_or(BAD)?
    } else {
        0
    };
    let metadata_space = if report.sums_match && !current.replicas.contains(&Replica::Absent) {
        0
    } else {
        (raw.len() as u64 + signature.len() as u64 + sums.len() as u64) * 2
    };
    crate::fsx::space([scratch, needed, metadata_space], unit, free, false)
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
    let mut patches = vault.staging.scratch()?;
    let mut count = 0;
    if report.damaged_blocks != 0 {
        let idx = if report.index_valid == [true, true] || report.index_valid == [true, false] {
            INDEX
        } else {
            COPY
        };
        reference.reconstruct(&tree, sums, page(dir, idx)?.ok_or(BAD)?, |part| {
            tx.verify()?;
            Directory::save_patch(&mut patches, part.path, part.offset, part.bytes)?;
            count += 1;
            Ok(())
        })?;
        ensure(count == report.damaged_blocks)?;
    }
    for file in manifest
        .data
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or(BAD)?
    {
        let path = file.get("path").and_then(|v| v.as_str()).ok_or(BAD)?;
        if file.get("size").and_then(|v| v.as_u64()) == Some(0) && !tree.files.contains_key(path) {
            tx.verify()?;
            Directory::save_patch(&mut patches, path, 0, &[])?;
            count += 1;
        }
    }
    patches.sync_all()?;
    tree.stable()?;
    ensure(inspect(vault, local, dir)? == current)?;
    tx.repair_event(job, Phase::Intent, current.pin.model)?;
    let mut stamps = tree.files;
    replay_patches(patches, count, |path, offset, data| {
        tx.verify()?;
        let old = stamps.get(path).copied();
        let new = dir.patch(path, old, offset, data)?;
        #[cfg(test)]
        {
            publish::crash("repair", "block");
            if old.is_some_and(|stamp| stamp.len < new.len) {
                publish::crash("repair", "length");
            }
        }
        stamps.insert(path.to_string(), new);
        Ok(())
    })?;
    if rebuild {
        let mut parity = vault.staging.scratch()?;
        let mut index = vault.staging.scratch()?;
        let updated = Tree::open(dir)?;
        reference.rebuild(
            &updated,
            &mut parity,
            &mut index,
            &mut vault.staging.scratch()?,
        )?;
        updated.stable()?;
        for (invalid, path, file) in [
            (
                matches!(report.index_valid, [false, _]),
                "index.bin",
                &index,
            ),
            (
                matches!(report.index_valid, [_, false]),
                "index.copy.bin",
                &index,
            ),
            (
                report.damaged_recovery > 0 || report.recovery_length_changed,
                "recovery.bin",
                &parity,
            ),
        ] {
            if invalid {
                tx.verify()?;
                let stamp = maybe(repair.read(path))?
                    .as_ref()
                    .map(Stamp::read)
                    .transpose()?;
                let key = if path == "recovery.bin" {
                    "recovery_sha256"
                } else {
                    "index_sha256"
                };
                let expected = manifest
                    .data
                    .get("repair")
                    .and_then(|r| r.get(key))
                    .and_then(|h| h.as_str())
                    .ok_or(BAD)?;
                repair.swap_verified(path, file.try_clone()?, stamp, expected, || tx.verify())?;
                #[cfg(test)]
                if path == "recovery.bin" {
                    publish::crash("repair", "parity");
                }
            }
        }
    }
    // Only missing replicas may be recreated. An existing invalid signature
    // is a trust conflict even if the other copy validates.
    for (status, (parent, name, bytes)) in current.replicas.into_iter().zip([
        (dir, "model.json", &raw),
        (dir, "model.json.sig", &signature),
        (&repair, "model.json.copy", &raw),
        (&repair, "model.json.sig.copy", &signature),
    ]) {
        if status == Replica::Absent {
            tx.verify()?;
            parent.put_new(name, bytes)?;
        }
    }
    if !report.sums_match {
        tx.verify()?;
        ensure(records::digest(sums) == current.pin.content)?;
        let mut staged = vault.staging.scratch()?;
        std::io::Write::write_all(&mut staged, sums)?;
        dir.swap_verified(
            "SHA256SUMS",
            staged,
            previous_sums,
            &current.pin.content,
            || tx.verify(),
        )?;
    }
    let after = inspect(vault, local, dir)?;
    ensure(after.pin == *pin)?;
    tx.verify()?;
    after.record_pass(local)?;
    tx.repair_event(job, Phase::Completed, current.pin.model)?;
    tx.verify()?;
    local.scan_progress(&progress_name, b"done")?;
    Ok(after)
}

type Origin<'a> = (&'a Vault, &'a Directory);
struct ReplicaInputs<'a> {
    sources: Vec<Tree<'a>>,
    reader: Option<Pages>,
    binding: String,
}

fn replica_inputs<'a>(
    reference: &Reference,
    dir: &Directory,
    approved: &Check,
    donors: &[Origin<'a>],
    local: &Directory,
) -> Result<ReplicaInputs<'a>> {
    let mut reader = None;
    for (valid, path) in approved.report.index_valid.iter().zip([INDEX, COPY]) {
        if *valid {
            reader = Some(page(dir, path)?.ok_or(BAD)?);
            break;
        }
    }
    let mut sources = vec![];
    let mut evidence = vec![];
    let mut ids = BTreeSet::from([approved.pin.vault]);
    for &(v, d) in donors {
        v.unchanged()?;
        ensure(ids.insert(v.id) && dir.identity() != d.identity())?;
        let before = observations(d)?;
        let (r, replicas) = auth(v, d, None)?;
        ensure(replicas == [Replica::Valid; 4] && reference.compatible(&r))?;
        ensure(local.pin(v.id, r.pin().model)?.as_ref() == Some(r.pin()))?;
        let tree = Tree::open(d)?;
        if reader.is_none() {
            for path in [INDEX, COPY] {
                if let Some(mut candidate) = page(d, path)?
                    && reference.valid_index(&mut candidate)?
                {
                    reader = Some(candidate);
                    break;
                }
            }
        }
        ensure(before == observations(d)?)?;
        evidence.push((
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
            r.pin().record.clone(),
            stamp_digest(d, &before, &tree)?,
        ));
        sources.push(tree);
    }
    if reader.is_none() {
        ensure(approved.report.differing_files == 0 && approved.report.lengths_changed == 0)?;
    }
    Ok(ReplicaInputs {
        sources,
        reader,
        binding: records::digest(&serde_json::to_vec(&evidence).map_err(|_| BAD)?),
    })
}

fn coverage(
    reference: &Reference,
    dir: &Directory,
    check: &Check,
    sources: &[Tree<'_>],
    reader: Option<Pages>,
) -> Result<Vec<scan::WindowDeficit>> {
    if check.report.index_valid.contains(&true) && (check.report.deficit == 0 || sources.is_empty())
    {
        return Ok(check.report.deficit_windows.clone());
    }
    let Some(reader) = reader else {
        return Ok(Vec::new());
    };
    let tree = Tree::open(dir)?;
    let deficit = reference.deficit(&tree, &sources.iter().collect::<Vec<_>>(), reader)?;
    tree.stable()?;
    for source in sources {
        source.stable()?;
    }
    Ok(deficit)
}

pub fn preflight_replica(
    (src, dir): Origin<'_>,
    local: &Directory,
    check: &Check,
    donors: &[Origin<'_>],
) -> Result<(String, Vec<scan::WindowDeficit>)> {
    ensure(
        check.report.identity_confirmed
            && (check.report.sums_match || check.sums_absent)
            && !check.report.extra
            && !check.replicas.contains(&Replica::Altered),
    )?;
    let (reference, status) = auth(src, dir, Some(&check.pin))?;
    ensure(
        status == check.replicas
            && local.pin(src.id, check.pin.model)?.as_ref() == Some(&check.pin),
    )?;
    let inputs = replica_inputs(&reference, dir, check, donors, local)?;
    let deficit = coverage(&reference, dir, check, &inputs.sources, inputs.reader)?;
    Ok((inputs.binding, deficit))
}

pub fn replicate(
    (src, dir): Origin<'_>,
    donors: &[Origin<'_>],
    dst: &Vault,
    local: &Directory,
    host: Uuid,
    approved: &Check,
    (group, leaf): (&str, &str),
) -> Result<scan::Rescue> {
    replicate_tracked(
        (src, dir),
        donors,
        &dst.writer(host)?,
        local,
        (approved, None, None, None),
        (group, leaf),
        &|_| Ok(()),
    )
}
pub fn replicate_tracked(
    (src, dir): Origin<'_>,
    donors: &[Origin<'_>],
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    (approved, history, binding, budget): (
        &Check,
        Option<&GenerationCopy>,
        Option<&str>,
        Option<&ArchiveBudget>,
    ),
    (group, leaf): (&str, &str),
    transfer: Transfer<'_>,
) -> Result<scan::Rescue> {
    let dst = tx.vault();
    tx.verify()?;
    ensure(donors.iter().all(|(v, _)| v.id != dst.id))?;
    ensure(
        src.id != dst.id
            && src.public_key == dst.public_key
            && approved.report.identity_confirmed
            && (approved.report.sums_match || approved.sums_absent)
            && !approved.report.extra
            && !approved.replicas.contains(&Replica::Altered),
    )?;
    ensure(&inspect(src, local, dir)? == approved)?;
    ensure(src.models.child(group)?.child(leaf)?.identity() == dir.identity())?;
    tx.verify()?;
    let key = local.identity_key(false)?;
    ensure(key.public_key() == dst.public_key)?;
    let (reference, status) = auth(src, dir, Some(&approved.pin))?;
    ensure(status == approved.replicas)?;
    let seal = seal_bytes(dir, &src.public_key, &approved.pin, status)?;
    let mut inputs = replica_inputs(&reference, dir, approved, donors, local)?;
    ensure(binding.is_none_or(|expected| expected == inputs.binding))?;
    let pin = Pin {
        vault: dst.id,
        ..approved.pin.clone()
    };
    tx.verify()?;
    let acceptance = key.acceptance(&pin, &src.public_key).map_err(|_| BAD)?;
    let copy_history = || -> Result<()> {
        if let Some(history) = history {
            history.install(src, tx, local, &approved.pin)?;
        }
        Ok(())
    };
    let name = format!("{}.acceptance.json", pin.model);
    for place in [&dst.root, &dst.staging, &dst.models, &dst.state] {
        place.controlled()?;
    }
    let publication = publish::Target {
        vault: dst,
        local,
        tx,
        action: "copy",
        leaf,
        slot: publish::slot(dst, ("copy", group, leaf, &pin))?,
    };
    if let Some(state) = publication.pending()? {
        ensure(
            state.pin == pin && limited(&dst.state, &name, 4096)?.as_ref() == Some(&acceptance),
        )?;
        transfer(TransferStep::Publish)?;
        tx.verify()?;
        copy_history()?;
        publication.finish(&dst.models.child(group)?, &state, None)?;
        return Ok(scan::Rescue::default());
    }
    let dest = match maybe(dst.models.child(group))? {
        Some(g) => {
            if let Some(existing) = maybe(g.child(leaf))? {
                let existing = inspect(dst, local, &existing)?;
                ensure(
                    existing.pin == pin
                        && existing.intact()
                        && limited(&dst.state, &name, 4096)?.as_ref() == Some(&acceptance),
                )?;
                transfer(TransferStep::Publish)?;
                return Ok(scan::Rescue::default());
            }
            Some(g)
        }
        None => None,
    };
    tx.verify()?;
    let expected_files = reference.expected_payload();
    let publish::Work {
        job,
        stage,
        verified,
    } = publication.work(
        &expected_files,
        |path| replica_space::original(approved, dir, path),
        |stage, resume| inputs.review(stage, resume, &reference, dir, &|| tx.verify()),
        &|prior| {
            tx.verify()?;
            let (unit, free) = dst.staging.available()?;
            let current =
                reference.replica_space(unit, history.map_or(0, |h| h.summary().1), prior)?;
            ensure(budget.is_none_or(|expected| expected == &current))?;
            crate::fsx::space([current.peak_bytes], unit, free, false)
                .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
            tx.verify()
        },
    )?;
    let result = materialize(
        &reference,
        dir,
        &inputs.sources,
        inputs.reader,
        (&stage, &verified, transfer),
        seal,
        || tx.verify(),
    )?;
    if !donors.is_empty() {
        ensure(
            replica_inputs(&reference, dir, approved, donors, local)?.binding == inputs.binding,
        )?;
    }
    let checked = examine(dst, &stage, Some(&pin))?;
    ensure(checked.intact() && checked.pin == pin && &inspect(src, local, dir)? == approved)?;
    tx.verify()?;
    let dest = match dest {
        Some(g) => g,
        None => dst.models.mkdir(group)?,
    };
    dest.controlled()?;
    if maybe(dst.state.read(&name))?.is_none() {
        tx.verify()?;
        dst.state.put_new(&name, &acceptance)?;
    }
    ensure(limited(&dst.state, &name, 4096)?.as_ref() == Some(&acceptance))?;
    tx.verify()?;
    copy_history()?;
    publication.publish(&dest, &stage, job, &checked)?;
    Ok(result)
}

impl publish::Resume {
    /// Replay the approved reconstruction read-only before touching a sparse
    /// stage. Full length is not proof that earlier offsets were ever written.
    fn review_sparse(
        &mut self,
        stage: &Directory,
        reference: &Reference,
        dir: &Directory,
        sources: &[Tree<'_>],
        reader: &mut Pages,
        verify: &dyn Fn() -> Result<()>,
    ) -> Result<bool> {
        let staged = Tree::open(stage)?;
        for (path, row) in &self.sparse {
            ensure(staged.files.get(path) == Some(&row.stamp))?;
        }
        let source = Tree::open(dir)?;
        let mut valid = true;
        let mut gaps = 0;
        let mut buf = vec![0u8; rlq_repair::BLOCK];
        let mut checked = 0u64;
        reference.rescue(
            &source,
            &sources.iter().collect::<Vec<_>>(),
            reader,
            |part| {
                if checked.is_multiple_of(128) {
                    verify()?;
                }
                checked += 1;
                let Some(row) = self.sparse.get_mut(part.path) else {
                    return Ok(());
                };
                let n = row
                    .stamp
                    .len
                    .saturating_sub(part.offset)
                    .min(part.bytes.len() as u64) as usize;
                if n == 0 || !valid {
                    return Ok(());
                }
                let chunk = buf.get_mut(..n).ok_or(scan::Error::Conflict)?;
                staged.read_exact(part.path, part.offset, chunk)?;
                if let Some(matched) = chunk.iter().zip(part.bytes).position(|(a, b)| a != b) {
                    // Preserve conflicting nonzero bytes in the original job.
                    // Bound the exception list independently of the model size.
                    if gaps >= 65536
                        || chunk
                            .get(matched..)
                            .ok_or(scan::Error::Conflict)?
                            .iter()
                            .any(|b| *b != 0)
                    {
                        valid = false;
                    } else {
                        row.gaps.insert(part.offset, matched);
                        gaps += 1;
                    }
                }
                Ok(())
            },
        )?;
        staged.stable()?;
        source.stable()?;
        for donor in sources {
            donor.stable()?;
        }
        verify()?;
        Ok(valid)
    }
}

fn materialize(
    reference: &Reference,
    dir: &Directory,
    sources: &[Tree<'_>],
    reader: Option<Pages>,
    (stage, verified, transfer): (&Directory, &publish::Resume, Transfer<'_>),
    seal: SealBytes,
    verify: impl Fn() -> Result<()>,
) -> Result<scan::Rescue> {
    let repair = stage.child("repair")?;
    let tree = Tree::open(dir)?;
    let mut stamps = verified.prefixes.clone();
    stamps.extend(
        verified
            .sparse
            .iter()
            .map(|(path, item)| (path.clone(), item.stamp)),
    );
    for p in reference.empty_paths() {
        if !verified.complete.contains_key(p) {
            verify()?;
            stage.patch(p, None, 0, &[])?;
        }
    }
    // Only unpublished output is batched. Flush before changing files,
    // seeking backwards for restored blocks, or reading any staged bytes.
    let mut pending = Vec::<u8>::new();
    pending
        .try_reserve_exact(8 << 20)
        .map_err(|_| Failure::io(io::ErrorKind::OutOfMemory))?;
    let mut current = String::new();
    let mut offset = 0;
    let mut flush = |path: &str, start: u64, buf: &mut Vec<u8>| -> Result<()> {
        if !buf.is_empty() {
            verify()?;
            let stamp = if verified.prefixes.contains_key(path) {
                let prior = *stamps.get(path).ok_or(BAD)?;
                ensure(prior.len == start)?;
                stage.append_payload(path, prior, buf, &verify)?
            } else if verified.sparse.contains_key(path) {
                stage.fill_gap(path, *stamps.get(path).ok_or(BAD)?, start, buf, &verify)?
            } else {
                stage.patch(path, stamps.get(path).copied(), start, buf)?
            };
            stamps.insert(path.to_owned(), stamp);
            #[cfg(test)]
            publish::crash("copy", "file");
            buf.clear();
        }
        Ok(())
    };
    let emit = |mut part: scan::Replacement<'_>| -> std::result::Result<(), scan::Error> {
        if verified.complete.contains_key(part.path) {
            return Ok(());
        }
        let skip = if let Some(row) = verified.sparse.get(part.path) {
            row.gaps
                .get(&part.offset)
                .map_or(row.stamp.len.saturating_sub(part.offset), |n| *n as u64)
        } else {
            verified
                .prefixes
                .get(part.path)
                .map_or(0, |p| p.len.saturating_sub(part.offset))
        };
        if skip > 0 {
            let skip = skip.min(part.bytes.len() as u64);
            part.bytes = part
                .bytes
                .get(skip as usize..)
                .ok_or(scan::Error::Conflict)?;
            if part.bytes.is_empty() {
                return Ok(());
            }
            part.offset = part.offset.checked_add(skip).ok_or(scan::Error::Conflict)?;
        }
        if current != part.path
            || offset + pending.len() as u64 != part.offset
            || pending.len() + part.bytes.len() > 8 << 20
        {
            flush(&current, offset, &mut pending)?;
            current.clear();
            current.push_str(part.path);
            offset = part.offset;
        }
        transfer(TransferStep::Payload(part.bytes.len() as u64))?;
        pending.extend_from_slice(part.bytes);
        Ok(())
    };
    let result = match reader {
        Some(index) => reference.rescue(&tree, &sources.iter().collect::<Vec<_>>(), index, emit)?,
        None => reference.copy_whole(&tree, emit)?,
    };
    flush(&current, offset, &mut pending)?;
    drop(pending);
    transfer(TransferStep::Publish)?;
    tree.stable()?;
    for snap in sources {
        snap.stable()?;
    }
    verify()?;
    write_repair(
        &repair,
        reference.manifest().layout,
        &verify,
        #[cfg(test)]
        "copy",
        |recovery, index| {
            reference.rebuild(&Tree::open(stage)?, recovery, index, &mut stage.scratch()?)?;
            Ok(((), reference.index_digest()))
        },
    )?;
    for (name, data) in [
        ("model.json", seal.record),
        ("model.json.sig", seal.signature),
    ] {
        verify()?;
        stage.put_new(name, &data)?;
        repair.put_new(&format!("{name}.copy"), &data)?;
    }
    let sums = reference.manifest().sums.as_bytes();
    ensure(records::digest(sums) == reference.pin().content)?;
    verify()?;
    stage.put_new("SHA256SUMS", sums)?;
    stage.put_new("README.txt", archive_text()?.as_bytes())?;
    Ok(result)
}

/// A copied seal has a destination signature stored outside its model directory.
/// Only forward a statement with the exact recognised fields.
pub fn recovery_acceptance(v: &Vault, pin: &Pin) -> Result<Option<Vec<u8>>> {
    ensure(v.id == pin.vault)?;
    let bytes = limited(&v.state, &format!("{}.acceptance.json", pin.model), 4096)?;
    if let Some(raw) = &bytes {
        check_acceptance(raw, pin, &v.public_key)?;
    }
    Ok(bytes)
}

/// Hold the private destination parent while rebuilding a standalone plan.
/// A consumed intent survives relocation of the published model.
pub struct RestoreLock<'a> {
    fresh: &'a dyn Fn() -> bool,
    parent: &'a Directory,
    _lock: crate::fsx::ExclusiveFile,
    job: Uuid,
    marker: String,
}
impl<'a> RestoreLock<'a> {
    pub fn acquire(
        parent: &'a Directory,
        job: Uuid,
        fresh: &'a dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        parent.require_local_write()?;
        let lock = parent.creation_lock()?;
        let marker = format!(".rlq-restore-{job}.intent");
        if maybe(parent.read(&marker))?.is_some()
            || maybe(parent.child(&job.to_string()))?.is_some()
        {
            return Ok(None);
        }
        Ok(Some(Self {
            fresh,
            parent,
            _lock: lock,
            job,
            marker,
        }))
    }
    fn consume(&self, hash: &str, recheck: impl FnOnce() -> Result<()>) -> Result<()> {
        let authorize = || {
            if (self.fresh)() {
                Ok(())
            } else {
                Err(Failure::io(io::ErrorKind::TimedOut))
            }
        };
        authorize()?;
        self.parent
            .put_new_guarded(&self.marker, hash.as_bytes(), || {
                recheck()?;
                authorize()
            })
    }
}

#[test]
fn restore_expiry_leaves_no_receipt_or_temporary_file() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let job = Uuid::now_v7();
    let leaf = format!("rlq-expiry-{job}");
    let parent = Directory::absolute(&temp)?.mkdir(&leaf)?;
    let hash = records::digest(b"plan");
    for reject in [1, 2] {
        let calls = std::cell::Cell::new(0);
        let fresh = || {
            calls.set(calls.get() + 1);
            calls.get() != reject
        };
        let guard = RestoreLock::acquire(&parent, job, &fresh)?.ok_or(BAD)?;
        let result = guard.consume(&hash, || {
            assert_eq!(reject, 2);
            assert_eq!(calls.get(), 1);
            Ok(())
        });
        assert_eq!(result, Err(Failure::io(io::ErrorKind::TimedOut)));
        assert_eq!(calls.get(), reject);
        assert!(parent.entries()?.is_empty());
    }
    std::fs::remove_dir(temp.join(leaf))?;
    Ok(())
}

/// Original locations from the approved standalone restore request.
pub struct RestorePaths<'a> {
    pub allocation_unit: u64,
    pub model: &'a str,
    pub evidence: &'a str,
    pub from: &'a [String],
    pub to: &'a std::path::Path,
}
// An exported reference cannot also be a subtree of a supplying copy,
// or contain one. Check open ancestors even when path spellings differ.
fn separate_evidence(
    evidence: &Directory,
    source: &Directory,
    donors: &[(Directory, Check)],
) -> Result<()> {
    evidence.separate(source)?;
    for (dir, _) in donors {
        evidence.separate(dir)?;
    }
    Ok(())
}

impl RestorePaths<'_> {
    fn destination(&self, parent: &Directory) -> Result<()> {
        parent.controlled()?;
        parent.require_restore_location(
            self.to
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(BAD)?,
        )?;
        ensure(Directory::absolute(self.to.parent().ok_or(BAD)?)?.identity() == parent.identity())
    }
    pub fn verify(
        &self,
        parent: &Directory,
        source: &Directory,
        evidence: &Directory,
        donors: &[(Directory, Check)],
    ) -> Result<()> {
        ensure(self.from.len() == donors.len())?;
        separate_evidence(evidence, source, donors)?;
        for (path, dir) in [(self.model, source), (self.evidence, evidence)]
            .into_iter()
            .chain(
                self.from
                    .iter()
                    .zip(donors)
                    .map(|(path, (dir, _))| (path.as_str(), dir)),
            )
        {
            ensure(Directory::absolute(path.as_ref())?.identity() == dir.identity())?;
            parent.outside(dir)?;
        }
        self.destination(parent)
    }
}

fn check_standalone(dir: &Directory, approved: &Check) -> Result<()> {
    let tree = Tree::open(dir)?;
    ensure(standalone_observation(dir, &observations(dir)?, &tree)? == approved.observation)
}

// Only apply this to our new output. Supplying copies may be damaged,
// read-only, or on media with different ownership and permission semantics.
fn check_output_tree(
    dir: &Directory,
    checked: &Check,
    snapshot: impl FnOnce(&Directory, &[Option<Stamp>], &Tree<'_>) -> Result<String>,
) -> Result<()> {
    ensure(checked.intact())?;
    publish::shape(dir)?;
    let metadata = observations(dir)?;
    let tree = Tree::open(dir)?;
    ensure(snapshot(dir, &metadata, &tree)? == checked.snapshot)?;
    let mut files = tree.files;
    for (name, stamp) in crate::reader::OBSERVED.into_iter().zip(metadata) {
        ensure(files.insert(name.to_owned(), stamp.ok_or(BAD)?).is_none())?;
    }
    dir.checked_data_tree(&files)
}

impl Proof {
    /// Match all authority to one externally retained identity digest. The
    /// descriptor is meaningful only through this independently supplied value.
    pub fn inspect_adoption(&self, expected: &str, v: &Vault, dir: &Directory) -> Result<Check> {
        ensure(
            self.identity_sha256 == expected
                && self.key == v.public_key
                && self.pin.vault == v.id
                && self.descriptor.as_deref() == Some(v.descriptor_digest())
                && self.acceptance == recovery_acceptance(v, &self.pin)?,
        )?;
        publish::shape(dir)?;
        let check = examine(v, dir, Some(&self.pin))?;
        publish::shape(dir)?;
        ensure(
            check.intact()
                && check.pin == self.pin
                && self.acceptance == recovery_acceptance(v, &self.pin)?,
        )?;
        dir.verify()?;
        Ok(check)
    }
    /// Revalidate the reviewed model and independent evidence at the
    /// exclusive rename that would establish the local pin.
    pub fn publish_adoption(
        &self,
        local: &Directory,
        vault: &Vault,
        dir: &Directory,
        evidence: &Directory,
        checked: &Check,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure(checked.intact() && checked.pin == self.pin && self.pin.vault == vault.id)?;
        local.remember_new_guarded(&self.pin, || {
            publish::shape(dir)?;
            let metadata = observations(dir)?;
            let tree = Tree::open(dir)?;
            ensure(stamp_digest(dir, &metadata, &tree)? == checked.snapshot)?;
            ensure(self.acceptance == recovery_acceptance(vault, &self.pin)?)?;
            tree.stable()?;
            ensure(observations(dir)? == metadata)?;
            dir.verify()?;
            vault.unchanged()?;
            self.recheck_files(evidence)?;
            authorize()
        })
    }
    fn restore_reader(
        &self,
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
    ) -> Result<Option<Pages>> {
        separate_evidence(evidence, dir, donors)?;
        ensure(
            check.pin == *self.reference.pin()
                && !check.replicas.contains(&Replica::Altered)
                && donors
                    .iter()
                    .all(|(_, c)| c.pin == check.pin && c.replicas == [Replica::Valid; 4]),
        )?;
        if let Some(file) = maybe(evidence.read("index.bin"))? {
            return Pages::new(file).map(Some);
        }
        for (folder, found) in
            std::iter::once((dir, check)).chain(donors.iter().map(|(d, c)| (d, c)))
        {
            for (valid, path) in found.report.index_valid.iter().zip([INDEX, COPY]) {
                if *valid {
                    return page(folder, path)?.ok_or(BAD).map(Some);
                }
            }
        }
        ensure(check.report.differing_files == 0 && check.report.lengths_changed == 0)?;
        Ok(None)
    }

    /// A source scan without an index only checked whole files. Prove that
    /// external hashes or donors actually suffice before requesting approval.
    pub fn preflight_restore(
        &self,
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
    ) -> Result<Vec<scan::WindowDeficit>> {
        let reader = self.restore_reader(evidence, dir, check, donors)?;
        let sources = donors
            .iter()
            .map(|(d, _)| Tree::open(d))
            .collect::<Result<Vec<_>>>()?;
        let deficits = coverage(&self.reference, dir, check, &sources, reader)?;
        check_standalone(dir, check)?;
        for (other, approved) in donors {
            check_standalone(other, approved)?;
        }
        self.recheck_files(evidence)?;
        Ok(deficits)
    }

    pub fn restore(
        &self,
        evidence: &Directory,
        dir: &Directory,
        donors: &[(Directory, Check)],
        dest: (RestoreLock<'_>, RestorePaths<'_>),
        check: &Check,
        plan_hash: &str,
    ) -> Result<scan::Rescue> {
        let (guard, paths) = dest;
        let parent = guard.parent;
        let job = guard.job;
        let marker = &guard.marker;
        ensure(
            plan_hash.len() == 64
                && plan_hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        )?;
        let name = paths.to.file_name().and_then(|s| s.to_str()).ok_or(BAD)?;
        let locations = || {
            paths.verify(parent, dir, evidence, donors)?;
            self.recheck_files(evidence)
        };
        locations()?;
        let folded = crate::paths::comparison_key(name);
        ensure(folded != *marker && folded != job.to_string())?;
        let unchanged = || -> Result<bool> {
            self.recheck_files(evidence)?;
            let current = Self::read(evidence)?;
            Ok(current.pin == self.pin
                && current.signature == self.signature
                && current.identity_sha256 == self.identity_sha256)
        };
        ensure(maybe(parent.child(name))?.is_none() && self.scan(dir)? == *check && unchanged()?)?;
        let mut unique = vec![dir.identity()];
        let mut snapshots = vec![];
        for (other, approved) in donors {
            ensure(!unique.contains(&other.identity()))?;
            unique.push(other.identity());
            let c = self.scan(other)?;
            ensure(&c == approved && c.replicas == [Replica::Valid; 4])?;
            snapshots.push(Tree::open(other)?);
        }
        let reader = self.restore_reader(evidence, dir, check, donors)?;
        let seal = seal_bytes(
            evidence,
            &self.key,
            &self.pin,
            [
                Replica::Valid,
                Replica::Valid,
                Replica::Absent,
                Replica::Absent,
            ],
        )?;
        locations()?;
        let space = self.restore_space(parent.available()?)?;
        ensure(space.unit() == paths.allocation_unit)?;
        guard.consume(plan_hash, || {
            locations()?;
            space.before_intent(parent)
        })?;
        let intent = parent.read(marker)?;
        let stamp = Stamp::read(&intent)?;
        let writes = space.writes();
        let active = || -> Result<()> {
            paths.destination(parent)?;
            writes.verify(parent)?;
            parent.require_private_data(marker)?;
            ensure(
                Stamp::read(&intent)? == stamp
                    && Stamp::read(&parent.read(marker)?)? == stamp
                    && limited(parent, marker, 64)?.as_deref() == Some(plan_hash.as_bytes()),
            )
        };
        active()?;
        let stage = parent.mkdir(&job.to_string())?;
        stage.mkdir("files")?;
        stage.mkdir("repair")?;
        let result = materialize(
            &self.reference,
            dir,
            &snapshots,
            reader,
            (&stage, &publish::Resume::default(), &|step| {
                writes.step(parent, step)
            }),
            seal,
            active,
        )?;
        let staged = self.scan(&stage)?;
        ensure(staged.intact() && self.scan(dir)? == *check && unchanged()?)?;
        for (other, approved) in donors {
            check_standalone(other, approved)?;
        }
        locations()?;
        check_output_tree(&stage, &staged, standalone_observation)?;
        locations()?;
        active()?;
        parent.promote(&job.to_string(), stage.identity(), parent, name)?;
        let saved = parent.child(name)?;
        ensure(saved.identity() == stage.identity() && self.scan(&saved)? == staged)?;
        check_output_tree(&saved, &staged, standalone_observation)?;
        saved.verify()?;
        locations()?;
        active()?;
        Ok(result)
    }
}
fn verify_export_parent(parent: &Directory, path: &std::path::Path) -> Result<()> {
    parent.require_local_write()?;
    parent.require_restore_location(path.file_name().and_then(|name| name.to_str()).ok_or(BAD)?)?;
    ensure(Directory::absolute(path.parent().ok_or(BAD)?)?.identity() == parent.identity())
}

// Recheck the named parent before each 8 MiB of a large export, even
// when a single index or untrusted suffix spans many write buffers.
fn export_progress<'a>(
    parent: &'a Directory,
    path: &'a std::path::Path,
) -> impl FnMut(u64) -> Result<()> + 'a {
    let mut remaining = 0;
    move |bytes| {
        if bytes > remaining {
            verify_export_parent(parent, path)?;
            remaining = 8 * 1024 * 1024;
        }
        remaining = remaining.checked_sub(bytes).ok_or(BAD)?;
        Ok(())
    }
}

#[test]
fn export_rechecks_ancestors_when_a_single_member_crosses_the_limit() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(Uuid::now_v7().to_string());
    std::fs::create_dir(&root)?;
    let parent = Directory::absolute(&root)?.mkdir("parent")?;
    let path = root.join("parent/export");
    let mut progress = export_progress(&parent, &path);
    progress(8 * 1024 * 1024)?;
    std::fs::create_dir(root.join(".reliquary"))?;
    assert!(progress(1).is_err());
    assert!(parent.entries()?.is_empty());
    std::fs::remove_dir_all(root)?;
    Ok(())
}

mod evidence;
pub use evidence::EvidenceExport;

fn stamp_digest(dir: &Directory, meta: &[Option<Stamp>], tree: &Tree<'_>) -> Result<String> {
    let obj = dir.identity();
    Ok(records::digest(
        &serde_json::to_vec(&(obj.device, obj.inode, meta, &tree.files)).map_err(|_| BAD)?,
    ))
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageRecord {
    #[serde(default)]
    operation: Option<Uuid>,
    v: u8,
    record: String,
    pub time: i64,
    pub damaged_blocks: u64,
    pub damaged_recovery: u64,
    pub lengths_changed: u64,
    pub differing_files: u64,
    pub metadata_changed: bool,
    pub extra: bool,
    pub recovery_length_changed: bool,
}

pub struct History {
    snapshot: Option<String>,
    pub unresolved_fault: bool,
    pub last_full: Option<i64>,
    pub last_fault: Option<DamageRecord>,
    pub incomplete_scan: bool,
}

fn fault_history(local: &Directory, pin: &Pin) -> Result<Option<(DamageRecord, String)>> {
    let name = format!("{}-{}.fault", pin.vault, pin.model);
    let Some(raw) = limited(local, &name, 4096)? else {
        return Ok(None);
    };
    let record: DamageRecord =
        serde_json::from_value(records::parse(&raw).map_err(|_| BAD)?).map_err(|_| BAD)?;
    ensure(record.v == 1 && record.record == pin.record)?;
    Ok(Some((record, records::digest(&raw))))
}

/// Only use the private pin and its matching local records. No drive access.
pub fn check_history(local: &Directory, pin: &Pin) -> Result<History> {
    local.require_local_write()?;
    let stem = format!("{}-{}", pin.vault, pin.model);
    let pass = limited(local, &pass_name(pin), 4096)?
        .map(|raw| records::parse(&raw).map_err(|_| BAD))
        .transpose()?;
    let last_full = pass
        .as_ref()
        .map(|data| {
            ensure(
                data.get("v") == Some(&json!(1)) && data.get("record") == Some(&json!(pin.record)),
            )?;
            data.get("time").and_then(|x| x.as_i64()).ok_or(BAD)
        })
        .transpose()?;
    let snapshot = pass
        .as_ref()
        .and_then(|v| v.get("snapshot")?.as_str())
        .map(str::to_owned);
    ensure(pass.is_none() || snapshot.as_deref().is_some_and(|s| records::hex(s, 64)))?;
    let fault = fault_history(local, pin)?;
    // Bind new passes to the exact fault they supersede. Older timestamps
    // have second precision and cannot order a fault and pass on a tie.
    let unresolved_fault = match pass.as_ref().and_then(|v| v.get("fault_sha256")) {
        Some(expected) => expected != &json!(fault.as_ref().map(|(_, digest)| digest)),
        None => fault
            .as_ref()
            .is_some_and(|(f, _)| last_full.is_none_or(|t| f.time <= 0 || f.time >= t)),
    };
    let incomplete_scan =
        limited(local, &format!("{stem}.scan"), 4096)?.is_some_and(|data| data != b"done");
    Ok(History {
        last_full,
        last_fault: fault.map(|(record, _)| record),
        incomplete_scan,
        unresolved_fault,
        snapshot,
    })
}

fn pass_name(pin: &Pin) -> String {
    format!("{}-{}.pass", pin.vault, pin.model)
}
impl Check {
    fn record_pass(&self, local: &Directory) -> Result<()> {
        ensure(self.intact())?;
        let fault_sha256 = fault_history(local, &self.pin)?.map(|(_, digest)| digest);
        let data = json!({"v":1,"fault_sha256":fault_sha256,"record":self.pin.record,"snapshot":self.snapshot,"time":jiff::Timestamp::now().as_second()});
        local.record_pass(&pass_name(&self.pin), data.to_string().as_bytes())
    }
}
pub struct Quick {
    pub unresolved_fault: bool,
    pub incomplete_scan: bool,
    pub complete: bool,
    pub unchanged: Option<bool>,
    pub last_full: Option<i64>,
}
pub fn quick(
    v: &Vault,
    local: Option<&Directory>,
    dir: &Directory,
    expected: Uuid,
) -> Result<Quick> {
    v.unchanged()?;
    let meta = observations(dir)?;
    let pin = local.map(|l| l.pin(v.id, expected)).transpose()?.flatten();
    let (reference, replicas) = auth(v, dir, pin.as_ref())?;
    ensure(reference.pin().model == expected)?;
    let tree = Tree::open(dir)?;
    let snapshot = stamp_digest(dir, &meta, &tree)?;
    let complete = crate::reader::quick_complete(dir, &meta, &reference, replicas, &tree)?;
    let mut result = Quick {
        unresolved_fault: false,
        incomplete_scan: false,
        complete,
        unchanged: None,
        last_full: None,
    };
    if let Some(local) = local {
        if let Some(pin) = pin {
            let history = check_history(local, &pin)?;
            result.last_full = history.last_full;
            result.incomplete_scan = history.incomplete_scan;
            result.unresolved_fault = history.unresolved_fault;
            result.unchanged = history.snapshot.map(|previous| previous == snapshot);
        } else {
            let name = format!("{}-{}.scan", v.id, expected);
            result.incomplete_scan =
                limited(local, &name, 4096)?.is_some_and(|data| data != b"done");
        }
        if (result.incomplete_scan || result.unresolved_fault) && result.unchanged == Some(true) {
            result.unchanged = None;
        }
    }
    tree.stable()?;
    ensure(meta == observations(dir)?)?;
    v.unchanged()?;
    Ok(result)
}

/// Inspect only the approved location. Derive destination identity from a
/// pinned source and verify the destination's per-record acceptance.
pub fn replica_status(
    dst: &Vault,
    local: &Directory,
    source: &Check,
    source_key: &str,
    (group, leaf): (&str, &str),
) -> Result<Option<(Check, bool)>> {
    ensure(
        source.report.identity_confirmed
            && source.pin.vault != dst.id
            && dst.public_key == source_key,
    )?;
    let Some(parent) = maybe(dst.models.child(group))? else {
        return Ok(None);
    };
    let Some(dir) = maybe(parent.child(leaf))? else {
        return Ok(None);
    };
    let pin = Pin {
        vault: dst.id,
        ..source.pin.clone()
    };
    let known = local.pin(dst.id, pin.model)?;
    ensure(known.as_ref().is_none_or(|p| p == &pin))?;
    let acceptance =
        limited(&dst.state, &format!("{}.acceptance.json", pin.model), 4096)?.ok_or(BAD)?;
    records::verify_acceptance(&acceptance, &pin, source_key, &dst.public_key).map_err(|_| BAD)?;
    let check = examine(dst, &dir, Some(&pin))?;
    ensure(check.pin == pin && (known.is_some() || check.intact()))?;
    Ok(Some((check, known.is_none())))
}

pub fn refresh_replica(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    source: (&Check, &str),
    location: (&str, &str),
    approved: &(Check, bool),
) -> Result<()> {
    let dst = tx.vault();
    dst.control.controlled()?;
    tx.verify()?;
    let current = replica_status(dst, local, source.0, source.1, location)?.ok_or(BAD)?;
    ensure(current == *approved)?;
    let dir = dst.models.child(location.0)?.child(location.1)?;
    dir.belongs_to(&dst.models)?;
    tx.verify()?;
    let target = publish::Target {
        vault: dst,
        local,
        tx,
        action: "copy",
        leaf: location.1,
        slot: publish::slot(dst, ("copy", location.0, location.1, &current.0.pin))?,
    };
    if let Some(state) = target.pending()? {
        ensure(current.0.intact() && state.pin == current.0.pin)?;
        return target.finish(&dst.models.child(location.0)?, &state, None);
    }
    if current.1 {
        ensure(current.0.intact())?;
        tx.verify()?;
        local.remember_new_guarded(&current.0.pin, || {
            check_output_tree(&dir, &current.0, stamp_digest)?;
            tx.verify()
        })?;
    }
    repair_locked(tx, local, &dir, &current.0, Uuid::now_v7())?;
    Ok(())
}

#[test]
fn disposal_keeps_the_full_payload_allowance() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let name = format!("rlq-disposal-{}", Uuid::now_v7());
    let dir = Directory::absolute(&temp)?.mkdir(&name)?;
    let result = (|| -> Result<()> {
        let payload = dir.mkdir("files")?;
        let repair = dir.mkdir("repair")?;
        dir.put_new("README.txt", archive_text()?.as_bytes())?;
        for path in ["SHA256SUMS", "model.json", "model.json.sig"] {
            dir.put_new(path, b"fixture")?;
        }
        for path in [
            "model.json.copy",
            "model.json.sig.copy",
            "index.bin",
            "index.copy.bin",
            "recovery.bin",
        ] {
            repair.put_new(path, b"fixture")?;
        }
        payload.put_new("last", b"fixture")?;
        // Simulate a walk that has already collected every payload except
        // the final file. The last file and all nine control files are real.
        let stamp = Stamp::read(&payload.read("last")?)?;
        let mut files: BTreeMap<_, _> =
            (0..65_535).map(|i| (format!("files/{i}"), stamp)).collect();
        publish::disposal_files(&dir, &mut files)?;
        assert_eq!(files.len(), 65_536 + 9);
        assert_eq!(files.get("files/last"), Some(&stamp));
        assert!(files.contains_key("repair/recovery.bin"));
        assert!(files.contains_key("SHA256SUMS"));
        files.retain(|name, _| name.starts_with("files/") && name != "files/last");
        assert_eq!(files.len(), 65_535);
        payload.put_new("overflow", b"fixture")?;
        assert_eq!(publish::disposal_files(&dir, &mut files), Err(BAD));
        repair.put_new("unreviewed", b"fixture")?;
        assert_eq!(
            publish::disposal_files(&dir, &mut BTreeMap::new()),
            Err(BAD)
        );
        Ok(())
    })();
    std::fs::remove_dir_all(temp.join(name))?;
    result
}

/// Locate one authenticated archive below models or this vault's trash.
/// Callers must bind the observation and model to the permanent approval.
pub struct Disposal {
    pub check: Check,
    pub bytes: u64,
    files: BTreeMap<String, Stamp>,
    dir: Directory,
    group: Option<String>,
    leaf: String,
}
impl Disposal {
    pub fn identity(&self) -> crate::fsx::Object {
        self.dir.identity()
    }
    pub fn trash_leaf(&self) -> Option<String> {
        self.group.is_none().then(|| self.leaf.clone())
    }
    pub fn inspect(v: &Vault, local: &Directory, group: Option<&str>, leaf: &str) -> Result<Self> {
        let dir = match group {
            Some(g) => v.models.child(g)?.child(leaf)?,
            None => v.trash.child(leaf)?,
        };
        let check = inspect(v, local, &dir)?;
        ensure(check.intact())?;
        let mut files = BTreeMap::new();
        publish::disposal_files(&dir, &mut files)?;
        dir.checked_tree(&files)?;
        let bytes = files
            .values()
            .try_fold(0u64, |n, s| n.checked_add(s.len).ok_or(BAD))?;
        Ok(Self {
            check,
            bytes,
            files,
            dir,
            group: group.map(String::from),
            leaf: leaf.into(),
        })
    }

    pub fn apply(
        self,
        v: &Vault,
        local: &Directory,
        tx: &crate::layout::Transaction<'_>,
        job: Uuid,
        staged: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        tx.verify()?;
        ensure(self.check.pin.vault == v.id && inspect(v, local, &self.dir)? == self.check)?;
        let group;
        let parent = if let Some(name) = self.group {
            group = v.models.child(&name)?;
            &group
        } else {
            &v.trash
        };
        parent.controlled()?;
        v.staging.controlled()?;
        self.dir.checked_tree(&self.files)?;
        let name = format!("delete-{job}-{}", self.check.pin.model);
        let verify = || {
            tx.verify()?;
            ensure(local.pin(v.id, self.check.pin.model)?.as_ref() == Some(&self.check.pin))
        };
        verify()?;
        parent.promote(&self.leaf, self.dir.identity(), &v.staging, &name)?;
        let moved = v.staging.child(&name)?;
        ensure(
            moved.identity() == self.dir.identity() && inspect(v, local, &moved)? == self.check,
        )?;
        // Catalogue retirement must be durable before the first unlink.
        verify()?;
        staged()?;
        verify()?;
        moved.unlink_checked(&self.files, verify)
    }
}

#[test]
fn device_errors_survive_inspection_and_repair() {
    use crate::fsx::StorageIssue;
    use rustix::io::Errno;
    for (errno, expected) in [
        (Errno::IO, Some(StorageIssue::DeviceIo)),
        (Errno::NODEV, Some(StorageIssue::DeviceUnavailable)),
        (Errno::NXIO, Some(StorageIssue::DeviceUnavailable)),
        (Errno::ACCESS, Some(StorageIssue::Permission)),
        (Errno::ROFS, Some(StorageIssue::ReadOnly)),
        (Errno::NOENT, None),
    ] {
        let original = Failure::from(errno);
        let snapshot = scan::Error::from(original);
        let repair = scan::decoder_error(snapshot);
        for error in [repair, rlq_repair::Error::from(io::Error::from(errno))] {
            let recovered = Failure::from(scan::Error::from(error));
            assert_eq!(recovered.0, original.0);
            assert_eq!(recovered.storage_issue(), expected);
        }
    }
    assert_eq!(Failure::io(io::ErrorKind::Other).storage_issue(), None);
}

#[test]
fn provider_selection_detects_new_files_and_changed_objects() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let name = format!("rlq-selection-{}", Uuid::now_v7());
    let source = Directory::absolute(&temp)?.mkdir(&name)?;
    source.put_new("model", b"fixture")?;
    let select = |kind| {
        Inventory::selected(
            &source,
            kind,
            BTreeMap::from([("model".into(), "model".into())]),
        )
    };
    let folder = select("lmstudio")?;
    let object = select("ollama")?;
    folder.verify_source(&source)?;
    source.put_new("shard", b"new")?;
    assert!(folder.refresh(&source).is_err());
    object.verify_source(&source)?;
    std::fs::write(temp.join(&name).join("model"), b"changed object")?;
    assert!(object.verify_source(&source).is_err());
    std::fs::remove_dir_all(temp.join(name))?;
    Ok(())
}

#[test]
fn staged_suffix_remains_bound_to_the_complete_object() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let name = format!("rlq-suffix-{}", Uuid::now_v7());
    let source = Directory::absolute(&temp)?.mkdir(&name)?;
    source.put_new("data.part", b"model-tail")?;
    let mapping = BTreeMap::from([("weights.bin".into(), "data.part".into())]);
    let select = |kind, len| {
        Inventory::downloaded(
            &source,
            kind,
            mapping.clone(),
            &BTreeMap::from([("weights.bin".into(), len)]),
        )
    };
    assert!(select("ollama", 5).is_err());
    assert!(select("web", 11).is_err());
    let web = select("web", 5)?;
    assert_eq!(web.total()?, 5);
    assert_eq!(web.refresh(&source)?, web);
    assert_eq!(
        hex_digest(web.files.get("weights.bin").ok_or(BAD)?.1),
        records::digest(b"model")
    );
    let entire = Inventory::selected(&source, "web", mapping.clone())?;
    assert_eq!(entire.total()?, 10);
    assert_eq!(select("web", 10)?, entire);
    std::fs::write(temp.join(&name).join("data.part"), b"model-other")?;
    assert!(web.refresh(&source).is_err());
    std::fs::remove_dir_all(temp.join(name))?;
    Ok(())
}

#[test]
fn folder_chat_selection_is_explicit_complete_and_bound_to_rescans() -> Result<()> {
    fn gguf(tokenizer: &str, template: &str) -> Vec<u8> {
        fn field(out: &mut Vec<u8>, text: &str) {
            out.extend((text.len() as u64).to_le_bytes());
            out.extend(text.as_bytes());
        }
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        bytes.extend(2u64.to_le_bytes());
        for (key, value) in [
            ("tokenizer.ggml.model", tokenizer),
            ("tokenizer.chat_template", template),
        ] {
            field(&mut bytes, key);
            bytes.extend(8u32.to_le_bytes());
            field(&mut bytes, value);
        }
        field(&mut bytes, "x");
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.resize(bytes.len().next_multiple_of(32) + 4, 0);
        bytes
    }
    let temp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&temp)?.mkdir(&name)?;
    let source = root.mkdir("source")?;
    let model = gguf("llama", "{{ untrusted }}");
    source.put_new("model.gguf", &model)?;
    source.put_new("README.md", b"keep")?;
    let plain = Inventory::scan(&source)?;
    let chat = Inventory::scan_chat(&source)?;
    assert_eq!(plain.files, chat.files);
    assert_eq!(chat.files.len(), 2);
    assert_eq!(chat.kind, "folder");
    assert!(
        serde_json::to_value(&plain)
            .map_err(|_| BAD)?
            .get("folder_chat")
            .is_none()
    );
    assert_eq!(
        serde_json::to_value(&chat)
            .map_err(|_| BAD)?
            .get("folder_chat"),
        Some(&json!(true))
    );
    let (_, content, label, leaves) = archive_locations(&plain, "sample")?;
    let (_, same, ready, other) = archive_locations(&chat, "sample")?;
    assert_eq!(content, same);
    assert_eq!((label, ready), ("original", "gguf"));
    assert!(leaves.iter().all(|leaf| !other.contains(leaf)));
    assert_eq!(chat.refresh(&source)?, chat);
    source.put_new("another.gguf", &model)?;
    assert!(chat.refresh(&source).is_err());
    assert!(chat.verify_source(&source).is_err());
    for (folder, bytes) in [
        ("no-template", gguf("llama", "")),
        ("no-tokenizer", gguf("", "template")),
        ("spaces", gguf("llama", " \n\t")),
        ("blank", gguf("  ", "template")),
        ("embedded-nul", gguf("llama", "a\0b")),
    ] {
        let dir = root.mkdir(folder)?;
        dir.put_new("model.gguf", &bytes)?;
        dir.put_new("tokenizer_config.json", br#"{"chat_template":"external"}"#)?;
        assert_eq!(
            Inventory::scan_chat(&dir),
            Err(Failure::io(io::ErrorKind::InvalidInput))
        );
        Inventory::scan(&dir)?;
    }
    std::fs::remove_dir_all(temp.join(name))?;
    Ok(())
}
