//! Explicit, read-only comparison. Never probe the other catalogue paths.
use super::*;
use BackupState::*;
use rlq_vault::{fsx::DiskObservation, layout::Generation};

struct Side {
    vault: Vault,
    generation: Generation,
}

impl Side {
    fn open(cx: &Context) -> Result<Self> {
        let vault = cx.open()?;
        let generation = vault.generation(&cx.vault)?;
        Ok(Self { vault, generation })
    }

    fn inspect(&self, local: &Directory, m: &Model) -> std::result::Result<Check, BackupState> {
        let (group, leaf) = m.location.split_once('/').ok_or(Unconfirmed)?;
        let dir = self
            .vault
            .models
            .child(group)
            .and_then(|d| d.child(leaf))
            .map_err(|e| match e.0 {
                ErrorKind::NotFound => Missing,
                _ => Unavailable,
            })?;
        let id = records::id(&m.id).map_err(|_| Unconfirmed)?;
        let pin = local
            .pin(self.vault.id, id)
            .map_err(|_| Unconfirmed)?
            .ok_or(Unconfirmed)?;
        if pin.content != m.content_id || pin.model != id || pin.vault != self.vault.id {
            return Err(Unconfirmed);
        }
        disk::inspect_reuse(&self.vault, local, &dir, &pin, &|| false).map_err(|e| match e.0 {
            ErrorKind::InvalidData | ErrorKind::NotFound => Damaged,
            _ => Unavailable,
        })
    }
    fn state(
        &self,
        local: &Directory,
        m: &Model,
        check: &std::result::Result<Check, BackupState>,
    ) -> BackupState {
        let check = match check {
            Ok(c) => c,
            Err(reason) => return *reason,
        };
        let Some((group, leaf)) = m.location.split_once('/') else {
            return Unconfirmed;
        };
        if self
            .vault
            .models
            .child(group)
            .and_then(|d| d.child(leaf))
            .and_then(|dir| check.verify_snapshot(&self.vault, local, &dir))
            .is_ok()
        {
            Verified
        } else {
            Unavailable
        }
    }
}

impl Context {
    pub fn verify_backup(&self, selector: Option<&str>, target: &str) -> Result<BackupReport> {
        if self.caller != "cli" || records::id(target).is_err() {
            return Err(Fault::Invalid);
        }
        let source = Side::open(self)?;
        if source.vault.id.to_string() == target {
            return Err(Fault::Invalid);
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let catalogue = self.raw_catalogue()?;
        let registered = catalogue.drives.get(target).ok_or(Fault::Missing)?;

        let mut models = self.list()?;
        if let Some(name) = selector {
            let id = select_model(&models, name)?;
            models.retain(|m| m.id == id)
        }
        if models.is_empty() {
            return Err(Fault::Missing);
        }
        let peer = (|| {
            let other = self.other(&registered.path).map_err(|_| Unavailable)?;
            match optional(Directory::absolute(&other.vault)) {
                Ok(None) => Err(Offline),
                Err(_) => Err(Unavailable),
                Ok(Some(root)) => match Side::open(&other) {
                    Ok(side)
                        if side.vault.id.to_string() == target
                            && registered.key == side.vault.public_key
                            && registered.descriptor.as_deref()
                                == Some(side.vault.descriptor_digest())
                            && side.vault.root.identity() == root.identity()
                            && root.identity() != source.vault.root.identity() =>
                    {
                        Ok(side)
                    }
                    _ => Err(Unconfirmed),
                },
            }
        })();
        let observation = peer
            .as_ref()
            .ok()
            .map(|p| DiskObservation::read(&source.vault.root, &p.vault.root))
            .transpose()?;
        let mut checks = Vec::new();
        for m in &models {
            let a = source.inspect(&local, m);
            let b = match &peer {
                Ok(p) => p.inspect(&local, m),
                Err(status) => Err(*status),
            };
            checks.push((m, a, b));
        }
        let same_volume = peer
            .as_ref()
            .is_ok_and(|p| p.vault.root.identity().device == source.vault.root.identity().device);
        let shared_backing_detected = match &peer {
            Ok(p) => shared_backing(&source.vault.root, &p.vault.root)?,
            Err(_) => false,
        };
        let independence_confirmed = match (observation, &peer) {
            (Some(before), Ok(p)) if !same_volume && !shared_backing_detected => {
                before.confirm(&source.vault.root, &p.vault.root)?
            }
            _ => false,
        };
        let mut backup_checks = Vec::new();
        for (m, a, b) in checks {
            let backup = match &peer {
                Ok(p) => match &b {
                    Ok(check)
                        if !matches!(
                            disk::recovery_acceptance(&p.vault, &check.pin),
                            Ok(Some(_))
                        ) =>
                    {
                        Unconfirmed
                    }
                    _ => p.state(&local, m, &b),
                },
                Err(reason) => *reason,
            };
            backup_checks.push(BackupRow {
                model_id: m.id.clone(),
                source: source.state(&local, m, &a),
                backup: match &b {
                    Ok(b)
                        if !local.pin(source.vault.id, b.pin.model)?.is_some_and(|pin| {
                            pin.record == b.pin.record
                                && pin.fingerprint == b.pin.fingerprint
                                && pin.content == m.content_id
                        }) =>
                    {
                        Unconfirmed
                    }
                    _ => backup,
                },
            });
        }
        source.generation.verify().map_err(|_| Fault::Changed)?;
        if let Ok(p) = peer {
            p.generation.verify().map_err(|_| Fault::Changed)?;
        }
        if Directory::absolute(&self.home)?.identity() != local.identity()
            || !self
                .raw_catalogue()?
                .drives
                .get(target)
                .is_some_and(|current| {
                    current.path == registered.path
                        && current.key == registered.key
                        && current.descriptor == registered.descriptor
                })
        {
            return Err(Fault::Changed);
        }
        Ok(BackupReport {
            source_vault: source.vault.id.to_string(),
            backup_vault: target.into(),
            same_volume,
            shared_backing_detected,
            independence_confirmed,
            backup_checks,
        })
    }
}
