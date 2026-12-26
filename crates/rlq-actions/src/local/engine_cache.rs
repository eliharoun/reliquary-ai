//! Cache selection is command-scoped. No verifier key is accepted from a plan.
use super::*;
use rlq_engine::archive::stored::{CachePlan, Failure as EngineFailure};

pub(super) fn fault(f: EngineFailure) -> Fault {
    match f {
        EngineFailure::Authentication => Fault::UnknownIdentity,
        EngineFailure::Payload => Fault::Damage,
        EngineFailure::Space => Fault::InsufficientSpace,
    }
}

pub(super) struct Review {
    pub root: Directory,
    pub vault: Uuid,
    pub destination: String,
    pub files: Vec<Selection>,
    pub bytes: u64,
    pub peak: u64,
    pub baseline: String,
}

impl Context {
    pub fn select_engine_cache(
        &mut self,
        version: String,
        target: String,
        key: String,
        clear: bool,
    ) -> Result<Input> {
        if self.caller != "cli"
            || self.kit.is_some()
            || !rlq_engine::release::stable_tag(&version)
            || !rlq_vault::paths::component(&target)
        {
            return Err(Fault::Invalid);
        }
        let public = records::public(&key).map_err(|_| Fault::UnknownIdentity)?;
        let signer = records::digest(public.as_bytes());
        let initialize = self.local(false)?.is_none();
        if clear && initialize {
            return Err(Fault::Missing);
        }
        self.engine_key = Some(key);
        Ok(Input::CacheEngine {
            version,
            target,
            signer,
            initialize,
            clear,
        })
    }

    pub(super) fn cache_review(
        &self,
        input: &Input,
        apply: Option<(&Plan, &Catalogue, &Directory, &rlq_vault::fsx::Writer<'_>)>,
    ) -> Result<Review> {
        let Input::CacheEngine {
            version,
            target,
            signer,
            initialize,
            clear,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            || !rlq_engine::release::stable_tag(version)
            || !rlq_vault::paths::component(target)
        {
            return Err(Fault::Invalid);
        }
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        ) != *signer
        {
            return Err(Fault::UnknownIdentity);
        }
        let v = self.open()?;
        let source = v
            .root
            .child("engines")?
            .child("llama.cpp")?
            .child(version)?
            .child(target)?;
        let root = if *initialize {
            parent(&self.home)?.0
        } else {
            self.local(false)?.ok_or(Fault::Changed)?
        };
        let home = self.local(false)?;
        let unit = root.available()?.0;
        let cache = match &home {
            Some(dir) => CachePlan::review(&source, dir, version, target, key),
            None if *initialize => CachePlan::preview_new(&source, unit, version, target, key),
            None => return Err(Fault::Changed),
        }
        .map_err(fault)?;
        if !cache.eligible() {
            return Err(Fault::Unsupported);
        }
        let destination = format!("RELIQUARY_HOME/{}", cache.name());
        let mut bytes = 0u64;
        let mut files = Vec::new();
        for (path, (size, sha256)) in cache.files() {
            if !cache.present() {
                bytes = bytes.checked_add(*size).ok_or(Fault::Invalid)?
            }
            files.push(Selection {
                path: path.clone(),
                size: *size,
                sha256: sha256.clone(),
            });
        }
        let removal = if *clear {
            if *initialize || !cache.present() {
                return Err(Fault::Missing);
            }
            let folder = root.child(&cache.name())?;
            let id = folder.identity();
            let mut stamps = std::collections::BTreeMap::new();
            for entry in &files {
                stamps.insert(
                    entry.path.clone(),
                    rlq_vault::fsx::Stamp::read(&folder.read_path(&entry.path)?)?,
                );
            }
            folder.verify()?;
            Some((id.device, id.inode, stamps))
        } else {
            None
        };
        let obj = source.identity();
        let baseline = digest(&(
            v.descriptor_digest(),
            obj.device,
            obj.inode,
            &cache,
            &files,
            &removal,
        ))?;
        let peak = cache
            .peak_bytes()
            .checked_add(if *initialize { unit } else { 0 })
            .ok_or(Fault::Invalid)?;
        source.verify()?;
        v.unchanged()?;
        if let Some((p, catalogue, locked, writer)) = apply {
            if home.as_ref().map(Directory::identity) != Some(locked.identity())
                || p.device != root.identity().device
                || p.directory != root.identity().inode
                || p.vault_id != Some(v.id.to_string())
                || p.baseline != digest(&(&baseline, catalogue))?
                || p.destination != destination
                || p.files != files
                || p.copy_bytes != bytes
                || p.peak_bytes != peak
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            if let Some((device, inode, stamps)) = removal {
                if !p.permanent || p.effect != Effect::Permanent {
                    return Err(Fault::Invalid);
                }
                writer.clear_engine_cache(
                    &cache.name(),
                    rlq_vault::fsx::Object { device, inode },
                    &stamps,
                    &source,
                    cache.originals(),
                )?;
            } else {
                cache.materialize().map_err(fault)?;
            }
            source.verify()?;
            v.unchanged()?;
            locked.verify()?;
        }
        Ok(Review {
            root,
            vault: v.id,
            destination,
            files,
            bytes,
            peak,
            baseline,
        })
    }

    pub(super) fn create_cache_home(&self, p: &Plan) -> Result<Directory> {
        let (root, name) = parent(&self.home)?;
        if root.identity().device != p.device || root.identity().inode != p.directory {
            return Err(Fault::Changed);
        }
        let dir = root.mkdir(name)?;
        dir.require_local_write()?;
        Ok(dir)
    }
}
