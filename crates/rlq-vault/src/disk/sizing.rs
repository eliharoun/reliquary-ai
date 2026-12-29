//! Bind the single sizing input to the parent scan, without granting launch.
#[cfg(target_os = "macos")]
mod calibrated;
use super::*;
#[cfg(target_os = "macos")]
pub use calibrated::CalibratedOutput;
use rlq_model::{Candidate, Role, role};

pub struct SizingInput {
    /// Signed path relative to the sealed model directory, including files/.
    pub path: String,
    pub size: u64,
    pub digest: String,
    pub stamp: Stamp,
    pub minimum_layout_bytes: Option<u64>,
    pub requantize: bool,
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
                minimum_layout_bytes: None,
                requantize: false,
            });
        }
        let mut input = selected.ok_or(BAD)?;
        let file = dir.read_path(&input.path)?;
        ensure(Stamp::read(&file)? == input.stamp)?;
        let mut headers = rlq_model::ShrinkHeaders::default();
        let (facts, _) = headers.inspect(&file).map_err(model_error)?;
        input.minimum_layout_bytes = headers.minimum_layout_bytes().map_err(model_error)?;
        input.requantize = facts.matrix_types & (1 << 8) != 0;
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

use std::path::{Path, PathBuf};

/// A live observation, not a serializable permission. Only the selected
/// file can be rechecked. Dataset names never enter the report.
pub struct SizingMatrix {
    private_bytes: u64,
    private_sha256: String,
    folder: Directory,
    path: PathBuf,
    file: File,
    stamp: Stamp,
    digest: String,
    model: String,
    summary: rlq_model::MatrixSummary,
}

#[derive(Default)]
struct PrivateDigest {
    bytes: u64,
    hash: Sha256,
}
impl io::Write for PrivateDigest {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.hash.update(bytes);
        self.bytes += bytes.len() as u64;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn model_error(error: rlq_model::Error) -> Failure {
    match error {
        rlq_model::Error::Io(kind) => Failure::io(kind),
        _ => BAD,
    }
}

impl SizingMatrix {
    pub fn bytes(&self) -> u64 {
        self.stamp.len
    }
    pub fn private_bytes(&self) -> u64 {
        self.private_bytes
    }
    pub fn private_sha256(&self) -> &str {
        &self.private_sha256
    }

    const NAME: &'static str = "imatrix.gguf";
    pub fn review(path: &Path, dir: &Directory, input: &SizingInput) -> Result<Self> {
        let folder = Directory::absolute(path)?;
        folder.require_vault_location()?;
        ensure(folder.entries()? == [(Self::NAME.to_owned(), false)])?;
        let file = folder.read(Self::NAME)?;
        let stamp = Stamp::read(&file)?;
        ensure((1..=1 << 30).contains(&stamp.len) && stamp != input.stamp)?;
        let parent = dir.read_path(&input.path)?;
        ensure(Stamp::read(&parent)? == input.stamp)?;
        let mut private = PrivateDigest::default();
        let summary =
            rlq_model::write_private_imatrix(&parent, &file, &mut private).map_err(model_error)?;
        let digest = checked_digest(file.try_clone()?, stamp)?;
        ensure(Stamp::read(&parent)? == input.stamp)?;
        let observed = Self {
            private_bytes: private.bytes,
            private_sha256: hex_digest(private.hash.finalize().into()),
            folder,
            path: path.join(Self::NAME),
            file,
            stamp,
            digest,
            model: input.digest.clone(),
            summary,
        };
        observed.verify()?;
        Ok(observed)
    }

    /// Reproduce only the reviewed projection in a fresh session. The
    /// original file and its location stay outside the worker interface.
    #[cfg(target_os = "macos")]
    pub fn stage_private(
        &self,
        home: &Directory,
        dir: &Directory,
        input: &SizingInput,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<crate::fsx::SessionTree> {
        ensure(!cancelled() && input.digest == self.model)?;
        self.verify()?;
        let parent = dir.read_path(&input.path)?;
        let source = self.folder.read(Self::NAME)?;
        ensure(Stamp::read(&parent)? == input.stamp && Stamp::read(&source)? == self.stamp)?;
        let (unit, free) = home.available()?;
        crate::fsx::space([self.private_bytes, unit], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        ensure(!cancelled())?;
        let mut tree = crate::fsx::SessionTree::new(home)?;
        tree.private_matrix(
            self.private_bytes,
            &self.private_sha256,
            &mut cancelled,
            |out| {
                let summary =
                    rlq_model::write_private_imatrix(&parent, &source, out).map_err(model_error)?;
                ensure(summary == self.summary)
            },
        )?;
        ensure(
            !cancelled()
                && Stamp::read(&parent)? == input.stamp
                && Stamp::read(&dir.read_path(&input.path)?)? == input.stamp
                && Stamp::read(&source)? == self.stamp,
        )?;
        self.verify()?;
        Ok(tree)
    }

    #[cfg(target_os = "macos")]
    pub fn handoff_digest(&self) -> Result<String> {
        self.verify()?;
        Ok(records::digest(
            &serde_json::to_vec(&(self.folder.identity(), self.stamp)).map_err(|_| BAD)?,
        ))
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn summary(&self) -> &rlq_model::MatrixSummary {
        &self.summary
    }

    pub fn matches(&self, model: &str, matrix: &str) -> bool {
        self.model.eq_ignore_ascii_case(model) && self.digest.eq_ignore_ascii_case(matrix)
    }
    pub fn verify(&self) -> Result<()> {
        self.folder.require_vault_location()?;
        ensure(self.folder.entries()? == [(Self::NAME.to_owned(), false)])?;
        self.verify_held()
    }
    pub fn verify_held(&self) -> Result<()> {
        ensure(
            Stamp::read(&self.file)? == self.stamp
                && Stamp::read(&self.folder.read(Self::NAME)?)? == self.stamp
                && Directory::absolute(self.path.parent().ok_or(BAD)?)?.identity()
                    == self.folder.identity(),
        )
    }
}
