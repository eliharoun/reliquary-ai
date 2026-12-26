//! Permanent removal is CLI-only and uses the installation receipts.
//! Never infer ownership from the directory name or a detached plan.
use super::*;

pub(super) struct Review {
    pub root: Directory,
    pub files: Vec<Selection>,
    pub vault: Uuid,
    pub baseline: String,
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
        apply: Option<(&Plan, Uuid, Uuid, &Directory)>,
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
            || self.kit.is_some()
            || self.engine_evidence.is_some()
            || !rlq_engine::release::stable_tag(version)
        {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        let vault = v.id.to_string();
        let known = catalogue.drives.get(&vault).ok_or(Fault::UnknownIdentity)?;
        if known.key != v.public_key
            || known.descriptor.as_deref() != Some(v.descriptor_digest())
            || catalogue.retiring.contains_key(&vault)
            || catalogue.pending.contains_key(&vault)
        {
            return Err(Fault::Changed);
        }
        let tx = apply.map(|(_, host, _, _)| v.writer(host)).transpose()?;
        let mut target = disk::RuntimeRemoval::capture(&v, version)?;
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
        let files = target
            .selection(&verified.root, &verified.protected)?
            .into_iter()
            .map(|(path, (size, sha256))| Selection { path, size, sha256 })
            .collect::<Vec<_>>();
        let baseline = digest(&(target.binding()?, verified.baseline, &files))?;
        v.unchanged()?;
        if let (Some((p, _, id, local)), Some(tx)) = (apply, tx.as_ref()) {
            if !p.permanent
                || p.effect != Effect::Permanent
                || p.confirmation()? != version
                || p.files != files
                || p.vault_id.as_ref() != Some(&vault)
                || p.baseline != digest(&(&baseline, &*catalogue))?
                || p.device != verified.root.identity().device
                || p.directory != verified.root.identity().inode
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            target.apply(&v, tx, id, *release_retention, || {
                let versions = catalogue
                    .engine_recovery
                    .get_mut(&vault)
                    .ok_or(Failure(ErrorKind::InvalidData))?;
                versions
                    .remove(version)
                    .ok_or(Failure(ErrorKind::InvalidData))?;
                if versions.is_empty() {
                    catalogue.engine_recovery.remove(&vault);
                }
                persist_catalogue(local, catalogue).map_err(|_| Failure(ErrorKind::InvalidData))
            })?;
        }
        Ok(Review {
            root: verified.root,
            vault: v.id,
            files,
            baseline,
        })
    }
}
