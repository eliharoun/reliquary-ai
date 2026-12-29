//! Repair and removal of installed versions require local receipts. A signed
//! pending removal ticket can authorize only its own remaining staging tree.
use super::*;

enum Maintenance {
    Repair,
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
    pub(crate) fn is_desktop_engine_repair(&self) -> bool {
        let Input::RepairEngine {
            version,
            signer,
            recovery_sha256: None,
        } = &self.input
        else {
            return false;
        };
        self.caller == "desktop"
            && self.offline
            && !self.trust_change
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
