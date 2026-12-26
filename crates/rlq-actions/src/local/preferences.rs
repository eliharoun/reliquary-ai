//! Local settings use the same writer, receipts and pure previews as vault changes.
use super::*;
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    default_vault: Option<String>,
}

fn parse(text: &str) -> Result<Option<String>> {
    let pref = toml::from_str::<Preferences>(text).map_err(|_| Fault::Invalid)?;
    if let Some(id) = &pref.default_vault {
        records::id(id).map_err(|_| Fault::Invalid)?;
    }
    Ok(pref.default_vault)
}
pub(super) fn read(local: &Directory) -> Result<Option<String>> {
    parse(local.local_config()?.as_deref().unwrap_or_default())
}
pub fn settings(home: &Path) -> Result<Value> {
    let Some(local) = optional(Directory::absolute(&host_path(home.to_owned())?))? else {
        return Ok(view(Catalogue::default(), None));
    };
    local.require_local_write()?;
    Ok(view(read_catalogue(&local)?, read(&local)?))
}
fn view(c: Catalogue, default: Option<String>) -> Value {
    json!({"default_vault":default,"high":c.high,"goals":c.goals,"wishes":c.wishes,"notices":c.notices,"source_alerts":c.source_alerts.keys().collect::<Vec<_>>()})
}

// Preserve comments and blank lines. Unknown fields and multi-line assignments
// are never rewritten by a line-oriented edit.
fn edit(old: &str, desired: Option<&str>) -> Result<String> {
    let previous = parse(old)?;
    let mut result = String::new();
    let mut seen = false;
    for line in old.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            result.push_str(line);
        } else {
            if seen || previous.is_none() || parse(line)? != previous {
                return Err(Fault::Invalid);
            }
            seen = true;
            if let Some((_, comment)) = line.split_once('#') {
                result.push('#');
                result.push_str(comment);
            }
        }
    }
    if let Some(id) = desired {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push('\n');
        }
        result.push_str(&format!("default_vault = \"{id}\"\n"));
    }
    if result.len() > 4096 || parse(&result)?.as_deref() != desired {
        return Err(Fault::Invalid);
    }
    Ok(result)
}

pub(super) struct Change {
    pub scope: String,
    pub local: Directory,
    pub baseline: String,
    before: Option<String>,
    after: String,
    previous: Option<String>,
    current: Option<String>,
}
impl Context {
    pub fn default_input(&self, choice: &str) -> Result<Input> {
        Ok(Input::DefaultVault {
            vault: match choice {
                "current" => Some(self.open()?.id.to_string()),
                "none" => None,
                _ => return Err(Fault::Invalid),
            },
        })
    }
    pub fn settings(&self) -> Result<Value> {
        settings(&self.home)
    }
    pub(super) fn default_change(&self, c: &Catalogue, desired: &Option<String>) -> Result<Change> {
        let v = self.open()?;
        let scope = v.id.to_string();
        let drive = c.drives.get(&scope).ok_or(Fault::UnknownIdentity)?;
        if drive.descriptor.as_deref() != Some(v.descriptor_digest()) {
            return Err(Fault::Changed);
        }
        let local = self.local(false)?.ok_or(Fault::Missing)?;
        let before = local.local_config()?;
        let old = before.as_deref().unwrap_or_default();
        let previous = parse(old)?;
        if let Some(id) = desired {
            records::id(id).map_err(|_| Fault::Invalid)?;
            if !c.drives.contains_key(id) {
                return Err(Fault::Missing);
            }
            // A different target is only legal when restoring a recorded default.
            if *id != scope
                && !matches!(c.inverse.get(&scope),Some(Inverse::DefaultVault{previous:Some(prev),current}) if prev==id && current==&previous)
            {
                return Err(Fault::Changed);
            }
        }
        if previous == *desired {
            return Err(Fault::Invalid);
        }
        let after = edit(old, desired.as_deref())?;
        v.unchanged()?;
        let baseline = digest(&(
            &before,
            &after,
            &scope,
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
        ))?;
        Ok(Change {
            scope,
            local,
            baseline,
            before,
            after,
            previous,
            current: desired.clone(),
        })
    }
}
impl Change {
    pub(super) fn commit(
        self,
        c: &mut Catalogue,
        writer: &rlq_vault::fsx::Writer<'_>,
        plan: &Plan,
    ) -> Result<Uuid> {
        if plan.baseline != digest(&(&self.baseline, &*c))?
            || plan.vault_id.as_ref() != Some(&self.scope)
            || plan.device != self.local.identity().device
            || plan.directory != self.local.identity().inode
        {
            return Err(Fault::Changed);
        }
        let id = records::id(&self.scope).map_err(|_| Fault::Changed)?;
        let pending = PendingDefault {
            operation: plan.plan_id.clone(),
            receipt: plan.plan_hash.clone(),
            scope: self.scope,
            previous: self.previous,
            current: self.current,
            before: digest(&self.before)?,
            after: digest(&Some(&self.after))?,
            undo: plan.inverse.is_some(),
        };
        // Persist intent before replacing config. A read after interruption
        // projects the proven side of the rename, without retrying the write.
        c.pending_default = Some(pending);
        let raw = serde_json::to_vec(&c).map_err(|_| Fault::Storage)?;
        records::parse(&raw).map_err(|_| Fault::Storage)?;
        writer.verify()?;
        self.local.save_catalogue(&raw)?;
        writer.save_config(self.before.as_deref(), &self.after)?;
        reconcile(c, &self.local)?;
        Ok(id)
    }
}
pub(super) fn reconcile(c: &mut Catalogue, local: &Directory) -> Result<()> {
    let Some(p) = c.pending_default.take() else {
        return Ok(());
    };
    records::id(&p.operation).map_err(|_| Fault::Damage)?;
    let mut receipt = Vec::new();
    local
        .read(&format!("{}.receipt", p.operation))?
        .take(65)
        .read_to_end(&mut receipt)
        .map_err(|_| Fault::Storage)?;
    if receipt.len() != 64
        || receipt != p.receipt.as_bytes()
        || c.history.iter().any(|h| h.0 == p.operation)
    {
        return Err(Fault::Damage);
    }
    for id in [&p.previous, &p.current].into_iter().flatten() {
        records::id(id).map_err(|_| Fault::Damage)?;
    }
    if p.current == p.previous
        || p.current
            .as_ref()
            .is_some_and(|id| !c.drives.contains_key(id))
    {
        return Err(Fault::Damage);
    }
    let raw = local.local_config()?;
    let actual = digest(&raw)?;
    if p.before == p.after || !c.drives.contains_key(&p.scope) {
        return Err(Fault::Damage);
    }
    if actual == p.before {
        if parse(raw.as_deref().unwrap_or_default())? != p.previous {
            return Err(Fault::Damage);
        }
        return Ok(());
    }
    if actual != p.after || parse(raw.as_deref().ok_or(Fault::Changed)?)? != p.current {
        return Err(Fault::Changed);
    }
    c.inverse
        .retain(|_, i| !matches!(i, Inverse::DefaultVault { .. }));
    if !p.undo {
        c.inverse.insert(
            p.scope.clone(),
            Inverse::DefaultVault {
                previous: p.previous,
                current: p.current,
            },
        );
    }
    c.history.push((
        p.operation,
        if p.undo {
            "undo"
        } else {
            "settings.default_vault"
        }
        .into(),
        p.scope,
    ));
    Ok(())
}
