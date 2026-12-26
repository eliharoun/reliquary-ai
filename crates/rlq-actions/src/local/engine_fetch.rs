//! Fetch a signed external input set. Installation needs its own offline approval.
use super::*;
use engine_cache::fault;
use rlq_engine::{
    archive::stored::FetchSet,
    release::{Comparison, Release},
};
use rlq_source::hub;

pub(super) struct Fetch {
    pub root: Directory,
    pub vault: Uuid,
    pub files: Vec<Selection>,
    pub download: u64,
    pub copies: u64,
    pub peak: u64,
    pub baseline: String,
}

fn publisher(version: &str, set: &FetchSet) -> Result<(Vec<String>, Option<String>)> {
    let bytes = hub::llama_release(false).map_err(crate::remote::fault)?;
    let release = Release::read(&bytes).map_err(|_| Fault::Damage)?;
    if release.tag_name != version {
        return Err(Fault::Unsupported);
    }
    let inv = release.inventory(true).map_err(|e| match e {
        rlq_engine::release::Error::Unstable => Fault::Unsupported,
        _ => Fault::Damage,
    })?;
    if release.target_commitish != set.commit {
        return Err(Fault::EngineConflict);
    }
    let annotation = hub::llama_tag(false, version, &set.commit).map_err(crate::remote::fault)?;
    let mut gaps = vec![];
    for entry in &set.archives {
        if let Some(id) = &entry.target {
            match inv
                .compare_record(id, &entry.name, entry.bytes, &entry.sha256)
                .map_err(|_| Fault::EngineConflict)?
            {
                Comparison::Sha256Matched => continue,
                Comparison::Unlisted => return Err(Fault::Unsupported),
                Comparison::NoDigest => (),
            }
        }
        gaps.push(entry.name.clone());
    }
    Ok((gaps, annotation))
}

