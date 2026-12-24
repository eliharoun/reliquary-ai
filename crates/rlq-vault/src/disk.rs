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
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure(io::ErrorKind::InvalidData);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(BAD) }
}
impl From<scan::Error> for Failure {
    fn from(e: scan::Error) -> Self {
        match e {
            scan::Error::Io(k) => Failure(k),
            scan::Error::Cancelled => Failure(io::ErrorKind::Interrupted),
            _ => BAD,
        }
    }
}
impl From<Failure> for scan::Error {
    fn from(e: Failure) -> Self {
        Self::Io(e.0)
    }
}
fn maybe<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Failure(io::ErrorKind::NotFound)) => Ok(None),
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
    depth: usize,
) -> Result<()> {
    ensure(depth < 64)?;
    for (name, folder) in dir.entries()? {
        let path = format!("{prefix}{name}");
        ensure(path.len() <= 4096 && out.len() < 65536)?;
        if folder {
            walk(&dir.child(&name)?, &format!("{path}/"), out, depth + 1)?;
        } else {
            ensure(out.insert(path, Stamp::read(&dir.read(&name)?)?).is_none())?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Inventory {
    kind: String,
    mapping: BTreeMap<String, String>,
    pub files: BTreeMap<String, (Stamp, [u8; 32])>,
}
impl Inventory {
    pub fn scan(source: &Directory) -> Result<Self> {
        let mut entries = BTreeMap::new();
        walk(source, "", &mut entries, 0)?;
        let mut files = BTreeMap::new();
        for (path, stamp) in entries {
            let f = source.read_path(&path)?;
            ensure(Stamp::read(&f)? == stamp)?;
            files.insert(path, (stamp, sha(f)?));
        }
        ensure(!files.is_empty())?;
        Ok(Self {
            files,
            kind: "folder".into(),
            mapping: BTreeMap::new(),
        })
    }
    pub fn selected(
        source: &Directory,
        kind: &str,
        mapping: BTreeMap<String, String>,
    ) -> Result<Self> {
        ensure(
            matches!(kind, "ollama" | "hf_cache" | "lmstudio")
                && !mapping.is_empty()
                && mapping.len() <= 65536
                && crate::paths::distinct(mapping.keys().map(String::as_str)),
        )?;
        let mut files = BTreeMap::new();
        for (name, origin) in &mapping {
            let file = source.read_path(origin)?;
            files.insert(name.clone(), (Stamp::read(&file)?, sha(file)?));
        }
        Ok(Self {
            files,
            kind: kind.into(),
            mapping,
        })
    }
    fn refresh(&self, source: &Directory) -> Result<Self> {
        if self.mapping.is_empty() {
            Self::scan(source)
        } else {
            Self::selected(source, &self.kind, self.mapping.clone())
        }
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
            walk(&payload, "files/", &mut files, 0)?;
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
            if Stamp::read(&self.file).ok() != Some(self.stamp) {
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
}
impl Check {
    pub fn intact(&self) -> bool {
        self.replicas == [Replica::Valid; 4]
            && self.report
                == Assessment {
                    identity_confirmed: true,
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
    vault.unchanged()?;
    let start = observations(dir)?;
    let (reference, replicas) = auth(vault, dir, known)?;
    let sums = limited(dir, "SHA256SUMS", 16 << 20)?;
    let tree = Tree::open(dir)?;
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&start).map_err(|_| BAD)?);
    hash.update(serde_json::to_vec(&tree.files).map_err(|_| BAD)?);
    hash.update(dir.identity().inode.to_le_bytes());
    let report = reference.check(
        &tree,
        sums.as_deref(),
        [page(dir, INDEX)?, page(dir, COPY)?],
        |damage| {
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
        report,
        replicas,
        pin: reference.pin().clone(),
        observation: hex_digest(hash.finalize().into()),
    })
}
pub fn inspect(vault: &Vault, local: &Directory, dir: &Directory) -> Result<Check> {
    let (r, _) = auth(vault, dir, None)?;
    let pin = local.pin(vault.id, r.pin().model)?;
    examine(vault, dir, pin.as_ref())
}

pub struct Sealed {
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

pub fn cost(plan: &Inventory, unit: u64, available: u64) -> Result<u64> {
    let sizes = plan.sizes();
    let layout = rlq_repair::Layout::new(&sizes).map_err(|_| BAD)?;
    let metadata = (plan
        .files
        .keys()
        .try_fold(1u64 << 16, |a, path| {
            a.checked_add(2048 + 4 * path.len() as u64)
        })
        .ok_or(BAD)?)
    .checked_mul(4)
    .ok_or(BAD)?;
    crate::fsx::space(
        sizes
            .into_iter()
            .chain([layout.index_bytes(); 3])
            .chain([layout.recovery_bytes(), metadata]),
        unit,
        available,
        false,
    )
    .map_err(|_| Failure(io::ErrorKind::StorageFull))
}

/// Seal an explicitly approved, local archive in an exclusively controlled vault.
pub fn archive(
    vault: &Vault,
    local: &Directory,
    host: Uuid,
    source: &Directory,
    plan: &Inventory,
    name: &str,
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
    let first = format!("{}-original", content.get(..12).ok_or(BAD)?);
    if let Some(destination) = maybe(vault.models.child(name))?
        && let Some(existing) = maybe(destination.child(&first))?
    {
        let check = inspect(vault, local, &existing)?;
        if check.pin.content == content {
            ensure(check.intact())?;
            return Ok(Sealed {
                leaf: first,
                pin: check.pin,
            });
        }
    }
    let (job, stage) = tx.begin()?;
    let payload = stage.mkdir("files")?;
    let repair = stage.mkdir("repair")?;
    let mut files = Vec::new();

    let mut incoming = Vec::new();
    for (path, (stamp, hash)) in &plan.files {
        tx.verify()?;
        let f = source.read_path(plan.mapping.get(path).unwrap_or(path))?;
        ensure(Stamp::read(&f)? == *stamp)?;
        let hex = hex_digest(*hash);
        payload.copy_verified(path, f, &hex)?;
        let full = format!("files/{path}");

        files.push(json!({"path":full,"size":stamp.len,"sha256":hex,"role":"optional","publisher_hash":null,"matched_publisher":false}));
        incoming.push((full, stamp.len, *hash));
    }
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
    repair.finish("index.bin", index)?;
    let index_hash = hex_digest(seal.index_hash);
    repair.copy_verified("index.copy.bin", repair.read("index.bin")?, &index_hash)?;

    let id = Uuid::now_v7();
    let record = json!({
    "format":1,"id":id,"name":name,"slug":name,"publisher":null,"original_publisher":null,
    "source":{"kind":plan.kind,"saved_at":jiff::Timestamp::now().to_string(),"repo":null,"revision":null,"requested":null},
    "variant":{"purpose":"archive","label":"original","entry":null,"projector":null},
    "licence":{"id":null,"file":null,"allows_sharing":false,"gated":false},
    "files":files,"total_bytes":plan.total()?,"model":{"format":"unknown"},
    "capabilities":{"chat":"unknown","vision":"unknown"},"missing":["publisher","licence"],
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
    tx.event(job, Phase::Prepared)?;
    let destination = match maybe(vault.models.child(name))? {
        Some(d) => d,
        None => vault.models.mkdir(name)?,
    };
    destination.controlled()?;
    let candidates =
        crate::paths::locations(name, None, &content, "original", &pin.record).ok_or(BAD)?;
    for candidate in candidates {
        let leaf = candidate.rsplit('/').next().ok_or(BAD)?;
        if let Some(existing) = maybe(destination.child(leaf))? {
            let existing = inspect(vault, local, &existing)?;
            if existing.intact() && existing.pin.content == content {
                return Err(Failure(io::ErrorKind::AlreadyExists));
            }
            continue;
        }
        tx.verify()?;
        vault
            .staging
            .promote(&job.to_string(), stage.identity(), &destination, leaf)?;
        tx.event(job, Phase::Promoted)?;
        ensure(examine(vault, &destination.child(leaf)?, Some(&pin))?.intact())?;
        local.remember(&pin)?;
        tx.event(job, Phase::Completed)?;
        return Ok(Sealed {
            leaf: leaf.into(),
            pin,
        });
    }
    Err(Failure(io::ErrorKind::AlreadyExists))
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
    let current = inspect(vault, local, dir)?;
    ensure(
        current == *approved
            && current.report.identity_confirmed
            && current.replicas == [Replica::Valid; 4],
    )?;
    if current.intact() {
        return Ok(current);
    }
    let report = &current.report;
    ensure(!report.extra && report.long_files == 0 && report.deficit == 0 && report.sums_match)?;
    if !report.index_valid.contains(&true) {
        ensure(report.differing_files == 0 && report.lengths_changed == 0)?;
    }
    let (reference, _) = auth(vault, dir, Some(&current.pin))?;
    let tree = Tree::open(dir)?;
    let raw = limited(dir, "model.json", 16 << 20)?.ok_or(BAD)?;
    let manifest = records::Manifest::read(&raw).map_err(|_| BAD)?;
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
    crate::fsx::space([scratch, needed], unit, free, false)
        .map_err(|_| Failure(io::ErrorKind::StorageFull))?;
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
    let job = Uuid::now_v7();
    tx.repair_event(job, Phase::Intent, current.pin.model)?;
    let mut stamps = tree.files;
    replay_patches(patches, count, |path, offset, data| {
        tx.verify()?;
        let old = stamps.get(path).copied();
        let new = dir.patch(path, old, offset, data)?;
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
            }
        }
    }
    let after = inspect(vault, local, dir)?;
    ensure(after.intact())?;
    tx.repair_event(job, Phase::Completed, current.pin.model)?;
    Ok(after)
}

type Origin<'a> = (&'a Vault, &'a Directory);
pub fn replicate(
    (src, dir): Origin<'_>,
    donors: &[Origin<'_>],
    dst: &Vault,
    local: &Directory,
    host: Uuid,
    approved: &Check,
    (group, leaf): (&str, &str),
) -> Result<scan::Rescue> {
    let mut ids = BTreeSet::from([dst.id]);
    ensure(
        ids.insert(src.id)
            && src.public_key == dst.public_key
            && approved.report.identity_confirmed
            && approved.report.sums_match
            && !approved.report.extra
            && approved.replicas == [Replica::Valid; 4],
    )?;
    ensure(&inspect(src, local, dir)? == approved)?;
    ensure(src.models.child(group)?.child(leaf)?.identity() == dir.identity())?;
    let key = local.identity_key(false)?;
    ensure(key.public_key() == dst.public_key)?;
    let (reference, _) = auth(src, dir, Some(&approved.pin))?;
    let mut sources = vec![];
    for &(v, d) in donors {
        v.unchanged()?;
        ensure(ids.insert(v.id))?;
        let (r, _) = auth(v, d, None)?;
        r.pin()
            .compare(local.pin(v.id, r.pin().model)?.as_ref())
            .map_err(|_| BAD)?;
        ensure(reference.compatible(&r))?;
        sources.push(Tree::open(d)?);
    }
    let pin = Pin {
        vault: dst.id,
        ..approved.pin.clone()
    };
    let acceptance = key.acceptance(&pin, &src.public_key).map_err(|_| BAD)?;
    let name = format!("{}.acceptance.json", pin.model);
    for place in [&dst.root, &dst.staging, &dst.models, &dst.state] {
        place.controlled()?;
    }
    let tx = dst.writer(host)?;
    let dest = match maybe(dst.models.child(group))? {
        Some(g) => {
            if let Some(existing) = maybe(g.child(leaf))? {
                let existing = inspect(dst, local, &existing)?;
                ensure(
                    existing.pin == pin
                        && existing.intact()
                        && limited(&dst.state, &name, 4096)?.as_ref() == Some(&acceptance),
                )?;
                return Ok(scan::Rescue::default());
            }
            Some(g)
        }
        None => None,
    };
    let job = Uuid::now_v7();
    tx.record(job, Phase::Intent, "copy")?;
    let stage = dst.staging.mkdir(&job.to_string())?;
    stage.mkdir("files")?;
    let repair = stage.mkdir("repair")?;
    let tree = Tree::open(dir)?;
    let path = if approved.report.index_valid.first() == Some(&true) {
        INDEX
    } else {
        COPY
    };
    let mut stamps = BTreeMap::new();
    for p in reference.empty_paths() {
        stage.patch(p, None, 0, &[])?;
    }
    let result = reference.rescue(
        &tree,
        &sources.iter().collect::<Vec<_>>(),
        page(dir, path)?.ok_or(BAD)?,
        |part| {
            tx.verify()?;
            let stamp = stage.patch(
                part.path,
                stamps.get(part.path).copied(),
                part.offset,
                part.bytes,
            )?;
            stamps.insert(part.path.to_owned(), stamp);
            Ok(())
        },
    )?;
    tree.stable()?;
    for (snap, (v, _)) in sources.iter().zip(donors) {
        snap.stable()?;
        v.unchanged()?;
    }
    let mut recovery = repair.fresh("recovery.bin")?;
    let mut index = repair.fresh("index.bin")?;
    reference.rebuild(
        &Tree::open(&stage)?,
        &mut recovery,
        &mut index,
        &mut dst.staging.scratch()?,
    )?;
    repair.finish("recovery.bin", recovery)?;
    repair.finish("index.bin", index)?;
    repair.copy_verified(
        "index.copy.bin",
        repair.read("index.bin")?,
        &hex_digest(sha(repair.read("index.bin")?)?),
    )?;
    for n in ["model.json", "model.json.sig", "SHA256SUMS", "README.txt"] {
        let data = limited(dir, n, 16 << 20)?.ok_or(BAD)?;
        stage.put_new(n, &data)?;
        if n.starts_with("model.") {
            repair.put_new(&format!("{n}.copy"), &data)?;
        }
    }
    ensure(examine(dst, &stage, Some(&pin))?.intact() && &inspect(src, local, dir)? == approved)?;
    tx.record(job, Phase::Prepared, "copy")?;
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
    dst.staging
        .promote(&job.to_string(), stage.identity(), &dest, leaf)?;
    tx.record(job, Phase::Promoted, "copy")?;
    ensure(examine(dst, &dest.child(leaf)?, Some(&pin))?.intact())?;
    local.remember(&pin)?;
    tx.record(job, Phase::Completed, "copy")?;
    Ok(result)
}
