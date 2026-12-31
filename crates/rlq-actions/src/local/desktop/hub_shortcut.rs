//! An explicitly saved anonymous picker. No credentials, links, approval,
//! staging paths or file names other than the user's variant and filters.
use super::*;
use serde_json::{Value, json};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Shortcut {
    drive: String,
    job: String,
    binding: String,
    selection: String,
    repo: String,
    revision: String,
    variant: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    include: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exclude: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    between: Option<String>,
}

impl Shortcut {
    fn view(&self, bytes: &[u8], details: bool) -> Result<Value> {
        let mut view = json!({"drive": self.drive, "job": self.job, "digest":records::digest(bytes),
            "repo": self.repo, "revision": self.revision});
        if details {
            let fields = view.as_object_mut().ok_or(Fault::Invalid)?;
            fields.insert("variant".into(), json!(self.variant));
            for (name, value) in [
                ("include", &self.include),
                ("exclude", &self.exclude),
                ("limit", &self.limit),
                ("between", &self.between),
            ] {
                if let Some(value) = value {
                    fields.insert(name.to_owned(), json!(value));
                }
            }
        }
        Ok(view)
    }

    fn read(local: &Directory, expected: Option<&str>) -> Result<Option<(Self, Vec<u8>)>> {
        let Some(bytes) = local.hub_shortcut()? else {
            return Ok(None);
        };
        if expected.is_some_and(|d| d != records::digest(&bytes)) {
            return Err(Fault::Changed);
        }
        let entry: Self =
            serde_json::from_value(records::parse(&bytes).map_err(|_| Fault::Damage)?)
                .map_err(|_| Fault::Damage)?;
        if records::id(&entry.job).is_err()
            || records::id(&entry.drive).is_err()
            || !rlq_source::hub::valid_repo(&entry.repo)
            || !crate::catalogue::hex(&entry.revision, 40)
            || !crate::catalogue::hex(&entry.selection, 64)
            || !crate::catalogue::hex(&entry.binding, 64)
            || entry.variant.is_empty()
            || entry.variant.len() > 4096
            || serde_json::to_vec(&entry).map_err(|_| Fault::Damage)? != bytes
        {
            return Err(Fault::Damage);
        }
        Ok(Some((entry, bytes)))
    }
}

fn bound(
    cx: &Context,
    local: &Directory,
    vault: &Vault,
    job: &str,
    selection: &str,
    expected: Option<&str>,
) -> Result<String> {
    if cx.caller != "desktop" || !cx.offline || cx.kit.is_some() {
        return Err(Fault::Restricted);
    }
    let id = records::id(job).map_err(|_| Fault::Changed)?;
    let name = format!("{id}.receipt");
    local.require_private_data(&name)?;
    let mut receipt = Vec::new();
    local
        .read(&name)?
        .take(65)
        .read_to_end(&mut receipt)
        .map_err(Failure::from)?;
    if receipt.len() != 64 || expected.is_some_and(|s| s.as_bytes() != receipt) {
        return Err(Fault::Changed);
    }
    let root = vault.root.identity();
    let profile = Profile::capture(cx)?.binding(cx)?;
    local.verify()?;
    vault.unchanged()?;
    digest(&(
        "hub-shortcut-v1",
        job,
        receipt,
        disk::DownloadHint::observation(vault, local, selection)?,
        profile,
        vault.id,
        vault.descriptor_digest(),
        root.device,
        root.inode,
    ))
}

