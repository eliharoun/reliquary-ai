//! A local ticket authenticates interrupted work, never permission to resume it.
use super::*;
use rlq_vault::kit::Media;

pub(super) struct Review {
    pub root: Directory,
    pub destination: String,
    pub detail: KitRemovalPlan,
    pub files: Vec<Selection>,
    pub vault: Uuid,
    pub baseline: String,
}

fn fingerprint(key: &str) -> Result<String> {
    Ok(records::digest(
        records::public(key)
            .map_err(|_| Fault::UnknownIdentity)?
            .as_bytes(),
    ))
}

impl Context {
    pub fn select_kit_removal(&mut self, id: String, key: String) -> Result<Input> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.kit_removal_input(id, key)
    }

    pub(super) fn kit_removal_input(&mut self, id: String, key: String) -> Result<Input> {
        validate_identity_digest(&id)?;
        if self.kit.is_some() {
            return Err(Fault::Invalid);
        }
        let signer = fingerprint(&key)?;
        self.removal_key = Some((id.clone(), key));
        Ok(Input::RemoveKit { id, signer })
    }

    // Return identifiers only. The catalogue by itself cannot prove that
    // any files remain or belong to the selected vault.
    pub(super) fn pending_kits(&self, v: &Vault) -> Result<Vec<String>> {
        let mut c = self.raw_catalogue()?;
        let ids: Vec<_> = c
            .kit_removals
            .remove(&v.id.to_string())
            .unwrap_or_default()
            .into_keys()
            .collect();
        if ids.len() > 256 || ids.iter().any(|id| validate_identity_digest(id).is_err()) {
            return Err(Fault::Damage);
        }
        Ok(ids)
    }

    pub(super) fn kit_removal(
        &self,
        input: &Input,
        catalogue: &mut Catalogue,
        apply: Option<(EngineApproval<'_>, Uuid, Uuid, &Directory)>,
    ) -> Result<Review> {
        let Input::RemoveKit { id, signer } = input else {
            return Err(Fault::Invalid);
        };
        if (self.caller != "cli" && !self.offline_desktop()) || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let (selected, key) = self.removal_key.as_ref().ok_or(Fault::Invalid)?;
        if selected != id || fingerprint(key)? != *signer {
            return Err(Fault::UnknownIdentity);
        }
        let v = self.open()?;
        file_limits::writer(&v)?;
        let vault = v.id.to_string();
        let known = catalogue.drives.get(&vault).ok_or(Fault::UnknownIdentity)?;
        if known.descriptor.as_deref() != Some(v.descriptor_digest())
            || known.key != v.public_key
            || catalogue.vault_trash.contains_key(&vault)
            || catalogue.retiring.contains_key(&vault)
            || catalogue.pending.contains_key(&vault)
            || digest(&self.raw_catalogue()?)? != digest(catalogue)?
        {
            return Err(Fault::Changed);
        }
        let receipts = std::cell::Cell::new(self.receipt_state()?);
        let home = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let identity = home.identity_key(false).map_err(kit_identity_error)?;
        let invalid = |_| Failure::io(ErrorKind::InvalidData);
        let verify = || {
            let (approval, _, _, _) = apply.as_ref().ok_or(Failure::io(ErrorKind::InvalidData))?;
            let now = Timestamp::now().as_second();
            if !(approval.plan.created_at..approval.plan.expires_at).contains(&now) {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            (approval.verify_profile)().map_err(invalid)?;
            self.verify_receipts(&v, &receipts.get()).map_err(invalid)
        };
        let tx = apply
            .as_ref()
            .map(|(_, host, _, _)| v.guarded_writer(*host, &verify))
            .transpose()?;
        let ids = Media::installed_ids(&v.recovery).map_err(kit_identity_error)?;
        let pending = catalogue.kit_removals.get(&vault).and_then(|m| m.get(id));
        if pending.is_none() {
            if !ids.contains(id) {
                return Err(Fault::Missing);
            }
            if self.pending_kits(&v)?.len() >= 256 {
                return Err(Fault::Restricted);
            }
        }
        let target = disk::KitRemoval::review(&v, id, key, pending.map(String::as_str), &identity)
            .map_err(kit_identity_error)?;
        let files: Vec<_> = target
            .files()
            .iter()
            .map(|(path, (size, sha256))| Selection {
                path: path.clone(),
                size: *size,
                sha256: sha256.clone(),
            })
            .collect();
        let detail = KitRemovalPlan {
            last: ids.iter().all(|other| other == id),
            staged: target.staged().is_some(),
        };
        let destination = match target.staged() {
            Some(op) => format!("VAULT/.reliquary/staging/remove-kit-{op}"),
            None => format!("VAULT/recovery/kit-{id}"),
        };
        let baseline = digest(&(target.binding()?, &ids, &files))?;
        if Media::installed_ids(&v.recovery)? != ids {
            return Err(Fault::Changed);
        }
        self.verify_receipts(&v, &receipts.get())?;
        if let (Some((approval, _, operation, local)), Some(tx)) = (apply.as_ref(), tx.as_ref()) {
            let p = approval.plan;
            let root = v.recovery.identity();
            if p.confirmation()? != id
                || p.files != files
                || p.kit_removal.as_ref() != Some(&detail)
                || p.destination != destination
                || p.vault_id.as_ref() != Some(&vault)
                || p.baseline != digest(&(&baseline, &*catalogue))?
                || (p.device, p.directory) != (root.device, root.inode)
                || home.identity() != local.identity()
                || local.identity_key(false)?.public_key() != identity.public_key()
            {
                return Err(Fault::Changed);
            }
            let save = |c: &Catalogue| -> Result<()> {
                tx.verify()?;
                persist_catalogue(local, c)?;
                receipts.set(receipts.get().saved_catalogue(local)?);
                if digest(&read_catalogue(local)?)? != digest(c)? {
                    return Err(Fault::Changed);
                }
                tx.verify()?;
                Ok(())
            };
            if !detail.staged {
                let ticket = target.ticket(&v, *operation, &identity)?;
                catalogue
                    .kit_removals
                    .entry(vault.clone())
                    .or_default()
                    .insert(id.clone(), ticket);
                save(catalogue)?;
            }
            if Media::installed_ids(&v.recovery)? != ids {
                return Err(Fault::Changed);
            }
            target.apply_as(&v, tx, *operation, &self.caller)?;
            let pending = catalogue
                .kit_removals
                .get_mut(&vault)
                .ok_or(Fault::Changed)?;
            pending.remove(id).ok_or(Fault::Changed)?;
            if pending.is_empty() {
                catalogue.kit_removals.remove(&vault);
            }
            save(catalogue)?;
        }
        drop(tx);
        Ok(Review {
            root: v.recovery,
            vault: v.id,
            destination,
            files,
            baseline,
            detail,
        })
    }
}
