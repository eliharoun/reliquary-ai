//! Private, reversible annotations. Content identity follows an archive across vaults.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Organizer {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    vault_names: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    model_names: BTreeMap<String, String>,
    favorites: BTreeSet<String>,
    collections: BTreeMap<String, BTreeSet<String>>,
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= 48
        && !s.chars().any(crate::is_display_control)
}
fn toggle(items: &mut BTreeSet<String>, key: String) {
    if !items.remove(&key) {
        items.insert(key);
    }
}
impl Organizer {
    fn load(local: &Directory) -> Result<(Self, Option<rlq_vault::fsx::Stamp>)> {
        let Some((raw, stamp)) = local.organizer()? else {
            return Ok((Self::default(), None));
        };
        let data: Self = serde_json::from_str(&raw).map_err(|_| Fault::Damage)?;
        if serde_json::to_string(&data).map_err(|_| Fault::Damage)? != raw
            || data
                .vault_names
                .iter()
                .any(|(k, v)| records::id(k).is_err() || !valid_name(v))
            || data
                .model_names
                .iter()
                .any(|(k, v)| validate_identity_digest(k).is_err() || !valid_name(v))
            || data.collections.keys().any(|name| !valid_name(name))
            || data
                .favorites
                .iter()
                .chain(data.collections.values().flatten())
                .any(|id| validate_identity_digest(id).is_err())
        {
            return Err(Fault::Damage);
        }
        Ok((data, Some(stamp)))
    }
    fn revision(&self, local: &Directory) -> Result<String> {
        digest(&(local.identity(), self))
    }
    fn view(&self, local: &Directory) -> Result<Value> {
        Ok(
            json!({"revision":self.revision(local)?,"vault_names":self.vault_names,"model_names":self.model_names,"favorites":self.favorites,"collections":self.collections}),
        )
    }
    fn unique(&self, name: &str) -> Result<()> {
        if !valid_name(name)
            || self
                .collections
                .keys()
                .any(|k| k.to_lowercase() == name.to_lowercase())
        {
            return Err(Fault::Invalid);
        }
        Ok(())
    }
}

impl Context {
    fn organization_home(&self) -> Result<Directory> {
        if self.caller != "cli" && (self.caller != "desktop" || !self.offline) {
            return Err(Fault::Restricted);
        }
        self.local(false)?.ok_or(Fault::Missing)
    }
    pub fn organizer(&self) -> Result<Value> {
        let local = self.organization_home()?;
        Organizer::load(&local)?.0.view(&local)
    }
    pub fn organize(&self, revision: &str, change: Organization) -> Result<Value> {
        if self.caller != "desktop" || !self.offline {
            return Err(Fault::Restricted);
        }
        let local = self.organization_home()?;
        let writer = local.lock(local.local_id(false)?)?;
        self.edit_organization(&local, revision, change, Some(&writer))
    }
    pub(super) fn preview_organization(
        &self,
        revision: &str,
        change: Organization,
    ) -> Result<Value> {
        self.edit_organization(&self.organization_home()?, revision, change, None)
    }
    pub(super) fn edit_organization(
        &self,
        local: &Directory,
        revision: &str,
        change: Organization,
        writer: Option<&rlq_vault::fsx::Writer<'_>>,
    ) -> Result<Value> {
        let (mut data, stamp) = Organizer::load(local)?;
        if data.revision(local)? != revision {
            return Err(Fault::Changed);
        }
        let content = match &change {
            Organization::LabelModel { content, .. }
            | Organization::Favorite { content }
            | Organization::Membership { content, .. }
            | Organization::Create {
                content: Some(content),
                ..
            } => Some(content),
            _ => None,
        };
        if let Some(id) = content {
            validate_identity_digest(id)?;
            if !self
                .list()?
                .iter()
                .any(|m| m.confirmed && m.content_id == *id)
            {
                return Err(Fault::Changed);
            }
        }
        let rename =
            |map: &mut BTreeMap<String, String>, key: String, name: String| -> Result<()> {
                if name.is_empty() {
                    map.remove(&key);
                } else if valid_name(&name) {
                    map.insert(key, name);
                } else {
                    return Err(Fault::Invalid);
                }
                Ok(())
            };
        match change {
            Organization::LabelVault { vault, name } => {
                if ConnectedVault::inspect(&self.catalogue()?, &vault)?.path != self.vault {
                    return Err(Fault::Changed);
                }
                rename(&mut data.vault_names, vault, name)?;
            }
            Organization::LabelModel { content, name } => {
                rename(&mut data.model_names, content, name)?
            }
            Organization::Favorite { content } => toggle(&mut data.favorites, content),
            Organization::Membership { name, content } => toggle(
                data.collections.get_mut(&name).ok_or(Fault::Missing)?,
                content,
            ),
            Organization::Create { name, content } => {
                data.unique(&name)?;
                data.collections.insert(name, content.into_iter().collect());
            }
            Organization::Rename { name, new_name } => {
                let members = data.collections.remove(&name).ok_or(Fault::Missing)?;
                data.unique(&new_name)?;
                data.collections.insert(new_name, members);
            }
            Organization::Delete { name } => {
                data.collections.remove(&name).ok_or(Fault::Missing)?;
            }
        }
        let bytes = serde_json::to_vec(&data).map_err(|_| Fault::Invalid)?;
        if bytes.len() > 1 << 20 {
            return Err(Fault::Invalid);
        }
        if let Some(writer) = writer {
            writer.save_organizer(stamp, &bytes)?;
        }
        data.view(local)
    }

