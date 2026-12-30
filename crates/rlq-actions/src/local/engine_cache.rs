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
        finish_removal: bool,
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
            finish_removal,
        })
    }

    pub(super) fn cache_review(
        &self,
        input: &Input,
        apply: Option<(
            EngineApproval<'_>,
            &Catalogue,
            &Directory,
            &rlq_vault::fsx::Writer<'_>,
        )>,
    ) -> Result<Review> {
        let Input::CacheEngine {
            version,
            target,
            signer,
            initialize,
            clear,
            finish_removal,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            && (!self.offline_desktop()
                || self.desktop_engine_action.as_deref() != Some(input)
                || self.engine_evidence.is_some()
                || self.engine_source.is_some()
                || *initialize)
        {
            return Err(Fault::Restricted);
        }
        if !rlq_engine::release::stable_tag(version)
            || (*finish_removal && (!*clear || *initialize))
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
            Some(_) if *finish_removal => {
                CachePlan::preview_new(&source, unit, version, target, key)
            }
            Some(dir) => CachePlan::review(&source, dir, version, target, key),
            None if *initialize => CachePlan::preview_new(&source, unit, version, target, key),
            None => return Err(Fault::Changed),
        }
        .map_err(fault)?;
        if !cache.eligible() {
            return Err(Fault::Unsupported);
        }
        let removal = if *clear {
            if *initialize || (!*finish_removal && !cache.present()) {
                return Err(Fault::Missing);
            }
            let selection = rlq_vault::fsx::CacheRemoval::review(
                &root,
                &cache.name(),
                cache.files(),
                *finish_removal,
            )
            .map_err(|e| {
                if e.0 == ErrorKind::NotFound {
                    Fault::Missing
                } else {
                    Fault::Damage
                }
            })?;
            if let Some((_, stamps)) = cache.duplicate()
                && stamps != selection.files()
            {
                return Err(Fault::Changed);
            }
            Some(selection)
        } else {
            None
        };
        let destination = format!(
            "RELIQUARY_HOME/{}",
            removal
                .as_ref()
                .map_or_else(|| cache.name(), |r| r.destination())
        );
        let mut bytes = 0u64;
        let mut files = Vec::new();
        for (path, (size, sha256)) in cache.files() {
            if removal
                .as_ref()
                .is_some_and(|r| !r.files().contains_key(path))
            {
                continue;
            }
            if !*clear && !cache.present() {
                bytes = bytes.checked_add(*size).ok_or(Fault::Invalid)?
            }
            files.push(Selection {
                path: path.clone(),
                size: *size,
                sha256: sha256.clone(),
            });
        }
        let duplicate = cache
            .duplicate()
            .map(|(id, stamps)| (id.device, id.inode, stamps));
        let obj = source.identity();
        let baseline = digest(&(
            v.descriptor_digest(),
            obj.device,
            obj.inode,
            &cache,
            &files,
            &duplicate,
            &removal,
            cache.originals(),
        ))?;
        let peak = if *clear { 0 } else { cache.peak_bytes() }
            .checked_add(if *initialize { unit } else { 0 })
            .ok_or(Fault::Invalid)?;
        source.verify()?;
        v.unchanged()?;
        if let Some((
            EngineApproval {
                plan: p,
                verify_profile,
                ..
            },
            catalogue,
            locked,
            writer,
        )) = apply
        {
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
            let current = || -> Result<()> {
                verify_profile()?;
                source.verify()?;
                v.unchanged()?;
                if Directory::absolute(&self.vault)?.identity() != v.root.identity()
                    || Directory::absolute(&self.home)?.identity() != locked.identity()
                {
                    return Err(Fault::Changed);
                }
                let now = Timestamp::now().as_second();
                if now < p.created_at || now >= p.expires_at {
                    return Err(Fault::Expired);
                }
                Ok(())
            };
            current()?;
            let stopped = std::cell::Cell::new(None);
            let guard = || {
                current().map_err(|reason| {
                    stopped.set(Some(reason));
                    Failure::io(ErrorKind::Interrupted)
                })
            };
            if let Some(selection) = removal {
                if !p.permanent || p.effect != Effect::Permanent {
                    return Err(Fault::Invalid);
                }
                let removal =
                    selection.apply(writer, &source, cache.originals(), cache.files(), guard);
                removal.map_err(|e| stopped.take().unwrap_or_else(|| e.into()))?;
            } else {
                cache
                    .materialize_guarded(&guard)
                    .map_err(|error| stopped.take().unwrap_or_else(|| fault(error)))?;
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
}
