//! An input for read-only sizing, never a path supplied by the renderer.
use super::*;
use rlq_vault::{
    disk::{Check, SizingInput, SizingMatrix},
    layout::{Generation, Vault},
};
use std::fs::File;

pub struct SizingParent<'a> {
    vault: &'a Vault,
    local: &'a Directory,
    dir: &'a Directory,
    check: &'a Check,
    generation: Generation,
    path: PathBuf,
    file: File,
    input: SizingInput,
}

/// A single selection bound to the two expected file hashes. It neither
/// establishes who produced the calibration nor grants a launch.
pub struct SizingPair<'p, 'a> {
    parent: &'p SizingParent<'a>,
    matrix: SizingMatrix,
}
const MATRIX: &str = "imatrix.gguf";

/// An independently tracked data tree. Never extend the tool inventory
/// with a calibration file or give the worker the original folder.
pub(super) struct PrivateMatrix<'s, 'p, 'a> {
    pair: &'s SizingPair<'p, 'a>,
    pub(super) tree: SessionTree,
    pub(super) path: PathBuf,
}
impl PrivateMatrix<'_, '_, '_> {
    pub(super) fn verify(&self) -> Result<(), Failure> {
        self.pair.verify()?;
        self.tree.verify(&self.path)?;
        if self.tree.data_stamp(MATRIX)?.len != self.pair.matrix.private_bytes() {
            return Err(Payload);
        }
        Ok(())
    }
    pub(super) fn asset(&self) -> Result<(PathBuf, Stamp), Failure> {
        self.verify()?;
        Ok((self.path.join(MATRIX), self.tree.data_stamp(MATRIX)?))
    }
    pub(super) fn remove(mut self) -> Result<(), Failure> {
        self.tree.remove()?;
        Ok(())
    }
}
impl<'p, 'a> SizingPair<'p, 'a> {
    pub(super) fn stage_private(
        &self,
        base: &Path,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<PrivateMatrix<'_, 'p, 'a>, Failure> {
        let parent = self.parent;
        if cancelled() || Directory::absolute(base)?.identity() != parent.local.identity() {
            return Err(Payload);
        }
        self.verify()?;
        let tree =
            self.matrix
                .stage_private(parent.local, parent.dir, &parent.input, &mut cancelled)?;
        let staged = PrivateMatrix {
            pair: self,
            path: base.join(tree.name()),
            tree,
        };
        staged.verify()?;
        if cancelled() {
            return Err(Payload);
        }
        Ok(staged)
    }

    pub fn verify(&self) -> Result<(), Failure> {
        self.parent.verify()?;
        self.matrix.verify()?;
        Ok(())
    }
}

