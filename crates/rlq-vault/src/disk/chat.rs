//! Reconcile a fully checked snapshot with the current signed weight set.
use super::*;

pub struct ChatInputs {
    pub binding: GenerationBinding,
    pub weights: Vec<(String, u64, String)>,
    pub slug: String,
    pub template_sha256: String,
    pub context_limit: Option<u64>,
}

impl Check {
    pub fn chat_inputs(
        &self,
        vault: &Vault,
        local: &Directory,
        dir: &Directory,
    ) -> Result<ChatInputs> {
        ensure(self.intact() && self.pin.vault == vault.id)?;
        vault.unchanged()?;
        let tree = Tree::open(dir)?;
        let meta = observations(dir)?;
        ensure(stamp_digest(dir, &meta, &tree)? == self.snapshot)?;
        let known = local.pin(vault.id, self.pin.model)?.ok_or(BAD)?;
        ensure(known == self.pin)?;
        let (reference, replicas) = auth(vault, dir, Some(&known))?;
        ensure(replicas == [Replica::Valid; 4] && reference.pin() == &known)?;
        let data = &reference.manifest().data;
        ensure(
            data.pointer("/variant/purpose") == Some(&json!("ready"))
                && data.pointer("/capabilities/chat") != Some(&json!("incomplete")),
        )?;
        let mut weights = BTreeMap::new();
        for item in data.get("files").and_then(|v| v.as_array()).ok_or(BAD)? {
            let full = item.get("path").and_then(|v| v.as_str()).ok_or(BAD)?;
            let path = full.strip_prefix("files/").ok_or(BAD)?;
            let named = rlq_model::role(path, None) == rlq_model::Role::Weights;
            ensure(named == (item.get("role") == Some(&json!("weights"))))?;
            if named {
                let size = item.get("size").and_then(|v| v.as_u64()).ok_or(BAD)?;
                let digest = item.get("sha256").and_then(|v| v.as_str()).ok_or(BAD)?;
                ensure(weights.insert(path, (size, digest)).is_none())?;
            }
        }
        let selected = select_gguf(&dir.child("files")?, weights.keys().copied())?;
        ensure(
            selected.tokenizer
                && selected.template
                && data.pointer("/variant/entry").and_then(|v| v.as_str())
                    == selected.weights.first().map(String::as_str),
        )?;
        let mut files = Vec::new();
        for full in selected.weights {
            let (size, digest) = weights
                .remove(full.strip_prefix("files/").ok_or(BAD)?)
                .ok_or(BAD)?;
            files.push((full, size, digest.to_owned()));
        }
        ensure(weights.is_empty() && !files.is_empty())?;
        tree.stable()?;
        ensure(
            meta == observations(dir)?
                && local.pin(vault.id, self.pin.model)?.as_ref() == Some(&known),
        )?;
        dir.verify()?;
        vault.unchanged()?;
        let template_sha256 = selected.template_sha256.ok_or(BAD)?;
        Ok(ChatInputs {
            binding: GenerationBinding::new(
                self,
                local,
                &files,
                &template_sha256,
                selected.context_limit,
            )?,
            weights: files,
            template_sha256,
            slug: data
                .get("slug")
                .and_then(|v| v.as_str())
                .ok_or(BAD)?
                .to_owned(),
            context_limit: selected.context_limit,
        })
    }
}
