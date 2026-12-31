//! Permanent removal uses the installation receipts.
//! Never infer ownership from the directory name or a detached plan.
use super::*;

pub(super) struct Review {
    pub root: Directory,
    pub cleanup: Option<String>,
    pub files: Vec<Selection>,
    pub vault: Uuid,
    pub baseline: String,
    pub dependent_kits: Vec<String>,
}
enum Target {
    Installed(disk::RuntimeRemoval),
    Staged(disk::RuntimeCleanup),
}

fn retire(catalogue: &mut Catalogue, vault: &str, version: &str) {
    if let Some(versions) = catalogue.engine_recovery.get_mut(vault) {
        versions.remove(version);
        if versions.is_empty() {
            catalogue.engine_recovery.remove(vault);
        }
    }
}
impl Context {
    pub fn select_engine_removal(
        &mut self,
        version: String,
        key: String,
        release_retention: bool,
    ) -> Result<Input> {
        let Input::RepairEngine {
            version, signer, ..
        } = self.select_engine_repair(version, key, None, None)?
        else {
            return Err(Fault::Invalid);
        };
        Ok(Input::RemoveEngine {
            version,
            signer,
            release_retention,
        })
    }
    pub(super) fn runtime_removal(
        &self,
        input: &Input,
        catalogue: &mut Catalogue,
        apply: Option<(EngineApproval<'_>, Uuid, Uuid, &Directory)>,
    ) -> Result<Review> {
        let Input::RemoveEngine {
            version,
            signer,
            release_retention,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            && (!self.offline_desktop()
                || self.desktop_engine_action.as_deref() != Some(input)
                || self.engine_source.is_some())
        {
            return Err(Fault::Restricted);
        }
        if self.kit.is_some()
            || self.engine_evidence.is_some()
            || !rlq_engine::release::stable_tag(version)
        {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        if self.offline_desktop() {
            file_limits::writer(&v)?;
        }
        let vault = v.id.to_string();
        let known = catalogue.drives.get(&vault).ok_or(Fault::UnknownIdentity)?;
        if known.key != v.public_key
            || known.descriptor.as_deref() != Some(v.descriptor_digest())
            || catalogue.retiring.contains_key(&vault)
            || catalogue.pending.contains_key(&vault)
        {
            return Err(Fault::Changed);
        }
        let receipts = std::cell::Cell::new(self.receipt_state()?);
        let invalid = |_| Failure::io(ErrorKind::InvalidData);
        let verify = || {
            let (approval, _, _, _) = apply.as_ref().ok_or(Failure::io(ErrorKind::InvalidData))?;
            (approval.verify_profile)().map_err(invalid)?;
            self.verify_receipts(&v, &receipts.get()).map_err(invalid)
        };
        if apply.is_some() && digest(&self.catalogue()?)? != digest(catalogue)? {
            return Err(Fault::Changed);
        }
        let tx = apply
            .as_ref()
            .map(|(_, host, _, _)| v.guarded_writer(*host, &verify))
            .transpose()?;
        let home = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let identity = home.identity_key(false)?;
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        ) != *signer
        {
            return Err(Fault::UnknownIdentity);
        }
        let pending = catalogue
            .engine_removals
            .get(&vault)
            .and_then(|m| m.get(version));
        let staged = match pending {
            Some(raw) => disk::RuntimeCleanup::review(&v, &home, version, signer, raw, &identity)?,
            None => None,
        };
        let (target, root, cleanup, selected, proof) = if let Some(staged) = staged {
            if staged.retained() && !release_retention {
                return Err(Fault::EngineRetained);
            }
            let op = staged.operation();
            let root = staged.anchor(&v)?;
            let path = format!("VAULT/.reliquary/staging/remove-engine-{op}");
            let files = staged.files().clone();
            let proof = staged.binding()?;
            (Target::Staged(staged), root, Some(path), files, proof)
        } else {
            let mut target = disk::RuntimeRemoval::capture(&v, &home, version)?;
            if target.retained() && !release_retention {
                return Err(Fault::EngineRetained);
            }
            let verified = self.runtime_repair(
                &Input::RepairEngine {
                    version: version.clone(),
                    signer: signer.clone(),
                    recovery_sha256: None,
                },
                catalogue,
                None,
            )?;
            if verified.vault != v.id || verified.damage.iter().any(|d| !d.intact) {
                return Err(Fault::Damage);
            }
            let selected = target.selection(&verified.root, &verified.protected)?;
            let proof = digest(&(target.binding()?, verified.baseline))?;
            (
                Target::Installed(target),
                verified.root,
                None,
                selected,
                proof,
            )
        };
        let dependent_kits = match &target {
            Target::Installed(runtime) => runtime.dependent_kits(&v)?,
            Target::Staged(cleanup) => cleanup.dependent_kits(&v)?,
        };
        let files = selected
            .into_iter()
            .map(|(path, (size, sha256))| Selection { path, size, sha256 })
            .collect::<Vec<_>>();
        let baseline = digest(&(proof, identity.public_key(), &files))?;
        v.unchanged()?;
        if let (Some((approval, _, id, local)), Some(tx)) = (apply.as_ref(), tx.as_ref()) {
            let p = approval.plan;
            let id = *id;
            tx.verify()?;
            let save = |current: &Catalogue| -> Result<()> {
                tx.verify()?;
                (approval.persist)(current)?;
                receipts.set(receipts.get().saved_catalogue(local)?);
                if digest(&read_catalogue(local)?)? != digest(current)? {
                    return Err(Fault::Changed);
                }
                tx.verify()?;
                Ok(())
            };
            if !p.permanent
                || p.effect != Effect::Permanent
                || p.confirmation()? != version
                || p.files != files
                || p.dependent_kits != dependent_kits
                || p.vault_id.as_ref() != Some(&vault)
                || p.baseline != digest(&(&baseline, &*catalogue))?
                || p.device != root.identity().device
                || p.directory != root.identity().inode
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            if home.identity() != local.identity()
                || local.identity_key(false)?.public_key() != identity.public_key()
            {
                return Err(Fault::Changed);
            }
            match target {
                Target::Installed(target) => {
                    let ticket = target.ticket(&v, id, signer, &identity)?;
                    catalogue
                        .engine_removals
                        .entry(vault.clone())
                        .or_default()
                        .insert(version.clone(), ticket);
                    save(catalogue)?;
                    target.apply(&v, tx, id, *release_retention, || {
                        retire(catalogue, &vault, version);
                        save(catalogue).map_err(invalid)
                    })?;
                }
                Target::Staged(target) => {
                    target.apply(&v, tx, id, *release_retention, || {
                        retire(catalogue, &vault, version);
                        save(catalogue).map_err(invalid)
                    })?;
                }
            }
            tx.verify()?;
            let pending = catalogue
                .engine_removals
                .get_mut(&vault)
                .ok_or(Fault::Changed)?;
            pending.remove(version).ok_or(Fault::Changed)?;
            if pending.is_empty() {
                catalogue.engine_removals.remove(&vault);
            }
            save(catalogue)?;
        }
        Ok(Review {
            root,
            cleanup,
            vault: v.id,
            files,
            baseline,
            dependent_kits,
        })
    }
}
