//! Detached data only. The external record's digest must come from the
//! caller, independently of both the record and the supplied plan.
use super::*;
use rlq_vault::fsx::{Object, Stamp};
use std::collections::BTreeMap;

// Short-lived observations. A digest supplied by the operator remains
// mandatory for external receipts. Never serialize local file metadata.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReceiptState {
    local: Option<(Object, Option<Stamp>, Option<Stamp>)>,
    pub(super) external: Option<(Object, Stamp)>,
}
impl ReceiptState {
    pub(super) fn saved_catalogue(mut self, local: &Directory) -> Result<Self> {
        let (home, catalogue, _) = self.local.as_mut().ok_or(Fault::Changed)?;
        if *home != local.identity() {
            return Err(Fault::Changed);
        }
        *catalogue = Some(Stamp::read(&local.read("drives.json")?)?);
        Ok(self)
    }
}
impl Context {
    pub(super) fn receipt_state(&self) -> Result<ReceiptState> {
        let local = if let Some(dir) = self.local(false)? {
            let stamp = |name| {
                optional(dir.read(name))?
                    .as_ref()
                    .map(Stamp::read)
                    .transpose()
                    .map_err(Fault::from)
            };
            Some((
                dir.identity(),
                stamp("drives.json")?,
                stamp("identity.key")?,
            ))
        } else {
            None
        };
        let external = if let Some(path) = &self.engine_evidence {
            let (dir, name) = parent(path)?;
            Some((dir.identity(), Stamp::read(&dir.read(name)?)?))
        } else {
            None
        };
        Ok(ReceiptState { local, external })
    }
    pub(super) fn verify_receipts(&self, v: &Vault, state: &ReceiptState) -> Result<()> {
        if Directory::absolute(&self.vault)?.identity() != v.root.identity()
            || self.receipt_state()? != *state
        {
            return Err(Fault::Changed);
        }
        v.unchanged()?;
        Ok(())
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    version: u8,
    vault: String,
    descriptor: String,
    release: String,
    signer: String,
    pub public_key: String,
    pub receipts: BTreeMap<String, String>,
}
pub(super) struct Export {
    pub dir: Directory,
    pub vault: Uuid,
    pub file: Selection,
    pub peak: u64,
    pub baseline: String,
}
impl Context {
    fn evidence_dir<'a>(&self, path: &'a Path) -> Result<(Directory, &'a str)> {
        let directory = path.parent().ok_or(Fault::Invalid)?;
        separate(directory, &self.vault)?;
        separate(directory, &self.home)?;
        parent(path)
    }
    pub(super) fn recovery_evidence(
        &self,
        v: &Vault,
        catalogue: &Catalogue,
        release: &str,
        signer: &str,
        expected: Option<&str>,
    ) -> Result<Evidence> {
        let vault = v.id.to_string();
        let local = catalogue
            .engine_recovery
            .get(&vault)
            .and_then(|versions| versions.get(release));
        match (&self.engine_evidence, expected) {
            (Some(path), Some(hash)) => {
                let (dir, name) = self.evidence_dir(path)?;
                let file = dir.read(name)?;
                let stamp = rlq_vault::fsx::Stamp::read(&file)?;
                let mut raw = vec![];
                file.take(16385)
                    .read_to_end(&mut raw)
                    .map_err(|_| Fault::Storage)?;
                if raw.len() > 16384
                    || records::digest(&raw) != hash
                    || rlq_vault::fsx::Stamp::read(&dir.read(name)?)? != stamp
                {
                    return Err(Fault::UnknownIdentity);
                }
                let imported: Evidence =
                    serde_json::from_value(records::parse(&raw).map_err(|_| Fault::Damage)?)
                        .map_err(|_| Fault::Damage)?;
                if imported.version != 1
                    || imported.vault != vault
                    || imported.descriptor != v.descriptor_digest()
                    || imported.release != release
                    || imported.signer != signer
                    || local.is_some_and(|r| r != &imported.receipts)
                {
                    return Err(Fault::UnknownIdentity);
                }
                if local.is_some()
                    && self
                        .local(false)?
                        .ok_or(Fault::UnknownIdentity)?
                        .identity_key(false)
                        .map_err(|_| Fault::UnknownIdentity)?
                        .public_key()
                        != imported.public_key
                {
                    return Err(Fault::UnknownIdentity);
                }
                dir.verify()?;
                Ok(imported)
            }
            (None, None) => {
                let receipts = local.ok_or(Fault::UnknownIdentity)?;
                let identity = self
                    .local(false)?
                    .ok_or(Fault::UnknownIdentity)?
                    .identity_key(false)
                    .map_err(|_| Fault::UnknownIdentity)?;
                Ok(Evidence {
                    version: 1,
                    vault,
                    descriptor: v.descriptor_digest().into(),
                    release: release.into(),
                    signer: signer.into(),
                    public_key: identity.public_key(),
                    receipts: receipts.clone(),
                })
            }
            _ => Err(Fault::Invalid),
        }
    }
    pub fn select_engine_export(
        &mut self,
        version: String,
        key: String,
        to: String,
    ) -> Result<Input> {
        let Input::RepairEngine {
            version, signer, ..
        } = self.select_engine_repair(version, key, None, None)?
        else {
            return Err(Fault::Invalid);
        };
        Ok(Input::ExportEngineRecovery {
            version,
            signer,
            to,
        })
    }
    pub(super) fn runtime_export(
        &self,
        input: &Input,
        catalogue: &Catalogue,
        apply: Option<EngineApproval<'_>>,
    ) -> Result<Export> {
        let Input::ExportEngineRecovery {
            version,
            signer,
            to,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            && (!self.offline_desktop() || self.desktop_engine_action.as_deref() != Some(input))
        {
            return Err(Fault::Restricted);
        }
        let path = host_path(to.into())?;
        outside_remembered(catalogue, &path)?;
        let (dir, name) = self.evidence_dir(&path)?;
        dir.require_restore_location(name)
            .map_err(|_| Fault::Invalid)?;
        dir.require_local_write()?;
        if optional(dir.read(name))?.is_some() {
            return Err(Fault::Changed);
        }
        let v = self.open()?;
        let state = self.receipt_state()?;
        let generation = v.generation(&self.vault)?;
        let current = || {
            if let Some(approval) = &apply {
                (approval.verify_profile)()?;
            }
            self.verify_receipts(&v, &state)?;
            generation.verify()?;
            dir.require_restore_location(name)
                .map_err(|_| Fault::Changed)?;
            if self.evidence_dir(&path)?.0.identity() != dir.identity() {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        current()?;
        if apply.is_some() && digest(&self.catalogue()?)? != digest(catalogue)? {
            return Err(Fault::Changed);
        }
        let evidence = self.recovery_evidence(&v, catalogue, version, signer, None)?;
        let audit = self.runtime_repair(
            &Input::RepairEngine {
                version: version.clone(),
                signer: signer.clone(),
                recovery_sha256: None,
            },
            catalogue,
            None,
        )?;
        if audit.vault != v.id || !audit.damage.iter().all(|item| item.intact) {
            return Err(Fault::Damage);
        }
        let bytes = serde_json::to_vec(&evidence).map_err(|_| Fault::Invalid)?;
        if bytes.len() > 16384 {
            return Err(Fault::Invalid);
        }
        let file = Selection {
            path: name.into(),
            size: bytes.len() as u64,
            sha256: records::digest(&bytes),
        };
        let peak = file
            .size
            .checked_next_multiple_of(dir.available()?.0)
            .ok_or(Fault::Invalid)?;
        let baseline = digest(&(&file, audit.baseline))?;
        current()?;
        if let Some(approval) = &apply {
            let p = approval.plan;
            if p.device != dir.identity().device
                || p.directory != dir.identity().inode
                || p.vault_id != Some(v.id.to_string())
                || p.baseline != digest(&(&baseline, catalogue))?
                || p.files.as_slice() != std::slice::from_ref(&file)
                || p.peak_bytes != peak
                || !p.disclosure
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            let result = dir.export_receipts(name, &bytes, || {
                current().map_err(|_| Failure::io(ErrorKind::InvalidData))
            });
            current()?;
            result?;
        }
        Ok(Export {
            dir,
            vault: v.id,
            file,
            peak,
            baseline,
        })
    }
}
