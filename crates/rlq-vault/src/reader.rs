//! Read-only model tree, index and standalone recovery verification.
pub(crate) mod donors;
pub(crate) mod inventory;
use crate::{
    fsx::{Directory, Failure, Stamp},
    inspect::{self as scan, Assessment, Reference, Replica, Snapshot},
    proof::{Proof, limited, maybe},
    records::{self, Pin},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(BAD) }
}
#[cfg(unix)]
fn read_at(file: &File, out: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, out, offset)
}
#[cfg(windows)]
fn read_at(mut file: &File, out: &mut [u8], offset: u64) -> io::Result<()> {
    // Each reader owns its handle and uses it serially.
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(out)
}
impl From<Failure> for scan::Error {
    fn from(e: Failure) -> Self {
        e.2.map_or(Self::Io(e.0), Self::Os)
    }
}
pub(crate) fn walk(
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

pub(crate) struct Tree<'a> {
    pub(crate) dir: &'a Directory,
    pub(crate) files: BTreeMap<String, Stamp>,
    pub(crate) current: RefCell<Option<(String, File)>>,
}
impl<'a> Tree<'a> {
    pub(crate) fn open(dir: &'a Directory) -> Result<Self> {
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
    pub(crate) fn stable(&self) -> Result<()> {
        ensure(self.files == Self::open(self.dir)?.files)
    }
    // Ephemeral comparison only. Stream the sorted names and stamps so an
    // aggregate scan retains a single fixed-size value per model.
    fn fingerprint(&self, meta: &[Option<Stamp>]) -> Result<blake3::Hash> {
        let mut hash = blake3::Hasher::new();
        serde_json::to_writer(&mut hash, &(self.dir.identity(), meta, &self.files))
            .map_err(|_| BAD)?;
        Ok(hash.finalize())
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
        #[cfg(all(test, unix))]
        if offset == 4096 * rlq_repair::BLOCK as u64 && p == "files/model.bin" {
            // In the single-file encoder fixture, the first window's last
            // recovery shard has been written. No next-window input was read.
            crate::disk::crash_reader("save", "first-window");
        }
        let mut current = self.current.try_borrow_mut().map_err(|_| BAD)?;
        if current.as_ref().is_none_or(|(path, _)| path != p) {
            *current = Some((p.into(), self.dir.read_path(p)?));
        }
        let (_, file) = current.as_ref().ok_or(BAD)?;
        let stamp = self.files.get(p).ok_or(BAD)?;
        ensure(*stamp == Stamp::read(file)?)?;
        read_at(file, out, offset).map_err(Failure::from)?;
        ensure(*stamp == Stamp::read(file)?)?;
        Ok(())
    }
}

// Cache a fingerprint for each page read during signed index validation.
// Subsequent seeks cannot substitute a different page after authentication.
pub(crate) struct Pages {
    file: File,
    stamp: Stamp,
    pos: u64,
    page: Option<u64>,
    buf: Vec<u8>,
    hashes: BTreeMap<u64, blake3::Hash>,
}
impl Pages {
    pub(crate) fn new(file: File) -> Result<Self> {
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
            read_at(&self.file, &mut self.buf, start)?;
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
pub(crate) const INDEX: &str = "repair/index.bin";
pub(crate) const COPY: &str = "repair/index.copy.bin";
pub(crate) fn page(dir: &Directory, path: &str) -> Result<Option<Pages>> {
    maybe(dir.read_path(path))?.map(Pages::new).transpose()
}
#[derive(Debug, PartialEq, Eq)]
pub struct Check {
    pub report: Assessment,
    pub replicas: [Replica; 4],
    pub pin: Pin,
    #[cfg(unix)]
    pub observation: String,
    #[cfg(unix)]
    pub(crate) snapshot: String,
    #[cfg(unix)]
    pub(crate) sums_absent: bool,
}
impl Check {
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
pub(crate) fn quick_complete(
    dir: &Directory,
    meta: &[Option<Stamp>],
    reference: &Reference,
    replicas: [Replica; 4],
    tree: &Tree<'_>,
) -> Result<bool> {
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
    Ok(complete)
}

pub(crate) const OBSERVED: [&str; 8] = [
    INDEX,
    COPY,
    "model.json",
    "model.json.sig",
    "repair/model.json.copy",
    "repair/model.json.sig.copy",
    "SHA256SUMS",
    "README.txt",
];
pub(crate) fn observations(dir: &Directory) -> Result<Vec<Option<Stamp>>> {
    OBSERVED
        .iter()
        .map(|n| {
            maybe(dir.read_path(n))?
                .as_ref()
                .map(Stamp::read)
                .transpose()
        })
        .collect()
}
#[cfg(unix)]
pub(crate) fn standalone_observation(
    dir: &Directory,
    meta: &[Option<Stamp>],
    tree: &Tree<'_>,
) -> Result<String> {
    Ok(records::digest(
        &serde_json::to_vec(&(meta, &tree.files, dir.identity().inode)).map_err(|_| BAD)?,
    ))
}
impl Proof {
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
        // Each surviving member must match its own authenticated counterpart.
        // In particular, losing both records must not invalidate a surviving signature.
        ensure(self.reference.pin() == &self.pin)?;
        let mut replicas = [Replica::Absent; 4];
        for (slot, (path, signature)) in replicas.iter_mut().zip([
            ("model.json", false),
            ("model.json.sig", true),
            ("repair/model.json.copy", false),
            ("repair/model.json.sig.copy", true),
        ]) {
            if let Some(bytes) = limited(dir, path, if signature { 1024 } else { 16 << 20 })? {
                let valid = if signature {
                    bytes == self.signature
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
        #[cfg(unix)]
        let observation = standalone_observation(dir, &start, &tree)?;
        Ok((
            Check {
                #[cfg(unix)]
                sums_absent: sums.is_none(),
                pin: self.pin.clone(),
                report,
                replicas,
                #[cfg(unix)]
                snapshot: observation.clone(),
                #[cfg(unix)]
                observation,
            },
            external,
        ))
    }
}

pub(crate) fn read_reference(
    dir: &Directory,
    id: uuid::Uuid,
    key: &str,
    known: Option<&Pin>,
) -> Result<(Reference, [Replica; 4])> {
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
    Ok(evidence.diagnose(id, key, known)?)
}

/// Use only the adjacent descriptor for integrity inspection. No trust or repair authority.
pub fn inspect_model(path: &std::path::Path) -> Result<Check> {
    inspect_model_inner(path, None)
}

fn inspect_model_inner(path: &std::path::Path, expected: Option<blake3::Hash>) -> Result<Check> {
    let leaf = path.file_name().and_then(|n| n.to_str()).ok_or(BAD)?;
    let group = path.parent().ok_or(BAD)?;
    let slug = group.file_name().and_then(|n| n.to_str()).ok_or(BAD)?;
    let models = group.parent().ok_or(BAD)?;
    ensure(models.file_name().and_then(|n| n.to_str()) == Some("models"))?;
    let base = models.parent().ok_or(BAD)?;
    let root = Directory::absolute(base)?;
    let open_model = |root: &Directory| root.child("models")?.child(slug)?.child(leaf);
    let dir = open_model(&root)?;
    ensure(Directory::absolute(path)?.identity() == dir.identity())?;
    let control = root.child(".reliquary")?;
    let descriptor = control.read("vault.json")?;
    let stamp = Stamp::read(&descriptor)?;
    let raw = crate::proof::read_bounded(&descriptor, stamp, 65536)?;
    ensure(Stamp::read(&control.read("vault.json")?)? == stamp)?;
    let vault = records::vault(&raw).map_err(|fault| match fault {
        records::Fault::Incompatible => Failure::io(io::ErrorKind::Unsupported),
        _ => BAD,
    })?;
    let field = |name: &str| vault.get(name).and_then(|v| v.as_str()).ok_or(BAD);
    let id = records::id(field("vault_id")?).map_err(|_| BAD)?;
    let start = observations(&dir)?;
    let (reference, replicas) = read_reference(&dir, id, field("public_key")?, None)?;
    let tree = Tree::open(&dir)?;
    if let Some(expected) = expected {
        ensure(tree.fingerprint(&start)? == expected)?;
    }
    let sums = limited(&dir, "SHA256SUMS", 16 << 20)?;
    let report = reference.check(
        &tree,
        sums.as_deref(),
        [page(&dir, INDEX)?, page(&dir, COPY)?],
        |_| Ok(()),
    )?;
    tree.stable()?;
    ensure(!report.identity_confirmed && observations(&dir)? == start)?;
    let current = Directory::absolute(base)?;
    let now = current.child(".reliquary")?;
    ensure(
        current.identity() == root.identity()
            && open_model(&current)?.identity() == dir.identity()
            && now.identity() == control.identity()
            && Stamp::read(&descriptor)? == stamp
            && Stamp::read(&now.read("vault.json")?)? == stamp
            && limited(&now, "vault.json", 65536)?.as_ref() == Some(&raw),
    )?;
    #[cfg(unix)]
    let observation = standalone_observation(&dir, &start, &tree)?;
    Ok(Check {
        report,
        replicas,
        pin: reference.pin().clone(),
        #[cfg(unix)]
        sums_absent: sums.is_none(),
        #[cfg(unix)]
        snapshot: observation.clone(),
        #[cfg(unix)]
        observation,
    })
}
