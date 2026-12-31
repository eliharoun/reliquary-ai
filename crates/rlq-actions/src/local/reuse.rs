//! An earlier transfer cache is optional. Reuse only an exact, authenticated
//! publication on the selected vault. Catalogue paths are hints, never authority.
use super::*;
use rlq_source::hub::{Snapshot, poll};

fn checked(error: Failure) -> Fault {
    match error.0 {
        ErrorKind::Interrupted => Fault::Cancelled,
        ErrorKind::InvalidData => Fault::Damage,
        _ => error.into(),
    }
}

impl Context {
    pub(super) fn review_reuse(
        &self,
        v: &Vault,
        catalogue: &Catalogue,
        parent: &Input,
        request: &Input,
        snapshot: &Snapshot,
        plan: &mut RemotePlan,
    ) -> Result<()> {
        // Scoped callers retain their separate inventory and transfer grants.
        if self.caller != "cli"
            && !(self.caller == "desktop"
                && (matches!(parent, Input::Family { .. })
                    || matches!(request, Input::Hub { expected, .. } if !expected.is_empty())))
        {
            return Ok(());
        }
        let Input::Hub {
            name,
            repo,
            expected,
            ..
        } = request
        else {
            return Err(Fault::Invalid);
        };
        let Some(drive) = catalogue.drives.get(&v.id.to_string()) else {
            return Ok(());
        };
        if drive.descriptor.as_deref() != Some(v.descriptor_digest()) || drive.key != v.public_key {
            return Ok(());
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let candidates = drive
            .models
            .iter()
            .filter(|m| m.confirmed && m.name == *name);
        for model in candidates {
            poll().map_err(crate::remote::fault)?;
            let locations = rlq_vault::paths::locations(
                name,
                None,
                &plan.revision,
                &plan.variant,
                &model.content_id,
            )
            .ok_or(Fault::Damage)?;
            let Some(location) = locations
                .iter()
                .find(|location| location.strip_prefix("models/") == Some(&model.location))
            else {
                continue;
            };
            let leaf = location.rsplit('/').next().ok_or(Fault::Damage)?;
            let Some(parent) = optional(v.models.child(name))? else {
                continue;
            };
            let Some(dir) = optional(parent.child(leaf))? else {
                continue;
            };
            let (reference, _) = disk::metadata(v, &dir).map_err(checked)?;
            let pin = reference.pin();
            if pin.model.to_string() != model.id || pin.content != model.content_id {
                return Err(Fault::Changed);
            }
            let doc = &reference.manifest().data;
            let field = |path: &str| doc.pointer(path).and_then(|x| x.as_str());
            if field("/source/kind") != Some("huggingface")
                || field("/source/repo") != Some(repo)
                || field("/source/revision") != Some(&plan.revision)
                || field("/variant/label") != Some(&plan.variant)
                || field("/slug") != Some(name)
            {
                continue;
            }
            let files = doc
                .get("files")
                .and_then(|v| v.as_array())
                .ok_or(Fault::Damage)?;
            if files.len() != plan.selected.len()
                || !files.iter().zip(&plan.selected).all(|(file, item)| {
                    file.get("path")
                        .and_then(|v| v.as_str())
                        .and_then(|p| p.strip_prefix("files/"))
                        == Some(&item.path)
                })
            {
                continue;
            }
            if model.total_bytes != plan.bytes
                || field("/licence/id") != plan.licence.as_deref()
                || snapshot.files.len() != files.len()
            {
                return Err(Fault::Changed);
            }
            if local.pin(v.id, pin.model)?.as_ref() != Some(pin) {
                return Err(Fault::UnknownIdentity);
            }
            if plan.reuse.is_some() {
                return Err(Fault::Changed);
            }
            for ((file, item), remote) in files.iter().zip(&plan.selected).zip(&snapshot.files) {
                poll().map_err(crate::remote::fault)?;
                let path = file
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or(Fault::Damage)?;
                let hash = file
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .ok_or(Fault::Damage)?;
                if file.get("size").and_then(|v| v.as_u64()) != Some(item.size)
                    || file.get("role").and_then(|v| v.as_str()) != Some(&item.role)
                    || file.get("matched_publisher").and_then(|v| v.as_bool()) != Some(true)
                    || file
                        .pointer("/publisher_hash/algorithm")
                        .and_then(|v| v.as_str())
                        != Some(&item.algorithm)
                    || file
                        .pointer("/publisher_hash/value")
                        .and_then(|v| v.as_str())
                        != Some(&item.hash)
                    || remote.path != item.path
                    || remote.size != item.size
                {
                    return Err(Fault::Changed);
                }
                if !expected.is_empty()
                    && !expected
                        .iter()
                        .any(|e| e.path == item.path && e.size == item.size && e.sha256 == hash)
                {
                    return Err(Fault::Damage);
                }
                // The full check below rehashes raw SHA-256. Git evidence also
                // requires the object prefix and a comparison with that raw hash.
                if item.algorithm == "sha256" {
                    if item.hash != hash {
                        return Err(Fault::Damage);
                    }
                } else if remote
                    .verify_existing(dir.read_path(path)?, poll)
                    .map_err(crate::remote::fault)?
                    != hash
                {
                    return Err(Fault::Damage);
                }
            }
            let check =
                disk::inspect_reuse(v, &local, &dir, pin, &|| poll().is_err()).map_err(checked)?;
            plan.reuse = Some(SealReuse {
                model_id: model.id.clone(),
                manifest_sha256: pin.record.clone(),
                observation: check.observation,
            });
            plan.retry_allowance_bytes = 0;
        }
        Ok(())
    }
}
