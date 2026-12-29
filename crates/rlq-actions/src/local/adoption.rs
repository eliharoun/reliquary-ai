//! Rebuild one local model pin without a signer or a write to the vault.
use super::*;

pub(super) struct Review {
    pub destination: Directory,
    pub registration: Remembered,
    pub details: Adoption,
    pub pin: records::Pin,
    pub baseline: String,
    proof: disk::Proof,
    evidence: Directory,
    evidence_path: PathBuf,
    generation: rlq_vault::layout::Generation,
    vault: Vault,
    dir: Directory,
    checked: Check,
}

impl Review {
    pub fn publish(&self, local: &Directory, authorize: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut denied = None;
        let result = self.proof.publish_adoption(
            local,
            &self.vault,
            &self.dir,
            &self.evidence,
            &self.checked,
            || {
                self.generation.verify()?;
                let invalid = Failure::io(ErrorKind::InvalidData);
                if Directory::absolute(&self.evidence_path)?.identity() != self.evidence.identity()
                {
                    return Err(invalid);
                }
                authorize().map_err(|fault| {
                    denied = Some(fault);
                    invalid
                })
            },
        );
        result.map_err(|error| {
            denied.unwrap_or_else(|| {
                if error.0 == ErrorKind::InvalidData {
                    Fault::Changed
                } else {
                    error.into()
                }
            })
        })
    }
}

impl Context {
    pub fn select_adoption(
        &self,
        model: String,
        evidence: String,
        identity_sha256: String,
    ) -> Result<Input> {
        Ok(Input::Adopt {
            initialize: self.local(false)?.is_none(),
            model,
            evidence,
            identity_sha256,
        })
    }

    pub(super) fn adoption(&self, input: &Input, catalogue: &Catalogue) -> Result<Review> {
        let Input::Adopt {
            initialize,
            model,
            evidence,
            identity_sha256,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            && (!self.offline_desktop()
                || *initialize
                || self.desktop_adoption.as_deref() != Some(input))
        {
            return Err(Fault::Restricted);
        }
        let mid = records::id(model).map_err(|_| Fault::Invalid)?;
        validate_identity_digest(identity_sha256)?;
        // Desktop can only restore trust on an already registered drive.
        // Hold its binding across the full scan and repeat on every replan.
        let connected = if self.offline_desktop() {
            let id = self.open()?.id.to_string();
            let known = self.raw_catalogue()?;
            if known.vault_trash.contains_key(&id) || !known.drives.contains_key(&id) {
                return Err(Fault::Missing);
            }
            if known.pending.contains_key(&id) || known.retiring.contains_key(&id) {
                return Err(Fault::Changed);
            }
            self.local(false)?.ok_or(Fault::Changed)?.local_id(false)?;
            let drive = ConnectedVault::inspect(&known, &id)?;
            if drive.path != self.vault {
                return Err(Fault::Changed);
            }
            Some(drive)
        } else {
            None
        };
        let path = host_path(evidence.into())?;
        separate(&path, &self.vault)?;
        separate(&path, &self.home)?;
        let folder = Directory::absolute(&path)?;
        let proof = disk::Proof::read(&folder).map_err(evidence_error)?;
        if proof.pin.model != mid || proof.identity_sha256 != *identity_sha256 {
            return Err(Fault::Damage);
        }
        let v = self.open()?;
        let generation = v.generation(&self.vault)?;
        let mut models = self.list()?;
        let inventory = digest(&models)?;
        let m = models
            .iter_mut()
            .find(|m| m.id == *model)
            .ok_or(Fault::Missing)?;
        let (group, leaf) = m.location.split_once('/').ok_or(Fault::Damage)?;
        let dir = v.models.child(group)?.child(leaf)?;
        if v.id != proof.pin.vault || m.id != *model || m.content_id != proof.pin.content {
            return Err(Fault::Damage);
        }
        if m.confirmed {
            return Err(Fault::Changed);
        }
        if let Some(known) = catalogue.drives.get(&v.id.to_string())
            && known
                .models
                .iter()
                .any(|previous| previous.id == m.id && previous.content_id != m.content_id)
        {
            return Err(Fault::Damage);
        }
        let destination = if *initialize {
            parent(&self.home)?.0
        } else {
            self.local(false)?.ok_or(Fault::Changed)?
        };
        if let Some(local) = self.local(false)? {
            if local.identity().device != destination.identity().device
                || local.pin(v.id, mid)?.is_some()
            {
                return Err(Fault::Changed);
            }
            // A leftover pass or fault for a different record is a conflict.
            disk::check_history(&local, &proof.pin).map_err(evidence_error)?;
        }
        let check = proof
            .inspect_adoption(identity_sha256, &v, &dir)
            .map_err(evidence_error)?;
        let evidence_id = folder.identity();
        let root = v.root.identity();
        let baseline = digest(&(
            v.descriptor_digest(),
            root.device,
            root.inode,
            evidence_id.device,
            evidence_id.inode,
            proof.observation(&folder).map_err(evidence_error)?,
            dir.identity().device,
            dir.identity().inode,
            inventory,
            &check.observation,
        ))?;
        folder.verify()?;
        if Directory::absolute(&path)?.identity() != evidence_id
            || disk::Proof::read(&folder)
                .map_err(evidence_error)?
                .identity_sha256
                != *identity_sha256
        {
            return Err(Fault::Changed);
        }
        if let Some(drive) = connected
            && (drive.id != v.id.to_string() || drive.confirm(&self.home)? != self.vault)
        {
            return Err(Fault::Changed);
        }
        generation.verify().map_err(|_| Fault::Changed)?;
        m.confirmed = true;
        let registration = Remembered {
            label: v.label.clone(),
            descriptor: Some(v.descriptor_digest().into()),
            path: self.vault.to_str().ok_or(Fault::Invalid)?.into(),
            seen: Timestamp::now().as_second(),
            key: v.public_key.clone(),
            device: root.device,
            independent: None,
            models,
        };
        Ok(Review {
            destination,
            registration,
            baseline,
            details: Adoption {
                fingerprint: proof.pin.fingerprint.clone(),
                record: proof.pin.record.clone(),
                content_id: proof.pin.content.clone(),
                source_vault: self.vault.to_str().ok_or(Fault::Invalid)?.into(),
            },
            pin: proof.pin.clone(),
            proof,
            evidence: folder,
            evidence_path: path,
            generation,
            vault: v,
            dir,
            checked: check,
        })
    }
}