impl<'a> SizingParent<'a> {
    pub fn review(
        vault: &'a Vault,
        local: &'a Directory,
        dir: &'a Directory,
        check: &'a Check,
        vault_path: &Path,
        model_path: &Path,
    ) -> Result<Self, Failure> {
        let generation = vault.generation(vault_path)?;
        let models = vault_path.join("models");
        let relative = model_path.strip_prefix(&models).map_err(|_| Payload)?;
        if relative.components().count() != 2
            || Directory::absolute(model_path)?.identity() != dir.identity()
            || model_path.canonicalize().map_err(|_| Payload)?.as_os_str() != model_path.as_os_str()
        {
            return Err(Payload);
        }
        let input = check.sizing_input(vault, local, dir)?;
        let path = model_path.join(&input.path);
        let file = dir.read_path(&input.path)?;
        let parent = Self {
            vault,
            local,
            dir,
            check,
            generation,
            path,
            file,
            input,
        };
        parent.verify()?;
        Ok(parent)
    }
    pub fn bind_matrix(
        &self,
        folder: &Path,
        model_sha256: &str,
        matrix_sha256: &str,
    ) -> Result<SizingPair<'_, 'a>, Failure> {
        self.verify()?;
        if !self.input.digest.eq_ignore_ascii_case(model_sha256)
            || matrix_sha256.len() != 64
            || !matrix_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Authentication);
        }
        let matrix = SizingMatrix::review(folder, self.dir, &self.input)?;
        if !matrix.matches(model_sha256, matrix_sha256) {
            return Err(Authentication);
        }
        let pair = SizingPair {
            parent: self,
            matrix,
        };
        pair.verify()?;
        Ok(pair)
    }
    fn held(&self) -> Result<(), Failure> {
        let stamp = self.input.stamp;
        if self.input.size != stamp.len
            || Stamp::read(&self.file)? != stamp
            || Stamp::read(&self.dir.read_path(&self.input.path)?)? != stamp
            || self.path.canonicalize().map_err(|_| Payload)?.as_os_str() != self.path.as_os_str()
        {
            return Err(Payload);
        }
        self.dir.verify()?;
        Ok(())
    }
    pub fn verify(&self) -> Result<(), Failure> {
        self.generation.verify()?;
        self.check
            .verify_snapshot(self.vault, self.local, self.dir)?;
        self.held()?;
        self.generation.verify()?;
        Ok(())
    }
}
impl QuantizerSession<'_> {
    /// Exercise the application worker with the selected model and imported
    /// libraries. No executable permission, cacheable grant or model launch.
    pub fn check_parent_isolation(
        &self,
        parent: &SizingParent<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        parent.verify()?;
        self.verify_while(&mut cancelled)?;
        self.probe_parent(parent, None, &mut cancelled)?;
        self.verify_while(cancelled)?;
        parent.verify()
    }

    pub fn check_pair_isolation(
        &self,
        pair: &SizingPair<'_, '_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        pair.verify()?;
        self.verify_while(&mut cancelled)?;
        self.probe_parent(pair.parent, Some(pair), &mut cancelled)?;
        self.verify_while(cancelled)?;
        pair.verify()
    }

    pub(super) fn probe_parent(
        &self,
        parent: &SizingParent<'_>,
        pair: Option<&SizingPair<'_, '_>>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        if self.plan.home.identity() != parent.local.identity()
            || parent
                .generation
                .runtime_versions()?
                .child(self.plan.version)?
                .identity()
                != self.plan.root.identity()
        {
            return Err(Payload);
        }
        parent.verify()?;
        let private = if let Some(pair) = pair {
            if !std::ptr::eq(parent, pair.parent) {
                return Err(Payload);
            }
            Some(pair.stage_private(self.path.parent().ok_or(Payload)?, &mut cancelled)?)
        } else {
            None
        };
        let libraries: Vec<_> = self
            .plan
            .selection
            .files
            .keys()
            .filter(|name| {
                Path::new(name).file_name() != Some(std::ffi::OsStr::new("llama-quantize"))
            })
            .map(|name| Ok((self.path.join(name), self.tree.data_stamp(name)?)))
            .collect::<Result<_, Failure>>()?;
        if libraries.len() + 1 != self.plan.selection.files.len() {
            return Err(Payload);
        }
        let asset = private.as_ref().map(PrivateMatrix::asset).transpose()?;
        let probe = crate::supervision::check_quantizer_parent(
            &parent.path,
            parent.input.stamp,
            asset.as_ref().map(|(path, stamp)| (path.as_path(), *stamp)),
            &libraries,
            || {
                if cancelled() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                parent
                    .held()
                    .map_err(|_| std::io::ErrorKind::PermissionDenied)?;
                if let Some(copy) = &private {
                    copy.pair.matrix.verify_held().map_err(|e| e.0)?;
                    copy.tree.verify(&copy.path).map_err(|e| e.0)?;
                }
                self.tree
                    .verify(&self.path)
                    .map_err(|e| std::io::Error::from(e.0))
            },
        )
        .map_err(|_| Payload);
        if let Some(copy) = private {
            let verified = copy.verify();
            copy.remove()?;
            verified?;
        }
        probe?;
        parent.verify()
    }
}
