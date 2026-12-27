//! Native disk operations for exclusively controlled local directories.
use crate::{
    fsx::{Directory, Failure, Phase, Stamp},
    inspect::{self as scan, Assessment, Reference, Replica, Snapshot},
    layout::Vault,
    records::{self, Pin, hex_digest},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::FileExt,
};
use uuid::Uuid;
pub mod assets;
mod chat;
pub use chat::ChatInputs;
mod generation_copy;
pub use generation_copy::{
    GenerationBinding, GenerationCopy, GenerationEvidence, MeasuredRun, ModelTrust, generations,
};
mod rate;
mod tails;
pub use rate::{RunReads, SAMPLE_BYTES, inspect_run};
pub use tails::Tails;
mod runtime_removal;
pub use runtime_removal::{ModelCleanup, RuntimeCleanup, RuntimeRemoval};
mod publish;
pub use publish::{DownloadHint, unfinished};
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(BAD) }
}
impl From<scan::Error> for Failure {
    fn from(e: scan::Error) -> Self {
        match e {
            scan::Error::Io(k) => Failure::io(k),
            scan::Error::Os(n) => io::Error::from_raw_os_error(n).into(),
            scan::Error::Cancelled => Failure::io(io::ErrorKind::Interrupted),
            _ => BAD,
        }
    }
}
impl From<Failure> for scan::Error {
    fn from(e: Failure) -> Self {
        e.2.map_or(Self::Io(e.0), Self::Os)
    }
}
fn maybe<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(None),
        Err(e) => Err(e),
    }
}
fn limited(dir: &Directory, path: &str, max: u64) -> Result<Option<Vec<u8>>> {
    let Some(f) = maybe(dir.read_path(path))? else {
        return Ok(None);
    };
    let stamp = Stamp::read(&f)?;
    ensure(stamp.len <= max)?;
    let mut v = Vec::new();
    (&f).take(max + 1).read_to_end(&mut v)?;
    ensure(stamp == Stamp::read(&f)? && v.len() as u64 == stamp.len)?;
    Ok(Some(v))
}
/// Digest exactly the observed bytes through the handle used for parsing.
pub fn checked_digest(file: File, stamp: Stamp) -> Result<String> {
    Ok(hex_digest(digest_prefix(file, stamp, stamp.len)?))
}

