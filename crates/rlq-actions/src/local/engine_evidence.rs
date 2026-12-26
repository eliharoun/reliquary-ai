//! Detached data only. The external record's digest must come from the
//! caller, independently of both the record and the supplied plan.
use super::*;
use std::collections::BTreeMap;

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
        apply: Option<&Plan>,
    ) -> Result<Export> {
        let Input::ExportEngineRecovery {
            version,
            signer,
            to,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        let path = host_path(to.into())?;
        let (dir, name) = self.evidence_dir(&path)?;
        dir.require_local_write()?;
        if optional(dir.read(name))?.is_some() {
            return Err(Fault::Changed);
        }
        let v = self.open()?;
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
        v.unchanged()?;
        if let Some(p) = apply {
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
            dir.export_receipts(name, &bytes)?;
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
