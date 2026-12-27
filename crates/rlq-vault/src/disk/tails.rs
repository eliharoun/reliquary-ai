//! Preserve untrusted bytes beyond the signed prefix. No source mutations.
use super::*;

#[derive(serde::Serialize, Debug, PartialEq, Eq)]
pub struct Tail {
    pub path: String,
    pub offset: u64,
    pub size: u64,
    pub sha256: String,
    file: String,
}

pub struct Tails {
    observation: String,
    items: Vec<Tail>,
    index: Vec<u8>,
}

fn stream(
    dir: &Directory,
    path: &str,
    stamp: Stamp,
    offset: u64,
    mut sink: Option<crate::fsx::Incoming>,
) -> Result<String> {
    let mut source = dir.read_path(path)?;
    ensure(Stamp::read(&source)? == stamp)?;
    source.seek(SeekFrom::Start(offset))?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut pos = 0;
    let size = stamp.len.checked_sub(offset).ok_or(BAD)?;
    while pos < size {
        let n = (size - pos).min(buf.len() as u64);
        let bytes = buf.get_mut(..n as usize).ok_or(BAD)?;
        source.read_exact(bytes)?;
        hash.update(&*bytes);
        if let Some(out) = sink.as_mut() {
            out.append(pos, bytes)?;
        }
        pos += n;
    }
    ensure(Stamp::read(&source)? == stamp && Stamp::read(&dir.read_path(path)?)? == stamp)?;
    if let Some(out) = sink {
        out.finish()?;
    }
    Ok(hex_digest(hash.finalize().into()))
}

fn auxiliary(reference: &Reference) -> [(&'static str, u64); 4] {
    let manifest = reference.manifest();
    [
        (scan::RECOVERY, manifest.layout.recovery_bytes()),
        (INDEX, manifest.layout.index_bytes()),
        (COPY, manifest.layout.index_bytes()),
        ("SHA256SUMS", manifest.sums.len() as u64),
    ]
}

pub(super) fn count_auxiliary(dir: &Directory, reference: &Reference) -> Result<u64> {
    let mut count = 0;
    for (path, length) in auxiliary(reference) {
        if let Some(file) = maybe(dir.read_path(path))?
            && Stamp::read(&file)?.len > length
        {
            count += 1;
        }
    }
    Ok(count)
}

impl Tails {
    pub fn review(v: &Vault, dir: &Directory, local: &Directory, check: &Check) -> Result<Self> {
        ensure(
            check.report.identity_confirmed
                && check.report.long_files > 0
                && !check.replicas.contains(&Replica::Altered),
        )?;
        let (reference, status) = auth(v, dir, Some(&check.pin))?;
        ensure(status == check.replicas)?;
        let tree = Tree::open(dir)?;
        let mut stamps = tree.files.clone();
        for (name, _) in auxiliary(&reference) {
            if let Some(file) = maybe(dir.read_path(name))? {
                stamps.insert(name.to_owned(), Stamp::read(&file)?);
            }
        }
        let mut items = Vec::new();
        for (path, offset) in reference.payload_lengths().chain(auxiliary(&reference)) {
            let Some(&stamp) = stamps.get(path) else {
                continue;
            };
            if stamp.len > offset {
                items.push(Tail {
                    path: path.to_owned(),
                    offset,
                    size: stamp.len - offset,
                    sha256: stream(dir, path, stamp, offset, None)?,
                    file: format!("tail-{:06}.bin", items.len() + 1),
                });
            }
        }
        ensure(items.len() as u64 == check.report.long_files)?;
        tree.stable()?;
        check.verify_observation(v, local, dir)?;
        let index = serde_json::to_vec(&items).map_err(|_| BAD)?;
        Ok(Self {
            items,
            index,
            observation: check.observation.clone(),
        })
    }

    pub fn items(&self) -> &[Tail] {
        &self.items
    }
    pub fn sizes(&self) -> impl Iterator<Item = u64> + '_ {
        self.items
            .iter()
            .map(|t| t.size)
            .chain([self.index.len() as u64])
    }

    fn verify(&self, folder: &Directory) -> Result<()> {
        let mut stamps = BTreeMap::new();
        for item in &self.items {
            let file = folder.read(&item.file)?;
            let stamp = Stamp::read(&file)?;
            ensure(stamp.len == item.size && hex_digest(sha(file)?) == item.sha256)?;
            stamps.insert(item.file.clone(), stamp);
        }
        let stamp = Stamp::read(&folder.read("tails.json")?)?;
        ensure(
            limited(folder, "tails.json", self.index.len() as u64)?.as_ref() == Some(&self.index),
        )?;
        stamps.insert("tails.json".to_owned(), stamp);
        folder.checked_tree(&stamps)
    }

    pub fn export(
        &self,
        v: &Vault,
        dir: &Directory,
        local: &Directory,
        check: &Check,
        dest: (&Directory, &str),
        job: Uuid,
    ) -> Result<()> {
        let (parent, name) = dest;
        ensure(self.observation == check.observation)?;
        parent.controlled()?;
        let _lock = parent.creation_lock()?;
        let stage_name = job.to_string();
        ensure(!stage_name.eq_ignore_ascii_case(name) && maybe(parent.child(name))?.is_none())?;
        check.verify_observation(v, local, dir)?;
        let stage = parent.mkdir(&stage_name)?;
        for item in &self.items {
            let stamp = Stamp::read(&dir.read_path(&item.path)?)?;
            ensure(stamp.len.checked_sub(item.offset) == Some(item.size))?;
            let sink = stage.private_member(&item.file, item.size)?;
            ensure(stream(dir, &item.path, stamp, item.offset, Some(sink))? == item.sha256)?;
        }
        stage.put_new("tails.json", &self.index)?;
        self.verify(&stage)?;
        check.verify_observation(v, local, dir)?;
        parent.promote(&stage_name, stage.identity(), parent, name)?;
        let result = parent.child(name)?;
        ensure(result.identity() == stage.identity())?;
        self.verify(&result)
    }
}