fn digest_prefix(mut file: File, stamp: Stamp, mut remaining: u64) -> Result<[u8; 32]> {
    ensure(remaining <= stamp.len)?;
    ensure(Stamp::read(&file)? == stamp)?;
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    while remaining > 0 {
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
fn walk(
    dir: &Directory,
    prefix: &str,
    out: &mut BTreeMap<String, Stamp>,
    remaining: usize,
) -> Result<()> {
    let next = remaining.checked_sub(1).ok_or(BAD)?;
    for (name, folder) in dir.entries()? {
        let path = format!("{prefix}{name}");
        ensure(path.len() <= 4096 && out.len() < 65536)?;
        if folder {
            walk(&dir.child(&name)?, &format!("{path}/"), out, next)?;
        } else {
            ensure(out.insert(path, Stamp::read(&dir.read(&name)?)?).is_none())?;
        }
    }
    Ok(())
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
            files,
            oversized: BTreeMap::new(),
            cache: None,
            kind: "folder".into(),
            mapping: BTreeMap::new(),
            origin: None,
        })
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
    fn verify_source(&self, source: &Directory) -> Result<()> {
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
        if self.mapping.is_empty() {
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

struct Tree<'a> {
    dir: &'a Directory,
    files: BTreeMap<String, Stamp>,
    current: RefCell<Option<(String, File)>>,
}
impl<'a> Tree<'a> {
    fn open(dir: &'a Directory) -> Result<Self> {
        let mut files = BTreeMap::new();
        if let Some(payload) = maybe(dir.child("files"))? {
            walk(&payload, "files/", &mut files, crate::paths::PAYLOAD_DEPTH)?;
        }
        if let Some(f) = maybe(dir.read_path(scan::RECOVERY))? {
            files.insert(scan::RECOVERY.to_owned(), Stamp::read(&f)?);
        }
        Ok(Self {
            dir,
            files,
            current: RefCell::new(None),
        })
    }
    fn stable(&self) -> Result<()> {
        ensure(self.files == Self::open(self.dir)?.files)
    }
}
impl Snapshot for Tree<'_> {
    fn payload_names(&self) -> std::result::Result<BTreeSet<String>, scan::Error> {
        Ok(self
            .files
            .keys()
            .filter(|p| p.starts_with("files/"))
            .cloned()
            .collect())
    }
    fn length(&self, p: &str) -> std::result::Result<Option<u64>, scan::Error> {
        Ok(self.files.get(p).map(|s| s.len))
    }
    fn read_exact(
        &self,
        p: &str,
        offset: u64,
        out: &mut [u8],
    ) -> std::result::Result<(), scan::Error> {
        #[cfg(test)]
        if offset == 4096 * rlq_repair::BLOCK as u64 && p == "files/model.bin" {
            // In the single-file encoder fixture, the first window's last
            // recovery shard has been written. No next-window input was read.
            publish::crash("save", "first-window");
        }
        let mut current = self.current.try_borrow_mut().map_err(|_| BAD)?;
        if current.as_ref().is_none_or(|(path, _)| path != p) {
            *current = Some((p.into(), self.dir.read_path(p)?));
        }
        let (_, file) = current.as_ref().ok_or(BAD)?;
        let stamp = self.files.get(p).ok_or(BAD)?;
        ensure(*stamp == Stamp::read(file)?)?;
        file.read_exact_at(out, offset).map_err(Failure::from)?;
        ensure(*stamp == Stamp::read(file)?)?;
        Ok(())
    }
}

// Cache a fingerprint for each page read during signed index validation.
// Subsequent seeks cannot substitute a different page after authentication.
struct Pages {
    file: File,
    stamp: Stamp,
    pos: u64,
    page: Option<u64>,
    buf: Vec<u8>,
    hashes: BTreeMap<u64, blake3::Hash>,
}
impl Pages {
    fn new(file: File) -> Result<Self> {
        Ok(Self {
            stamp: Stamp::read(&file)?,
            file,
            pos: 0,
            page: None,
            buf: Vec::new(),
            hashes: BTreeMap::new(),
        })
    }
}
impl Seek for Pages {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.stamp.len.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
impl Read for Pages {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        const SIZE: u64 = 262144;
        if self.pos >= self.stamp.len || out.is_empty() {
            return Ok(0);
        }
        let start = self.pos / SIZE * SIZE;
        if self.page != Some(start) {
            let current = Stamp::read(&self.file).map_err(|e| {
                e.2.map_or_else(|| io::Error::from(e.0), io::Error::from_raw_os_error)
            })?;
            if current != self.stamp {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.buf
                .resize((self.stamp.len - start).min(SIZE) as usize, 0);
            self.file.read_exact_at(&mut self.buf, start)?;
            let hash = blake3::hash(&self.buf);
            if self.hashes.len() >= 262144 && !self.hashes.contains_key(&start) {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            if *self.hashes.entry(start).or_insert(hash) != hash {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.page = Some(start);
        }
        let mut part = self
            .buf
            .get((self.pos - start) as usize..)
            .ok_or(io::ErrorKind::InvalidData)?;
        let n = part.read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}
const INDEX: &str = "repair/index.bin";
const COPY: &str = "repair/index.copy.bin";
fn page(dir: &Directory, path: &str) -> Result<Option<Pages>> {
    maybe(dir.read_path(path))?.map(Pages::new).transpose()
}
#[derive(Debug, PartialEq, Eq)]
pub struct Check {
    pub report: Assessment,
    pub replicas: [Replica; 4],
    pub pin: Pin,
    pub observation: String,
    snapshot: String,
    sums_absent: bool,
}
impl Check {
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
    pub fn intact(&self) -> bool {
        self.report.identity_confirmed && self.integrity_matches()
    }
    /// Checks the signed contents only. This predicate grants no authority.
    pub fn integrity_matches(&self) -> bool {
        self.replicas == [Replica::Valid; 4]
            && self.report
                == Assessment {
                    identity_confirmed: self.report.identity_confirmed,
                    index_valid: [true, true],
                    sums_match: true,
                    windows: self.report.windows,
                    ..Assessment::default()
                }
    }
}
fn auth(vault: &Vault, dir: &Directory, known: Option<&Pin>) -> Result<(Reference, [Replica; 4])> {
    let a = limited(dir, "model.json", 16 << 20)?;
    let b = limited(dir, "repair/model.json.copy", 16 << 20)?;
    let sig = limited(dir, "model.json.sig", 1024)?;
    let copy = limited(dir, "repair/model.json.sig.copy", 1024)?;
    let evidence = scan::Evidence {
        record: a.as_deref(),
        record_copy: b.as_deref(),
        signature: sig.as_deref().map(|s| std::str::from_utf8(s).unwrap_or("")),
        signature_copy: copy
            .as_deref()
            .map(|s| std::str::from_utf8(s).unwrap_or("")),
    };
    Ok(evidence.diagnose(vault.id, &vault.public_key, known)?)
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
fn observations(dir: &Directory) -> Result<Vec<Option<Stamp>>> {
    [
        INDEX,
        COPY,
        "model.json",
        "model.json.sig",
        "repair/model.json.copy",
        "repair/model.json.sig.copy",
        "SHA256SUMS",
        "README.txt",
    ]
    .iter()
    .map(|n| {
        maybe(dir.read_path(n))?
            .as_ref()
            .map(Stamp::read)
            .transpose()
    })
    .collect()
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
        .map_err(|_| BAD)?;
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

pub fn protection(lengths: &[u64]) -> Result<(u64, u64)> {
    let layout = rlq_repair::Layout::new(lengths).map_err(|_| BAD)?;
    Ok((layout.recovery_bytes(), layout.index_bytes() * 2))
}
fn archive_cost<'a>(
    sizes: &[u64],
    mut paths: impl Iterator<Item = &'a str>,
    unit: u64,
    available: u64,
) -> Result<u64> {
    let layout = rlq_repair::Layout::new(sizes).map_err(|_| BAD)?;
    let metadata = paths
        .try_fold(1u64 << 16, |a, path| {
            a.checked_add(2048 + 4 * path.len() as u64)
        })
        .and_then(|n| n.checked_mul(4))
        .ok_or(BAD)?;
    crate::fsx::space(
        sizes
            .iter()
            .copied()
            .chain([layout.index_bytes(); 3])
            .chain([layout.recovery_bytes(), metadata]),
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
    let (mut low, mut high) = (0, limit.min(free.saturating_sub(2 << 30)));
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
    let bytes = peak(low)?;
    let (recovery, indices) = protection(&sizes)?;
    Ok((low, recovery.checked_add(indices).ok_or(BAD)?, bytes))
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
    ensure(crate::paths::slug(name) == name && &plan.refresh(source)? == plan)?;
    vault.root.controlled()?;
    vault.staging.controlled()?;
    vault.models.controlled()?;
    let signer = local.identity_key(false)?;
    ensure(signer.public_key() == vault.public_key)?;
    let (unit, free) = vault.staging.available()?;
    cost(plan, unit, free)?;
    let tx = vault.writer(host)?;
    let mut sums = String::new();
    for (path, (_, hash)) in &plan.files {
        sums.push_str(&format!("{}  files/{path}\n", hex_digest(*hash)));
    }
    let content = records::digest(sums.as_bytes());
    let variant = plan
        .origin
        .as_ref()
        .map_or("original", |o| o.variant.as_str());
    let version = plan
        .origin
        .as_ref()
        .map_or(content.as_str(), |o| o.revision.as_str());
    let candidates = crate::paths::locations(name, None, version, variant, &content).ok_or(BAD)?;
    let mut available = None;
    let parent = maybe(vault.models.child(name))?;
    let inventory = records::digest(&serde_json::to_vec(plan).map_err(|_| BAD)?);
    let target = |leaf| -> Result<publish::Target<'_>> {
        Ok(publish::Target {
            vault,
            local,
            tx: &tx,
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
            publication.finish(parent.as_ref().ok_or(BAD)?, &state, true)?;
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
        if doc.pointer("/source/kind") != Some(&json!(plan.kind)) {
            continue;
        }
        if let Some(origin) = &plan.origin
            && (doc.pointer("/source/repo") != Some(&json!(origin.repo))
                || doc.pointer("/source/revision") != Some(&json!(origin.revision))
                || doc.pointer("/variant/label") != Some(&json!(variant)))
        {
            continue;
        }
        transfer(TransferStep::Publish)?;
        plan.verify_source(source)?;
        return Ok(Sealed {
            created: false,
            leaf: leaf.into(),
            pin: check.pin,
        });
    }
    let leaf = available.ok_or(Failure::io(io::ErrorKind::AlreadyExists))?;
    let expected_files = plan
        .files
        .iter()
        .map(|(name, (stamp, hash))| (format!("files/{name}"), (stamp.len, hex_digest(*hash))))
        .collect();
    let publish::Work {
        job,
        stage,
        verified,
    } = target(leaf)?.work(&expected_files)?;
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
        if !verified.contains(&full) {
            payload.copy_payload(path, f, physical, stamp.len, &hex, |n| {
                transfer(TransferStep::Payload(n))
            })?;
            #[cfg(test)]
            publish::crash("save", "file");
        }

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
    let mut parity = repair.fresh("recovery.bin")?;
    let mut index = repair.fresh("index.bin")?;
    let tree = Tree::open(&stage)?;
    let seal = scan::protect(
        &tree,
        &expected,
        &mut parity,
        &mut index,
        &mut vault.staging.scratch()?,
    )?;
    repair.finish("recovery.bin", parity)?;
    #[cfg(test)]
    publish::crash("save", "recovery");
    repair.finish("index.bin", index)?;
    #[cfg(test)]
    publish::crash("save", "index");
    let index_hash = hex_digest(seal.index_hash);
    repair.copy_verified("index.copy.bin", repair.read("index.bin")?, &index_hash)?;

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
    "content_id":content,"made_by":"Reliquary-ai 0.1.0"
    });
    let raw = serde_json::to_vec(&record).map_err(|_| BAD)?;
    let signature = signer.sign(&raw).map_err(|_| BAD)?;
    for (dir, record_name, sig_name) in [
        (&stage, "model.json", "model.json.sig"),
        (&repair, "model.json.copy", "model.json.sig.copy"),
    ] {
        dir.put_new(record_name, &raw)?;
        dir.put_new(sig_name, signature.as_bytes())?;
    }
    stage.put_new("SHA256SUMS", sums.as_bytes())?;
    let text = archive_text()?;
    stage.put_new("README.txt", text.as_bytes())?;
    ensure(limited(&stage, "README.txt", 65536)?.as_deref() == Some(text.as_bytes()))?;
    let pin = records::authenticate(
        vault.id,
        &records::public(&vault.public_key).map_err(|_| BAD)?,
        &raw,
        &signature,
    )
    .map_err(|_| BAD)?;
    ensure(examine(vault, &stage, Some(&pin))?.intact())?;
    ensure(plan.refresh(source)? == *plan)?;
    let destination = match maybe(vault.models.child(name))? {
        Some(d) => d,
        None => vault.models.mkdir(name)?,
    };
    destination.controlled()?;
    target(leaf)?.publish(&destination, &stage, job, &pin)?;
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
    repair_locked(vault, local, dir, approved, &tx)
}
fn repair_locked(
    vault: &Vault,
    local: &Directory,
    dir: &Directory,
    approved: &Check,
    tx: &crate::layout::Transaction<'_>,
) -> Result<Check> {
    // There is no immutable filesystem snapshot on this path. An interrupted
    // scan is evidence of progress only, never authority to skip earlier bytes.
    let job = Uuid::now_v7();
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
    if current.intact() {
        current.record_pass(local)?;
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
                repair.swap_verified(path, file.try_clone()?, stamp, expected)?;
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
        dir.swap_verified("SHA256SUMS", staged, previous_sums, &current.pin.content)?;
    }
    let after = inspect(vault, local, dir)?;
    after.record_pass(local)?;
    local.scan_progress(&progress_name, b"done")?;
    tx.repair_event(job, Phase::Completed, current.pin.model)?;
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
        dst,
        (local, host),
        (approved, None, None),
        (group, leaf),
        &|_| Ok(()),
    )
}
pub fn replicate_tracked(
    (src, dir): Origin<'_>,
    donors: &[Origin<'_>],
    dst: &Vault,
    (local, host): (&Directory, Uuid),
    (approved, history, binding): (&Check, Option<&GenerationCopy>, Option<&str>),
    (group, leaf): (&str, &str),
    transfer: Transfer<'_>,
) -> Result<scan::Rescue> {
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
    let key = local.identity_key(false)?;
    ensure(key.public_key() == dst.public_key)?;
    let (reference, status) = auth(src, dir, Some(&approved.pin))?;
    ensure(status == approved.replicas)?;
    let seal = seal_bytes(dir, &src.public_key, &approved.pin, status)?;
    let inputs = replica_inputs(&reference, dir, approved, donors, local)?;
    ensure(binding.is_none_or(|expected| expected == inputs.binding))?;
    let pin = Pin {
        vault: dst.id,
        ..approved.pin.clone()
    };
    let acceptance = key.acceptance(&pin, &src.public_key).map_err(|_| BAD)?;
    let copy_history = || -> Result<()> {
        if let Some(history) = history {
            history.install(src, dst, local, &approved.pin)?;
        }
        Ok(())
    };
    let name = format!("{}.acceptance.json", pin.model);
    for place in [&dst.root, &dst.staging, &dst.models, &dst.state] {
        place.controlled()?;
    }
    let tx = dst.writer(host)?;
    let publication = publish::Target {
        vault: dst,
        local,
        tx: &tx,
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
        publication.finish(&dst.models.child(group)?, &state, true)?;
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
    let mut expected_files = BTreeMap::new();
    for f in reference
        .manifest()
        .data
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or(BAD)?
    {
        let path = f.get("path").and_then(|v| v.as_str()).ok_or(BAD)?;
        let size = f.get("size").and_then(|v| v.as_u64()).ok_or(BAD)?;
        let hash = f.get("sha256").and_then(|v| v.as_str()).ok_or(BAD)?;
        ensure(
            expected_files
                .insert(path.to_owned(), (size, hash.to_owned()))
                .is_none(),
        )?;
    }
    let publish::Work {
        job,
        stage,
        verified,
    } = publication.work(&expected_files)?;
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
    ensure(examine(dst, &stage, Some(&pin))?.intact() && &inspect(src, local, dir)? == approved)?;
    let dest = match dest {
        Some(g) => g,
        None => dst.models.mkdir(group)?,
    };
    dest.controlled()?;
    if maybe(dst.state.read(&name))?.is_none() {
        dst.state.put_new(&name, &acceptance)?;
    }
    ensure(limited(&dst.state, &name, 4096)?.as_ref() == Some(&acceptance))?;
    tx.verify()?;
    copy_history()?;
    publication.publish(&dest, &stage, job, &pin)?;
    Ok(result)
}

fn materialize(
    reference: &Reference,
    dir: &Directory,
    sources: &[Tree<'_>],
    reader: Option<Pages>,
    (stage, verified, transfer): (&Directory, &BTreeSet<String>, Transfer<'_>),
    seal: SealBytes,
    verify: impl Fn() -> Result<()>,
) -> Result<scan::Rescue> {
    let repair = stage.child("repair")?;
    let tree = Tree::open(dir)?;
    let mut stamps = BTreeMap::new();
    for p in reference.empty_paths() {
        if !verified.contains(p) {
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
            let stamp = stage.patch(path, stamps.get(path).copied(), start, buf)?;
            stamps.insert(path.to_owned(), stamp);
            #[cfg(test)]
            publish::crash("copy", "file");
            buf.clear();
        }
        Ok(())
    };
    let emit = |part: scan::Replacement<'_>| -> std::result::Result<(), scan::Error> {
        if verified.contains(part.path) {
            return Ok(());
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
    let mut recovery = repair.fresh("recovery.bin")?;
    let mut index = repair.fresh("index.bin")?;
    reference.rebuild(
        &Tree::open(stage)?,
        &mut recovery,
        &mut index,
        &mut stage.scratch()?,
    )?;
    repair.finish("recovery.bin", recovery)?;
    repair.finish("index.bin", index)?;
    repair.copy_verified(
        "index.copy.bin",
        repair.read("index.bin")?,
        &hex_digest(sha(repair.read("index.bin")?)?),
    )?;
    for (name, data) in [
        ("model.json", seal.record),
        ("model.json.sig", seal.signature),
    ] {
        stage.put_new(name, &data)?;
        repair.put_new(&format!("{name}.copy"), &data)?;
    }
    let sums = reference.manifest().sums.as_bytes();
    ensure(records::digest(sums) == reference.pin().content)?;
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

fn check_acceptance(raw: &[u8], pin: &Pin, key: &str) -> Result<()> {
    records::verify_acceptance(raw, pin, key, key).map_err(|_| BAD)?;
    let doc = records::parse(raw).map_err(|_| BAD)?;
    ensure(
        doc.as_object().is_some_and(|o| o.len() == 3)
            && serde_json::to_vec(&doc).map_err(|_| BAD)? == raw,
    )
}

// Local export inventory for accidental loss. The signed seal and acceptance
// remain authoritative. Older evidence folders have no inventory.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceFiles {
    guide_sha256: String,
    with_index: bool,
    acceptance_sha256: Option<String>,
}

/// Original locations from the approved standalone restore request.
pub struct RestorePaths<'a> {
    pub model: &'a str,
    pub evidence: &'a str,
    pub from: &'a [String],
    pub to: &'a std::path::Path,
}
impl RestorePaths<'_> {
    fn destination(&self, parent: &Directory) -> Result<()> {
        parent.controlled()?;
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
        }
        self.destination(parent)
    }
}

fn standalone_observation(
    dir: &Directory,
    meta: &[Option<Stamp>],
    tree: &Tree<'_>,
) -> Result<String> {
    Ok(records::digest(
        &serde_json::to_vec(&(meta, &tree.files, dir.identity().inode)).map_err(|_| BAD)?,
    ))
}
fn check_standalone(dir: &Directory, approved: &Check) -> Result<()> {
    let tree = Tree::open(dir)?;
    ensure(standalone_observation(dir, &observations(dir)?, &tree)? == approved.observation)
}

pub struct Proof {
    pub identity_sha256: String,
    descriptor: Option<String>,
    acceptance: Option<Vec<u8>>,
    pub pin: Pin,
    pub key: String,
    reference: Reference,
}
impl Proof {
    pub fn read(folder: &Directory) -> Result<Self> {
        let raw = limited(folder, "identity.json", 4096)?.ok_or(BAD)?;
        let value = records::parse(&raw).map_err(|_| BAD)?;
        let pin: Pin =
            serde_json::from_value(value.get("pin").ok_or(BAD)?.clone()).map_err(|_| BAD)?;
        let key = value
            .get("public_key")
            .and_then(|s| s.as_str())
            .ok_or(BAD)?
            .to_string();
        let record = limited(folder, "model.json", 16 << 20)?.ok_or(BAD)?;
        let signature = limited(folder, "model.json.sig", 1024)?.ok_or(BAD)?;
        let reference = Reference::new(
            pin.vault,
            &key,
            &record,
            std::str::from_utf8(&signature).map_err(|_| BAD)?,
            Some(&pin),
        )?;
        let manifest = records::Manifest::read(&record).map_err(|_| BAD)?;
        ensure(
            limited(folder, "SHA256SUMS", 16 << 20)?.as_deref() == Some(manifest.sums.as_bytes()),
        )?;
        let index = maybe(folder.read("index.bin"))?;
        let acceptance = limited(folder, "acceptance.json", 4096)?;
        if let Some(raw) = &acceptance {
            check_acceptance(raw, &pin, &key)?;
        }
        if let Some(files) = value.get("export_files") {
            let files: EvidenceFiles = serde_json::from_value(files.clone()).map_err(|_| BAD)?;
            let guide = limited(folder, "README.txt", 65536)?.ok_or(BAD)?;
            ensure(
                files.guide_sha256 == records::digest(&guide)
                    && files.with_index == index.is_some()
                    && files.acceptance_sha256 == acceptance.as_deref().map(records::digest),
            )?;
        }
        if let Some(file) = index {
            ensure(Stamp::read(&file)?.len == manifest.layout.index_bytes())?;
            ensure(
                manifest
                    .data
                    .pointer("/repair/index_sha256")
                    .and_then(|v| v.as_str())
                    == Some(hex_digest(sha(file)?).as_str()),
            )?;
        }
        Ok(Self {
            identity_sha256: records::digest(&raw),
            descriptor: value
                .get("vault_descriptor_sha256")
                .and_then(|x| x.as_str())
                .map(str::to_owned),
            acceptance,
            pin,
            key,
            reference,
        })
    }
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
    pub fn scan(&self, dir: &Directory) -> Result<Check> {
        self.scan_inner(dir, None).map(|(check, _)| check)
    }
    pub fn scan_with_evidence(
        &self,
        dir: &Directory,
        evidence: &Directory,
    ) -> Result<(Check, bool)> {
        self.scan_inner(dir, Some(evidence))
    }
    fn scan_inner(&self, dir: &Directory, evidence: Option<&Directory>) -> Result<(Check, bool)> {
        let start = observations(dir)?;
        let tree = Tree::open(dir)?;
        let sums = limited(dir, "SHA256SUMS", 16 << 20)?;
        let mut report = self.reference.check(
            &tree,
            sums.as_deref(),
            [page(dir, INDEX)?, page(dir, COPY)?],
            |_| Ok(()),
        )?;
        let mut external = false;
        if !report.index_valid.contains(&true)
            && let Some(root) = evidence
            && let Some(file) = maybe(root.read("index.bin"))?
        {
            let mut measured = self.reference.check(
                &tree,
                sums.as_deref(),
                [Some(Pages::new(file)?), None],
                |_| Ok(()),
            )?;
            ensure(measured.index_valid.contains(&true))?;
            // External hashes locate damage but cannot make local indexes intact.
            measured.index_valid = report.index_valid;
            report = measured;
            external = true;
        }
        let mut replicas = [Replica::Absent; 4];
        for (slot, path) in replicas.iter_mut().zip([
            "model.json",
            "repair/model.json.copy",
            "model.json.sig",
            "repair/model.json.sig.copy",
        ]) {
            if let Some(bytes) = limited(dir, path, 16 << 20)? {
                let valid = if path.contains(".sig") {
                    let record = limited(dir, "model.json", 16 << 20)?
                        .or(limited(dir, "repair/model.json.copy", 16 << 20)?)
                        .ok_or(BAD)?;
                    std::str::from_utf8(&bytes).is_ok_and(|sig| {
                        Reference::new(self.pin.vault, &self.key, &record, sig, Some(&self.pin))
                            .is_ok()
                    })
                } else {
                    records::digest(&bytes) == self.pin.record
                };
                *slot = if valid {
                    Replica::Valid
                } else {
                    Replica::Altered
                };
            }
        }
        tree.stable()?;
        ensure(start == observations(dir)?)?;
        let observation = standalone_observation(dir, &start, &tree)?;
        Ok((
            Check {
                sums_absent: sums.is_none(),
                pin: self.pin.clone(),
                report,
                replicas,
                snapshot: observation.clone(),
                observation,
            },
            external,
        ))
    }
    fn restore_reader(
        evidence: &Directory,
        dir: &Directory,
        check: &Check,
        donors: &[(Directory, Check)],
    ) -> Result<Option<Pages>> {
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
        let reader = Self::restore_reader(evidence, dir, check, donors)?;
        let sources = donors
            .iter()
            .map(|(d, _)| Tree::open(d))
            .collect::<Result<Vec<_>>>()?;
        coverage(&self.reference, dir, check, &sources, reader)
    }

    pub fn restore(
        &self,
        evidence: &Directory,
        dir: &Directory,
        donors: &[(Directory, Check)],
        dest: (&Directory, RestorePaths<'_>),
        check: &Check,
        job: Uuid,
    ) -> Result<scan::Rescue> {
        let (parent, paths) = dest;
        let name = paths.to.file_name().and_then(|s| s.to_str()).ok_or(BAD)?;
        let locations = || paths.verify(parent, dir, evidence, donors);
        locations()?;
        let _lock = parent.creation_lock()?;
        let unchanged = || -> Result<bool> {
            evidence.verify()?;
            let current = Self::read(evidence)?;
            Ok(current.pin == self.pin && current.identity_sha256 == self.identity_sha256)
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
        let reader = Self::restore_reader(evidence, dir, check, donors)?;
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
        let stage = parent.mkdir(&job.to_string())?;
        stage.mkdir("files")?;
        stage.mkdir("repair")?;
        let result = materialize(
            &self.reference,
            dir,
            &snapshots,
            reader,
            (&stage, &BTreeSet::new(), &|_| Ok(())),
            seal,
            || paths.destination(parent),
        )?;
        ensure(self.scan(&stage)?.intact() && self.scan(dir)? == *check && unchanged()?)?;
        for (other, approved) in donors {
            check_standalone(other, approved)?;
        }
        locations()?;
        parent.promote(&job.to_string(), stage.identity(), parent, name)?;
        let saved = parent.child(name)?;
        ensure(saved.identity() == stage.identity() && self.scan(&saved)?.intact())?;
        saved.verify()?;
        locations()?;
        Ok(result)
    }
}
pub fn export(
    v: &Vault,
    dir: &Directory,
    local: &Directory,
    approved: &Check,
    dest: (&Directory, &str),
    options: (bool, Option<&[u8]>),
    job: Uuid,
) -> Result<String> {
    let (parent, name) = dest;
    let (index, acceptance) = options;
    ensure(recovery_acceptance(v, &approved.pin)?.as_deref() == acceptance)?;
    parent.controlled()?;
    let _lock = parent.creation_lock()?;
    ensure(
        maybe(parent.child(name))?.is_none()
            && approved.intact()
            && inspect(v, local, dir)? == *approved,
    )?;
    let stage = parent.mkdir(&job.to_string())?;
    let guide = include_bytes!("../../../locales/en/recovery.txt");
    let files = EvidenceFiles {
        guide_sha256: records::digest(guide),
        with_index: index,
        acceptance_sha256: acceptance.map(records::digest),
    };
    let identity =
        json!({"pin":approved.pin,"public_key":v.public_key,"export_files":files,"vault_descriptor_sha256":v.descriptor_digest()}).to_string();
    stage.put_new("identity.json", identity.as_bytes())?;
    if let Some(raw) = acceptance {
        stage.put_new("acceptance.json", raw)?;
    }
    for n in ["model.json", "model.json.sig", "SHA256SUMS"] {
        stage.put_new(n, &limited(dir, n, 16 << 20)?.ok_or(BAD)?)?;
    }
    stage.put_new("README.txt", guide)?;
    if index {
        stage.copy_verified(
            "index.bin",
            dir.read_path(INDEX)?,
            &hex_digest(sha(dir.read_path(INDEX)?)?),
        )?;
    }
    let verify = |folder: &Directory| {
        ensure(
            folder.identity() == stage.identity()
                && folder.entries()?.len()
                    == 5 + usize::from(index) + usize::from(acceptance.is_some())
                && limited(folder, "identity.json", 4096)?.as_deref() == Some(identity.as_bytes())
                && Proof::read(folder)?.pin == approved.pin
                && recovery_acceptance(v, &approved.pin)?.as_deref() == acceptance,
        )
    };
    verify(&stage)?;
    ensure(inspect(v, local, dir)? == *approved)?;
    parent.promote(&job.to_string(), stage.identity(), parent, name)?;
    verify(&parent.child(name)?)?;
    Ok(records::digest(identity.as_bytes()))
}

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
    let m = reference.manifest();
    let entries = m.data.get("files").and_then(|f| f.as_array()).ok_or(BAD)?;
    let mut complete = replicas == [Replica::Valid; 4]
        && meta.iter().all(Option::is_some)
        && tree.files.len() == entries.len() + 1
        && tree.length(scan::RECOVERY)? == Some(m.layout.recovery_bytes())
        && meta
            .iter()
            .take(2)
            .all(|s| s.is_some_and(|stamp| stamp.len == m.layout.index_bytes()))
        && limited(dir, "SHA256SUMS", 16 << 20)?.as_deref() == Some(m.sums.as_bytes());
    for entry in entries {
        let path = entry.get("path").and_then(|x| x.as_str()).ok_or(BAD)?;
        complete &= tree.length(path)? == entry.get("size").and_then(|x| x.as_u64());
    }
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
    dst: &Vault,
    local: &Directory,
    host: Uuid,
    source: (&Check, &str),
    location: (&str, &str),
    approved: &(Check, bool),
) -> Result<()> {
    dst.control.controlled()?;
    let tx = dst.writer(host)?;
    let current = replica_status(dst, local, source.0, source.1, location)?.ok_or(BAD)?;
    ensure(current == *approved)?;
    let dir = dst.models.child(location.0)?.child(location.1)?;
    dir.belongs_to(&dst.models)?;
    tx.verify()?;
    let target = publish::Target {
        vault: dst,
        local,
        tx: &tx,
        action: "copy",
        leaf: location.1,
        slot: publish::slot(dst, ("copy", location.0, location.1, &current.0.pin))?,
    };
    if let Some(state) = target.pending()? {
        ensure(current.0.intact() && state.pin == current.0.pin)?;
        return target.finish(&dst.models.child(location.0)?, &state, true);
    }
    if current.1 {
        ensure(current.0.intact())?;
        local.remember(&current.0.pin)?;
    }
    repair_locked(dst, local, &dir, &current.0, &tx)?;
    Ok(())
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
        publish::shape(&dir)?;
        let mut files = BTreeMap::new();
        // This walk includes the files/ directory above the payload.
        walk(&dir, "", &mut files, crate::paths::PAYLOAD_DEPTH + 1)?;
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
        tx.verify()?;
        parent.promote(&self.leaf, self.dir.identity(), &v.staging, &name)?;
        let moved = v.staging.child(&name)?;
        ensure(
            moved.identity() == self.dir.identity() && inspect(v, local, &moved)? == self.check,
        )?;
        // Catalogue retirement must be durable before the first unlink.
        staged()?;
        tx.verify()?;
        moved.unlink_checked(&self.files, || tx.verify())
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