    /// Only open a pinned archive by exact ID. Inspect the first weight header,
    /// never execute code or infer capabilities from the filename.
    pub fn desktop_specs(&self, id: &str) -> Result<Value> {
        if self.caller != "desktop" {
            return Err(Fault::Restricted);
        }
        self.organization_home()?;
        let (vault, dir, m) = self.resolve(id)?;
        if !m.confirmed || m.id != id {
            return Err(Fault::UnknownIdentity);
        }
        let generation = vault.generation(&self.vault)?;
        let (reference, replicas) = disk::metadata(&vault, &dir).map_err(evidence_error)?;
        let pin = reference.pin();
        if pin.content != m.content_id
            || pin.model.to_string() != id
            || replicas.contains(&rlq_vault::inspect::Replica::Altered)
        {
            return Err(Fault::Changed);
        }
        let local = self.organization_home()?;
        let known = local
            .pin(vault.id, pin.model)?
            .ok_or(Fault::UnknownIdentity)?;
        pin.compare(Some(&known)).map_err(|_| Fault::Changed)?;
        let record = &reference.manifest().data;
        let files = record
            .get("files")
            .and_then(Value::as_array)
            .ok_or(Fault::Damage)?;
        let sample = files
            .iter()
            .find(|f| f.get("role").and_then(Value::as_str) == Some("weights"));
        let header=sample.and_then(|f|{
            let path=f.get("path")?.as_str()?;
            if !path.starts_with("files/"){return None}
            let file=dir.read_path(path).ok()?;
            if file.metadata().ok()?.len()!=f.get("size")?.as_u64()?{return None}
            let lower=path.to_ascii_lowercase();
            if lower.ends_with(".safetensors"){
                let h=rlq_model::safetensors_facts(file).ok()?;
                Some(json!({"format":"Safetensors","file":path,"tensors":h.names.len(),"types":h.types,"elements":h.elements}))
            }else if lower.ends_with(".gguf"){
                let h=rlq_model::gguf(file).ok()?;
                Some(json!({"format":"GGUF","file":path,"architecture":h.architecture,"layers":h.layers,"context":h.context,"tensors":h.tensors,"quantization":h.quantization_version}))
            }else{None}
        });
        dir.verify()?;
        generation.verify_vault(&vault, &self.vault)?;
        Ok(
            json!({"header":header,"files":files.iter().take(100).collect::<Vec<_>>(),"file_count":files.len(),
            "source":record.pointer("/source/kind"),"licence":record.pointer("/licence/id"),"publisher":record.get("publisher"),
            "format":record.pointer("/model/format"),"purpose":record.pointer("/variant/purpose"),"recovery":record.pointer("/repair/format"),
            "chat":record.pointer("/capabilities/chat"),"vision":record.pointer("/capabilities/vision")}),
        )
    }
}
