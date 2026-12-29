//! Bind the single sizing input to the parent scan, without granting launch.
use super::*;
use rlq_model::{Candidate, Role, role};

pub struct SizingInput {
    /// Signed path relative to the sealed model directory, including files/.
    pub path: String,
    pub size: u64,
    pub digest: String,
    pub stamp: Stamp,
}

impl Check {
    pub fn sizing_input(
        &self,
        vault: &Vault,
        local: &Directory,
        dir: &Directory,
    ) -> Result<SizingInput> {
        ensure(self.report.identity_confirmed && self.intact() && self.pin.vault == vault.id)?;
        vault.unchanged()?;
        let tree = Tree::open(dir)?;
        let meta = observations(dir)?;
        ensure(stamp_digest(dir, &meta, &tree)? == self.snapshot)?;
        ensure(local.pin(vault.id, self.pin.model)?.as_ref() == Some(&self.pin))?;
        let (reference, replicas) = auth(vault, dir, Some(&self.pin))?;
        ensure(replicas == [Replica::Valid; 4] && reference.pin() == &self.pin)?;
        let files = reference
            .manifest()
            .data
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or(BAD)?;
        let mut selected = None;
        for item in files {
            let path = item.get("path").and_then(|v| v.as_str()).ok_or(BAD)?;
            let rel = path.strip_prefix("files/").ok_or(BAD)?;
            let lower = rel.to_ascii_lowercase();
            let weight = role(rel, None) == Role::Weights;
            ensure(weight == (item.get("role") == Some(&json!("weights"))))?;
            if !lower.ends_with(".gguf") {
                // A sidecar may be a card or tokenizer, never a second
                // weight representation, even one archived as optional.
                ensure(
                    !weight
                        && ![
                            ".safetensors",
                            ".safetensors.index.json",
                            ".bin",
                            ".pt",
                            ".pth",
                            ".ckpt",
                            ".h5",
                            ".msgpack",
                            ".onnx",
                            ".pkl",
                            ".pickle",
                        ]
                        .iter()
                        .any(|ext| lower.ends_with(ext)),
                )?;
                continue;
            }
            ensure(weight && selected.is_none())?;
            let size = item.get("size").and_then(|v| v.as_u64()).ok_or(BAD)?;
            let digest = item.get("sha256").and_then(|v| v.as_str()).ok_or(BAD)?;
            let stamp = *tree.files.get(path).ok_or(BAD)?;
            ensure(stamp.len == size)?;
            selected = Some(SizingInput {
                path: path.to_owned(),
                size,
                digest: digest.to_owned(),
                stamp,
            });
        }
        let input = selected.ok_or(BAD)?;
        let file = dir.read_path(&input.path)?;
        ensure(Stamp::read(&file)? == input.stamp)?;
        let (facts, _) =
            rlq_model::ShrinkHeaders::default()
                .inspect(&file)
                .map_err(|err| match err {
                    rlq_model::Error::Io(kind) => Failure::io(kind),
                    _ => BAD,
                })?;
        ensure(Stamp::read(&file)? == input.stamp && facts.shrinkable() && facts.split.is_none())?;
        let path = input.path.strip_prefix("files/").ok_or(BAD)?;
        ensure(role(path, Some(&facts)) == Role::Weights)?;
        // An archived GGUF need not have an inference entry point. A
        // declared one must still identify the exact signed weight.
        let data = &reference.manifest().data;
        let entry = data.pointer("/variant/entry").ok_or(BAD)?;
        ensure(
            entry.as_str() == Some(input.path.as_str())
                || (entry.is_null() && data.pointer("/variant/purpose") == Some(&json!("archive"))),
        )?;
        let variants = rlq_model::variants(&[Candidate { path, facts }]).map_err(|_| BAD)?;
        ensure(matches!(variants.as_slice(), [v] if v.paths == [path]))?;
        tree.stable()?;
        ensure(
            meta == observations(dir)?
                && local.pin(vault.id, self.pin.model)?.as_ref() == Some(&self.pin),
        )?;
        dir.verify()?;
        vault.unchanged()?;
        Ok(input)
    }
}
