//! Preserve untrusted bytes beyond the signed prefix. No source mutations.
use super::*;
use std::path::Path;

#[derive(serde::Serialize, Debug, PartialEq, Eq)]
pub struct Tail {
    pub path: String,
    pub offset: u64,
    pub size: u64,
    pub sha256: String,
    file: String,
    #[serde(skip)]
    stamp: Stamp,
    #[serde(skip)]
    prefix: [u8; 32],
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
    mut progress: impl FnMut(u64) -> Result<()>,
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
            progress(n)?;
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

fn signed_files(reference: &Reference) -> impl Iterator<Item = (&str, u64, [u8; 32])> {
    let sums: [u8; 32] = Sha256::digest(reference.manifest().sums.as_bytes()).into();
    let aux = auxiliary(reference)
        .into_iter()
        .zip([
            reference.recovery_digest(),
            reference.index_digest(),
            reference.index_digest(),
            sums,
        ])
        .map(|((path, size), hash)| (path, size, hash));
    reference.payload_hashes().chain(aux)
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
        for (path, offset, prefix) in signed_files(&reference) {
            let Some(&stamp) = stamps.get(path) else {
                continue;
            };
            if stamp.len > offset {
                items.push(Tail {
                    stamp,
                    prefix,
                    path: path.to_owned(),
                    offset,
                    size: stamp.len - offset,
                    sha256: stream(dir, path, stamp, offset, None, |_| Ok(()))?,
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

    fn verify(&self, folder: &Directory, stamps: &BTreeMap<String, Stamp>) -> Result<()> {
        folder.checked_tree(stamps)?;
        for item in &self.items {
            folder.require_private_data(&item.file)?;
            let stamp = *stamps.get(&item.file).ok_or(BAD)?;
            ensure(
                stamp.len == item.size
                    && checked_digest(folder.read(&item.file)?, stamp)? == item.sha256,
            )?;
        }
        folder.require_private_data("tails.json")?;
        ensure(
            limited(folder, "tails.json", self.index.len() as u64)?.as_ref() == Some(&self.index),
        )?;
        folder.checked_tree(stamps)
    }

    pub fn export(
        &self,
        (v, vault_path): (&Vault, &Path),
        dir: &Directory,
        local: &Directory,
        check: &Check,
        (parent, path): (&Directory, &Path),
        job: Uuid,
    ) -> Result<()> {
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(BAD)?;
        ensure(self.observation == check.observation)?;
        let generation = v.generation(vault_path)?;
        let current = || {
            generation.verify()?;
            check.verify_observation(v, local, dir)?;
            verify_export_parent(parent, path)
        };
        current()?;
        let _lock = parent.creation_lock()?;
        let stage_name = job.to_string();
        ensure(!stage_name.eq_ignore_ascii_case(name) && maybe(parent.child(name))?.is_none())?;
        verify_export_parent(parent, path)?;
        let stage = parent.mkdir(&stage_name)?;
        let mut stamps = BTreeMap::new();
        for item in &self.items {
            verify_export_parent(parent, path)?;
            let sink = stage.private_member(&item.file, item.size)?;
            ensure(
                stream(
                    dir,
                    &item.path,
                    item.stamp,
                    item.offset,
                    Some(sink),
                    export_progress(parent, path),
                )? == item.sha256,
            )?;
            stamps.insert(item.file.clone(), Stamp::read(&stage.read(&item.file)?)?);
        }
        verify_export_parent(parent, path)?;
        stage.put_new("tails.json", &self.index)?;
        stamps.insert(
            "tails.json".to_owned(),
            Stamp::read(&stage.read("tails.json")?)?,
        );
        self.verify(&stage, &stamps)?;
        current()?;
        stage.checked_tree(&stamps)?;
        verify_export_parent(parent, path)?;
        parent.promote(&stage_name, stage.identity(), parent, name)?;
        let result = parent.child(name)?;
        ensure(result.identity() == stage.identity())?;
        self.verify(&result, &stamps)?;
        current()?;
        result.verify()
    }
}

// Read exact lengths so neither a short prefix nor a changed suffix can
// authorize shortening a file. Never follow a name after hashing to truncate.
fn digest_part(reader: &mut &File, mut size: u64) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    while size > 0 {
        let n = size.min(buf.len() as u64);
        let bytes = buf.get_mut(..n as usize).ok_or(BAD)?;
        reader.read_exact(bytes)?;
        hash.update(bytes);
        size -= n;
    }
    Ok(hash.finalize().into())
}

impl Tails {
    /// All signed bytes must already be recoverable without changing any
    /// prefix. Missing files and unrelated damage need separate recovery.
    pub fn validate_discard(
        &self,
        v: &Vault,
        dir: &Directory,
        local: &Directory,
        check: &Check,
    ) -> Result<()> {
        dir.belongs_to(&v.models)?;
        v.control.controlled()?;
        ensure(
            check.observation == self.observation
                && !check.report.extra
                && check.replicas == [Replica::Valid; 4],
        )?;
        check.verify_observation(v, local, dir)?;
        let (reference, status) = auth(v, dir, Some(&check.pin))?;
        ensure(status == check.replicas)?;
        let mut tails = self.items.iter();
        for (path, size, hash) in signed_files(&reference) {
            let mut file = &dir.read_path(path)?;
            let stamp = Stamp::read(file)?;
            ensure(stamp.len >= size && digest_part(&mut file, size)? == hash)?;
            if stamp.len > size {
                let item = tails.next().ok_or(BAD)?;
                ensure(
                    item.path == path
                        && item.stamp == stamp
                        && item.offset == size
                        && item.prefix == hash
                        && item.size == stamp.len - size,
                )?;
            }
            ensure(Stamp::read(file)? == stamp)?;
        }
        ensure(tails.next().is_none())?;
        check.verify_observation(v, local, dir)
    }

    pub fn discard(
        &self,
        tx: &crate::layout::Transaction<'_>,
        dir: &Directory,
        local: &Directory,
        check: &Check,
        job: Uuid,
    ) -> Result<()> {
        let v = tx.vault();
        self.validate_discard(v, dir, local, check)?;
        let locks = self
            .items
            .iter()
            .map(|item| dir.lock_suffix(&item.path, item.stamp))
            .collect::<Result<Vec<_>>>()?;
        check.verify_observation(v, local, dir)?;
        let pin = &check.pin;
        let progress = format!("{}-{}.scan", pin.vault, pin.model);
        let start = json!({"v":1,"operation":job,"generation":Uuid::now_v7(),"record":pin.record,
            "device":dir.identity().device,"directory":dir.identity().inode,"scanned_windows":0,
            "time":jiff::Timestamp::now().to_string(),"full_pass":false});
        tx.verify()?;
        local.scan_progress(&progress, start.to_string().as_bytes())?;
        tx.discard_event(job, Phase::Intent, pin.model)?;
        #[cfg(test)]
        publish::crash("discard", "intent");
        for (item, locked) in self.items.iter().zip(&locks) {
            tx.verify()?;
            dir.discard_suffix(locked, &item.path, item.stamp, item.offset, |mut file| {
                ensure(
                    digest_part(&mut file, item.offset)? == item.prefix
                        && hex_digest(digest_part(&mut file, item.size)?) == item.sha256,
                )?;
                ensure(local.pin(v.id, pin.model)?.as_ref() == Some(pin))?;
                let (current, status) = auth(v, dir, Some(pin))?;
                ensure(current.pin() == pin && status == check.replicas)?;
                tx.verify()
            })?;
            #[cfg(test)]
            publish::crash("discard", "file");
        }
        #[cfg(test)]
        publish::crash("discard", "before_verify");
        let after = inspect(v, local, dir)?;
        ensure(after.intact() && &after.pin == pin)?;
        tx.verify()?;
        after.record_pass(local)?;
        #[cfg(test)]
        publish::crash("discard", "pass");
        tx.discard_event(job, Phase::Completed, pin.model)?;
        tx.verify()?;
        local.scan_progress(&progress, b"done")
    }
}