impl Context {
    /// Only the worker's just-interrupted, already consumed review can supply this plan.
    pub fn remember_hub(&self, plan: &Plan) -> Result<Value> {
        let Input::Hub {
            repo,
            revision,
            variant: Some(variant),
            include,
            exclude,
            limit,
            between,
            use_hf_token: false,
            cached_token: false,
            expected,
            name,
        } = &plan.input
        else {
            return Err(Fault::Invalid);
        };
        let remote = plan.remote.as_ref().ok_or(Fault::Changed)?;
        if plan.caller != "desktop"
            || !plan.network
            || plan.offline
            || plan.digest()? != plan.plan_hash
            || remote.reuse.is_some()
            || remote.revision != *revision
            || !expected.is_empty()
            || crate::archive_name(repo)? != *name
            || !rlq_source::hub::valid_repo(repo)
            || !crate::catalogue::hex(revision, 40)
            || variant.is_empty()
            || variant.len() > 4096
        {
            return Err(Fault::Changed);
        }
        let local = self.local(false)?.ok_or(Fault::Changed)?;
        let host = local.local_id(false)?;
        let writer = local.lock(host)?;
        if local.hub_shortcut()?.is_some() {
            return Err(Fault::Changed);
        }
        let vault = self.open()?;
        let drive = vault.id.to_string();
        let root = vault.root.identity();
        if plan.vault_id.as_ref() != Some(&drive)
            || (plan.device, plan.directory) != (root.device, root.inode)
        {
            return Err(Fault::Changed);
        }
        Profile::capture(self)?.retry_binding(self, plan)?;
        let selection = digest(&(
            "hub",
            name,
            repo,
            &remote.revision,
            &remote.selected,
            expected,
        ))?;
        let current = || {
            bound(
                self,
                &local,
                &vault,
                &plan.plan_id,
                &selection,
                Some(&plan.plan_hash),
            )
        };
        let filters = |values: &[String]| -> Result<Option<String>> {
            let raw = values.join("\n");
            if crate::remote::desktop_patterns(&raw)? != values {
                return Err(Fault::Invalid);
            }
            Ok((!raw.is_empty()).then_some(raw))
        };
        let entry = Shortcut {
            drive,
            job: plan.plan_id.clone(),
            binding: current()?,
            selection: selection.clone(),
            repo: repo.clone(),
            revision: revision.clone(),
            variant: variant.clone(),
            include: filters(include)?,
            exclude: filters(exclude)?,
            limit: limit.clone(),
            between: between.clone(),
        };
        let bytes = serde_json::to_vec(&entry).map_err(|_| Fault::Invalid)?;
        writer.save_hub_shortcut(&bytes, || {
            if current().as_ref() == Ok(&entry.binding) {
                Ok(())
            } else {
                Err(Failure::io(ErrorKind::InvalidData))
            }
        })?;
        entry.view(&bytes, false)
    }

    pub fn saved_hub(home: &Path) -> Result<Value> {
        if let Some(local) = optional(Directory::absolute(home))?
            && let Some((entry, bytes)) = Shortcut::read(&local, None)?
        {
            return entry.view(&bytes, false);
        }
        Ok(json!({"empty":true}))
    }

    pub fn restore_hub(&self, expected: &str) -> Result<Value> {
        let local = self.local(false)?.ok_or(Fault::Changed)?;
        let (entry, bytes) = Shortcut::read(&local, Some(expected))?.ok_or(Fault::Changed)?;
        let vault = self.open()?;
        if entry.drive != vault.id.to_string()
            || bound(self, &local, &vault, &entry.job, &entry.selection, None)? != entry.binding
            || local.hub_shortcut()?.as_ref() != Some(&bytes)
        {
            return Err(Fault::Changed);
        }
        entry.view(&bytes, true)
    }

    pub fn forget_hub(home: &Path, expected: &str, confirmation: &str) -> Result<Value> {
        if confirmation != "REMOVE" {
            return Err(Fault::Restricted);
        }
        let local = Directory::absolute(home)?;
        let host = local.local_id(false)?;
        let writer = local.lock(host)?;
        let (_, bytes) = Shortcut::read(&local, Some(expected))?.ok_or(Fault::Changed)?;
        writer.remove_hub_shortcut(&bytes, || {
            if local.local_id(false)? != host
                || Directory::absolute(home)?.identity() != local.identity()
            {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            local.verify()
        })?;
        Ok(json!({"removed":true}))
    }
}
