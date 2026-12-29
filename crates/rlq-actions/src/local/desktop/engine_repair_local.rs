//! Only a dedicated repair review may use independently pinned external
//! receipts. Removal and export still require the installing profile.
use super::*;

enum Maintenance {
    Export(PathBuf),
    Repair,
    ExternalRepair {
        file: PathBuf,
        digest: String,
    },
    Remove {
        release_retention: bool,
    },
    Cache {
        target: String,
        clear: bool,
        finish_removal: bool,
    },
}

impl DesktopReview {
    pub fn repair_engine(context: Context, version: String, key: String) -> Result<Self> {
        Self::installed_engine(context, version, key, Maintenance::Repair)
    }

    pub fn repair_engine_from_record(
        context: Context,
        version: String,
        key: String,
        file: PathBuf,
        digest: String,
    ) -> Result<Self> {
        if !crate::catalogue::hex(&digest, 64) {
            return Err(Fault::Invalid);
        }
        Self::installed_engine(
            context,
            version,
            key,
            Maintenance::ExternalRepair {
                file: host_path(file)?,
                digest,
            },
        )
    }

    /// Export a single verified record. The host chooses only the folder.
    pub fn export_engine_recovery(
        context: Context,
        version: String,
        key: String,
        folder: PathBuf,
    ) -> Result<Self> {
        Self::installed_engine(context, version, key, Maintenance::Export(folder))
    }

    pub fn remove_engine(
        context: Context,
        version: String,
        key: String,
        release_retention: bool,
    ) -> Result<Self> {
        Self::installed_engine(
            context,
            version,
            key,
            Maintenance::Remove { release_retention },
        )
    }

    /// Copy verified data to this profile or approve clearing one selected
    /// copy. This never authorizes loading or launching engine code.
    pub fn cache_engine(
        context: Context,
        version: String,
        target: String,
        key: String,
        clear: bool,
        finish_removal: bool,
    ) -> Result<Self> {
        if (finish_removal && !clear)
            || !rlq_engine::release::STANDARD
                .iter()
                .chain(rlq_engine::release::EXTRA)
                .any(|(id, _)| *id == target)
        {
            return Err(Fault::Invalid);
        }
        Self::installed_engine(
            context,
            version,
            key,
            Maintenance::Cache {
                target,
                clear,
                finish_removal,
            },
        )
    }

    fn installed_engine(
        mut context: Context,
        version: String,
        key: String,
        action: Maintenance,
    ) -> Result<Self> {
        if !context.offline_desktop()
            || context.engine_source.is_some()
            || context.engine_key.is_some()
            || context.engine_evidence.is_some()
        {
            return Err(Fault::Restricted);
        }
        if !rlq_engine::release::stable_tag(&version) {
            return Err(Fault::Invalid);
        }
        let profile = Profile::capture(&context)?;
        let binding = profile.binding(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let signer = records::digest(
            records::public(&key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        );
        context.engine_key = Some(key);
        let input = match action {
            Maintenance::ExternalRepair { file, digest } => {
                context.engine_evidence = Some(file);
                Input::RepairEngine {
                    version,
                    signer,
                    recovery_sha256: Some(digest),
                }
            }
            Maintenance::Export(folder) => Input::ExportEngineRecovery {
                to: host_path(folder)?
                    .join(format!("llama-{version}-recovery.json"))
                    .into_os_string()
                    .into_string()
                    .map_err(|_| Fault::Invalid)?,
                version,
                signer,
            },
            Maintenance::Cache {
                target,
                clear,
                finish_removal,
            } => {
                context.local(false)?.ok_or(Fault::Missing)?;
                Input::CacheEngine {
                    version,
                    target,
                    signer,
                    initialize: false,
                    clear,
                    finish_removal,
                }
            }
            Maintenance::Remove { release_retention } => Input::RemoveEngine {
                version,
                signer,
                release_retention,
            },
            Maintenance::Repair => Input::RepairEngine {
                version,
                signer,
                recovery_sha256: None,
            },
        };
        context.desktop_engine_action = Some(Box::new(input.clone()));
        let plan = context.plan(input)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        match plan.input {
            Input::ExportEngineRecovery { .. } if plan.is_desktop_engine_export() => {}
            Input::RemoveEngine { .. } | Input::CacheEngine { clear: true, .. } => {
                plan.confirmation()?;
            }
            Input::CacheEngine { .. } if plan.is_engine_cache() => {}
            Input::RepairEngine { .. } if plan.is_desktop_engine_repair() => {}
            _ => return Err(Fault::Restricted),
        }
        Ok(Self { context, plan })
    }
}

impl Plan {
    pub(crate) fn is_desktop_engine_export(&self) -> bool {
        let Input::ExportEngineRecovery {
            version,
            signer,
            to,
        } = &self.input
        else {
            return false;
        };
        let [file] = self.files.as_slice() else {
            return false;
        };
        self.caller == "desktop"
            && self.offline
            && self.disclosure
            && !self.trust_change
            && self.effect == Effect::Change
            && !self.network
            && !self.execution
            && !self.permanent
            && self.download_bytes == 0
            && self.copy_bytes == file.size
            && (1..=16384).contains(&file.size)
            && self.peak_bytes >= file.size
            && crate::catalogue::hex(&file.sha256, 64)
            && self.remote.is_none()
            && self.kit.is_none()
            && self.deletions.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.inverse.is_none()
            && self.vault_id.is_some()
            && self.engine_damage.is_empty()
            && rlq_engine::release::stable_tag(version)
            && crate::catalogue::hex(signer, 64)
            && self.destination == *to
            && Path::new(to).is_absolute()
            && file.path == format!("llama-{version}-recovery.json")
            && Path::new(to).file_name() == Some(std::ffi::OsStr::new(&file.path))
    }

    pub(crate) fn is_desktop_engine_repair(&self) -> bool {
        let Input::RepairEngine {
            version,
            signer,
            recovery_sha256,
        } = &self.input
        else {
            return false;
        };
        self.caller == "desktop"
            && self.offline
            && self.trust_change == recovery_sha256.is_some()
            && recovery_sha256
                .as_deref()
                .is_none_or(|hash| crate::catalogue::hex(hash, 64))
            && self.effect == Effect::Costly
            && !self.network
            && !self.execution
            && !self.disclosure
            && !self.permanent
            && self.download_bytes == 0
            && self.copy_bytes == 0
            && self.remote.is_none()
            && self.kit.is_none()
            && self.deletions.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.inverse.is_none()
            && self.vault_id.is_some()
            && self.files.is_empty()
            && rlq_engine::release::stable_tag(version)
            && crate::catalogue::hex(signer, 64)
            && self.destination == format!("VAULT/engines/llama.cpp/{version}")
            && (2..=18).contains(&self.engine_damage.len())
            && self.engine_damage.iter().any(|d| d.target == "source")
            && self
                .engine_damage
                .windows(2)
                .all(|pair| matches!(pair,[a,b] if a.target < b.target))
            && self
                .engine_damage
                .iter()
                .all(|d| crate::catalogue::hex(&d.manifest_sha256, 64))
    }
}