impl Context {
    fn fetch_allowed(&self) -> Result<()> {
        if self.caller != "cli" || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        if self.offline {
            return Err(Fault::Offline);
        }
        Ok(())
    }
    pub fn select_engine_fetch(&mut self, request: EngineRequest, to: String) -> Result<Input> {
        self.fetch_allowed()?;
        let EngineRequest {
            version,
            key,
            from,
            target,
            all,
        } = request;
        if !rlq_engine::release::stable_tag(&version) {
            return Err(Fault::Invalid);
        }
        let path = host_path(from.ok_or(Fault::Invalid)?)?;
        self.fetch_dirs(&path, &to)?;
        let signer = records::digest(
            records::public(&key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        );
        let dir = Directory::absolute(&path)?;
        let set = FetchSet::review(&dir, &version, &key, all, target.as_deref()).map_err(fault)?;
        let (missing_digests, annotation) = publisher(&version, &set)?;
        self.engine_source = Some(path);
        self.engine_key = Some(key);
        Ok(Input::FetchEngine {
            version,
            commit: set.commit,
            signer,
            target,
            all,
            to,
            missing_digests,
            annotation,
        })
    }

    fn fetch_dirs(&self, path: &Path, to: &str) -> Result<(Directory, String)> {
        let dst = host_path(to.into())?;
        let root = dst.parent().ok_or(Fault::Invalid)?;
        separate(path, root)?;
        for reserved in [&self.vault, &self.home] {
            separate(path, reserved)?;
            separate(root, reserved)?;
        }
        let (dir, name) = parent(&dst)?;
        dir.require_local_write()?;
        if dir
            .entries()?
            .iter()
            .any(|(entry, _)| entry.eq_ignore_ascii_case(name))
        {
            return Err(Fault::Changed);
        }
        Ok((dir, name.into()))
    }

    pub(super) fn fetch_review(
        &self,
        input: &Input,
        catalogue: &Catalogue,
        apply: Option<&Plan>,
    ) -> Result<Fetch> {
        self.fetch_allowed()?;
        let Input::FetchEngine {
            version,
            signer,
            target,
            all,
            to,
            commit,
            missing_digests,
            annotation,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        ) != *signer
        {
            return Err(Fault::UnknownIdentity);
        }
        let path = self.engine_source.as_ref().ok_or(Fault::Invalid)?;
        let (root, name) = self.fetch_dirs(path, to)?;
        let v = self.open()?;
        let dir = Directory::absolute(path)?;
        let set = FetchSet::review(&dir, version, key, *all, target.as_deref()).map_err(fault)?;
        if set.commit != *commit {
            return Err(Fault::Changed);
        }
        let (gaps, tag) = publisher(version, &set)?;
        if gaps != *missing_digests || tag != *annotation {
            return Err(Fault::Changed);
        }
        let (unit, free) = root.available()?;
        let mut sizes = vec![];
        let mut files = vec![];
        let mut copies = 0u64;
        let mut download = 0u64;
        for entry in &set.archives {
            sizes.push(unit);
            let prefix = entry
                .target
                .as_ref()
                .map(|id| format!("{id}/"))
                .unwrap_or_default();
            for (file, data) in entry.records() {
                let size = data.len() as u64;
                copies = copies.checked_add(size).ok_or(Fault::Invalid)?;
                sizes.push(size);
                files.push(Selection {
                    path: format!("{prefix}{file}"),
                    size,
                    sha256: records::digest(data),
                });
            }
            download = download.checked_add(entry.bytes).ok_or(Fault::Invalid)?;
            sizes.push(entry.bytes);
            files.push(Selection {
                path: format!("{prefix}{}", entry.name),
                size: entry.bytes,
                sha256: entry.sha256.clone(),
            });
        }
        let peak = rlq_vault::fsx::space(sizes, unit, free, false)
            .map_err(|_| Fault::InsufficientSpace)?
            - (2 << 30);
        let baseline = digest(&(
            input,
            path,
            dir.identity().device,
            dir.identity().inode,
            v.descriptor_digest(),
            &files,
        ))?;
        dir.verify()?;
        root.verify()?;
        v.unchanged()?;
        if let Some(p) = apply {
            if p.baseline != digest(&(&baseline, catalogue))?
                || p.device != root.identity().device
                || p.directory != root.identity().inode
                || p.vault_id != Some(v.id.to_string())
                || p.files != files
                || p.download_bytes != download
                || p.copy_bytes != copies
                || p.peak_bytes != peak
                || !p.network
                || p.execution
                || p.offline
                || !p.trust_change
                || p.destination != *to
            {
                return Err(Fault::Changed);
            }
            let current = || {
                hub::poll().map_err(crate::remote::fault)?;
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                v.unchanged()?;
                root.verify()?;
                Ok(())
            };
            current()?;
            let tmp = format!(".fetch-{}.partial", Uuid::now_v7());
            let stage = root.mkdir(&tmp)?;
            stage.require_local_write()?;
            for entry in &set.archives {
                current()?;
                let child;
                let dest = if let Some(id) = &entry.target {
                    child = stage.mkdir(id)?;
                    &child
                } else {
                    &stage
                };
                dest.require_local_write()?;
                for (file, data) in entry.records() {
                    dest.put_new(file, data)?;
                }
                let mut sink = dest.private_member(&entry.name, entry.bytes)?;
                let mut failed = None;
                let result = hub::llama_archive(
                    self.offline,
                    version,
                    commit,
                    &entry.name,
                    entry.bytes,
                    &entry.sha256,
                    |offset, bytes| {
                        if Timestamp::now().as_second() >= p.expires_at {
                            failed = Some(Fault::Expired);
                            return Err(rlq_source::Error::Cancelled);
                        }
                        sink.append(offset, bytes).map_err(|e| {
                            failed = Some(e.into());
                            rlq_source::Error::Storage
                        })
                    },
                );
                if let Some(error) = failed {
                    return Err(error);
                }
                result.map_err(crate::remote::fault)?;
                sink.finish()?;
            }
            set.audit(&stage, &root, version, key).map_err(fault)?;
            current()?;
            root.promote(&tmp, stage.identity(), &root, &name)?;
            let published = root.child(&name)?;
            if published.identity() != stage.identity() {
                return Err(Fault::Changed);
            }
            set.audit(&published, &root, version, key).map_err(fault)?;
        }
        Ok(Fetch {
            root,
            vault: v.id,
            files,
            download,
            copies,
            peak,
            baseline,
        })
    }
}
