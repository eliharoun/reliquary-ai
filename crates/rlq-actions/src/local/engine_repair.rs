//! A version is the unit of approval. Authenticate and assess every approved
//! asset set before modifying even the first one.
use super::*;
use engine_cache::fault;
use rlq_engine::archive::stored;
use rlq_vault::{
    disk::assets::{AssetCheck, AssetProof},
    fsx::Phase,
};

pub(super) struct Review {
    pub root: Directory,
    pub vault: Uuid,
    pub peak: u64,
    pub baseline: String,
    pub damage: Vec<EngineDamage>,
    pub protected: std::collections::BTreeSet<String>,
}
struct Component {
    target: String,
    inventory: stored::RepairInventory,
    proof: AssetProof,
    check: AssetCheck,
}

fn with_root<T>(
    version: &Directory,
    name: &str,
    read: impl FnOnce(&Directory) -> Result<T>,
) -> Result<T> {
    if name == "source" {
        read(version)
    } else {
        read(&version.child(name)?)
    }
}
fn members(dir: &Directory, receipts: &std::collections::BTreeMap<String, String>) -> Result<()> {
    if !receipts.contains_key("source") || !(2..=18).contains(&receipts.len()) {
        return Err(Fault::UnknownIdentity);
    }
    let mut count = 1;
    for (name, folder) in dir.entries()? {
        match (name.as_str(), folder) {
            ("source.json" | "source.json.sig" | "source.tar.gz" | "SHA256SUMS", false)
            | ("repair", true) => (),
            (_, true) if name != "source" && receipts.contains_key(&name) => count += 1,
            _ => return Err(Fault::Damage),
        }
    }
    if count != receipts.len() {
        return Err(Fault::Damage);
    }
    dir.verify()?;
    Ok(())
}
impl Context {
    pub fn select_engine_repair(
        &mut self,
        version: String,
        key: String,
        file: Option<PathBuf>,
        recovery_sha256: Option<String>,
    ) -> Result<Input> {
        if self.caller != "cli" || self.kit.is_some() || !rlq_engine::release::stable_tag(&version)
        {
            return Err(Fault::Invalid);
        }
        let public = records::public(&key).map_err(|_| Fault::UnknownIdentity)?;
        self.engine_evidence = match (file, recovery_sha256.as_deref()) {
            (None, None) => None,
            (Some(path), Some(hash)) if crate::catalogue::hex(hash, 64) => Some(host_path(path)?),
            _ => return Err(Fault::Invalid),
        };
        self.engine_key = Some(key);
        Ok(Input::RepairEngine {
            recovery_sha256,
            version,
            signer: records::digest(public.as_bytes()),
        })
    }
    pub(super) fn runtime_repair(
        &self,
        input: &Input,
        catalogue: &Catalogue,
        apply: Option<(EngineApproval<'_>, Uuid, Uuid)>,
    ) -> Result<Review> {
        let Input::RepairEngine {
            version,
            signer,
            recovery_sha256,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        // Removal and export can inspect this exact version but never apply a repair.
        let selected = match self.desktop_engine_action.as_deref() {
            Some(Input::ExportEngineRecovery {
                version: selected,
                signer: expected,
                ..
            })
            | Some(Input::RemoveEngine {
                version: selected,
                signer: expected,
                ..
            }) => {
                apply.is_none()
                    && recovery_sha256.is_none()
                    && version == selected
                    && signer == expected
            }
            Some(action) => action == input,
            None => false,
        };
        if self.caller != "cli"
            && (!self.offline_desktop()
                || !selected
                || self.engine_source.is_some()
                || self.engine_evidence.is_some() != recovery_sha256.is_some())
        {
            return Err(Fault::Restricted);
        }
        if self.kit.is_some() || !rlq_engine::release::stable_tag(version) {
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
        if self.offline_desktop() {
            file_limits::writer(&v)?;
        }
        let state = self.receipt_state()?;
        let current_authority = || {
            if let Some((approval, _, _)) = &apply {
                (approval.verify_profile)()?;
            }
            self.verify_receipts(&v, &state)
        };
        current_authority()?;
        if apply.is_some() && digest(&self.catalogue()?)? != digest(catalogue)? {
            return Err(Fault::Changed);
        }
        let tx = apply
            .as_ref()
            .map(|(_, host, _)| v.writer(*host))
            .transpose()?;
        let evidence =
            self.recovery_evidence(&v, catalogue, version, signer, recovery_sha256.as_deref())?;
        let receipts = &evidence.receipts;
        let host_key = &evidence.public_key;
        let dir = v
            .root
            .child("engines")?
            .child("llama.cpp")?
            .child(version)?;
        members(&dir, receipts)?;
        let mut parts = vec![];
        let mut damage = vec![];
        let mut protected = std::collections::BTreeSet::new();
        let mut peak = 0u64;
        let mut commit = None;
        for (name, receipt) in receipts {
            let part = with_root(&dir, name, |root| {
                let inventory =
                    stored::repair_inventory(root, version, name, key).map_err(fault)?;
                let scope = engine_add::recovery_scope(
                    &v,
                    version,
                    signer,
                    name,
                    &inventory.manifest_sha256,
                )?;
                let proof = inventory
                    .assets
                    .authenticate_receipt(&scope, receipt, host_key)
                    .map_err(|_| Fault::UnknownIdentity)?;
                let check = inventory
                    .assets
                    .assess(root, &proof)
                    .map_err(stored::Failure::from)
                    .map_err(fault)?;
                Ok(Component {
                    target: name.clone(),
                    inventory,
                    proof,
                    check,
                })
            })?;
            if commit.as_ref().is_some_and(|s| s != &part.inventory.commit)
                || (apply.is_some() && !part.check.repairable())
            {
                return Err(Fault::Damage);
            }
            commit = Some(part.inventory.commit.clone());
            peak = peak
                .checked_add(part.check.peak_bytes)
                .ok_or(Fault::Invalid)?;
            let r = &part.check.report;
            damage.push(EngineDamage {
                target: name.clone(),
                intact: part.check.intact(),
                repairable: part.check.repairable(),
                deficit: r.deficit,
                long_files: r.long_files,
                differing_files: r.differing_files,
                damaged_blocks: r.damaged_blocks,
                damaged_recovery: r.damaged_recovery,
                valid_indexes: r.index_valid,
                sums_match: r.sums_match,
                lengths_changed: r.lengths_changed,
                recovery_length_changed: r.recovery_length_changed,
                manifest_sha256: part.inventory.manifest_sha256.clone(),
            });
            if part.check.intact() {
                let (prefix, manifest) = if name == "source" {
                    (String::new(), "source.json")
                } else {
                    (format!("{name}/"), "engine.json")
                };
                protected.insert(format!("{prefix}{manifest}"));
                protected.insert(format!("{prefix}{manifest}.sig"));
                protected.extend(part.check.paths().map(|p| format!("{prefix}{p}")));
            }
            parts.push(part);
        }
        if damage.iter().any(|d| !d.repairable) {
            peak = 0;
        }
        let observations = parts
            .iter()
            .map(|p| &p.check.observation)
            .collect::<Vec<_>>();
        let baseline = digest(&(
            v.descriptor_digest(),
            host_key,
            &damage,
            observations,
            // Keep the physical record binding inside the private digest.
            // Even an identical replacement needs a fresh review.
            self.engine_evidence.as_ref().zip(state.external),
        ))?;
        members(&dir, receipts)?;
        current_authority()?;
        if let (Some((approval, _, id)), Some(tx)) = (apply.as_ref(), tx.as_ref()) {
            let id = *id;
            let p = approval.plan;
            if p.vault_id != Some(v.id.to_string())
                || p.device != dir.identity().device
                || p.directory != dir.identity().inode
                || p.baseline != digest(&(&baseline, catalogue))?
                || p.peak_bytes != peak
                || p.engine_damage != damage
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            let (unit, free) = dir.available()?;
            rlq_vault::fsx::space([peak], unit, free, false)
                .map_err(|_| Fault::InsufficientSpace)?;
            current_authority()?;
            tx.record(id, Phase::Intent, "engines_repair")?;
            for part in parts {
                if part.check.intact() {
                    continue;
                }
                current_authority()?;
                tx.verify()?;
                with_root(&dir, &part.target, |root| {
                    let current = stored::repair_inventory(root, version, &part.target, key)
                        .map_err(fault)?;
                    if current.manifest_sha256 != part.inventory.manifest_sha256 {
                        return Err(Fault::Changed);
                    }
                    let result =
                        part.inventory
                            .assets
                            .repair(root, &part.proof, &part.check, tx, || {
                                current_authority().map_err(|_| Failure::io(ErrorKind::InvalidData))
                            });
                    current_authority()?;
                    result.map_err(stored::Failure::from).map_err(fault)
                })?;
            }
            members(&dir, receipts)?;
            for item in &damage {
                let current = if item.target == "source" {
                    stored::verify_source(&dir, version, key)
                        .map_err(fault)?
                        .manifest_sha256
                } else {
                    let root = dir.child(&item.target)?;
                    stored::verified_manifest(&root, version, &item.target, key).map_err(fault)?
                };
                if current != item.manifest_sha256 {
                    return Err(Fault::Changed);
                }
            }
            members(&dir, receipts)?;
            tx.verify()?;
            current_authority()?;
            tx.record(id, Phase::Completed, "engines_repair")?;
        }
        Ok(Review {
            protected,
            root: dir,
            vault: v.id,
            peak,
            baseline,
            damage,
        })
    }
}
