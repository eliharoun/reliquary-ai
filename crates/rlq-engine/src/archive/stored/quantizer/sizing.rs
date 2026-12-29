//! Bound inputs for read-only sizing and separately approved conversion.
mod writer;
use super::*;
use rlq_vault::{
    disk::{Check, SizingInput, SizingMatrix},
    fsx::QuantizerOutput,
    layout::{Generation, Vault},
};
use std::fs::File;
pub use writer::QuantizedCandidate;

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
pub(super) const SOURCE: &str = "7b923e60af99239b876f33c192b736623ab573cf";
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
    /// Verify staged bytes against the held inputs. The result only
    /// describes structure and content, never execution or model quality.
    pub fn inspect_calibrated_output(
        &self,
        output: QuantizerOutput,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<rlq_vault::disk::CalibratedOutput, Failure> {
        let parent = self.parent;
        parent.target(output.limit())?;
        output.verify_home(parent.local)?;
        self.verify()?;
        let candidate = self
            .matrix
            .check_calibrated(parent.dir, &parent.input, output, || {
                cancelled() || parent.held().is_err()
            })?;
        self.verify()?;
        if cancelled() {
            return Err(Payload);
        }
        candidate.verify()?;
        Ok(candidate)
    }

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
    fn target(&self, target: u64) -> Result<(), Failure> {
        if target > (1 << 53)
            || target >= self.input.size
            || self
                .input
                .minimum_layout_bytes
                .is_none_or(|minimum| target < minimum)
        {
            return Err(Payload);
        }
        Ok(())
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

    /// Confirm that the worker can open one empty private output for writing.
    /// This never arms the quantizer, writes any model bytes or grants a launch.
    pub fn check_output_isolation(
        &self,
        pair: &SizingPair<'_, '_>,
        target: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        self.verify_while(&mut cancelled)?;
        self.probe_output(pair, target, &mut cancelled)?;
        self.verify_while(cancelled)?;
        pair.verify()
    }

    pub(super) fn probe_output(
        &self,
        pair: &SizingPair<'_, '_>,
        target: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        let parent = pair.parent;
        parent.target(target)?;
        self.require_profile(parent)?;
        if cancelled() {
            return Err(Payload);
        }
        pair.verify()?;
        let base = self.path.parent().ok_or(Payload)?;
        let libraries = self.libraries()?;
        let private = pair.stage_private(base, &mut cancelled)?;
        let result = (|| {
            let mut output = QuantizerOutput::new(parent.local, base, target)?;
            let probe = self.check_inputs(
                parent,
                Some(&private),
                &libraries,
                Some(&output),
                &mut cancelled,
            );
            output.remove()?;
            probe
        })();
        let verified = private.verify();
        private.remove()?;
        verified?;
        result?;
        pair.verify()
    }

    pub(super) fn probe_parent(
        &self,
        parent: &SizingParent<'_>,
        pair: Option<&SizingPair<'_, '_>>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        self.require_profile(parent)?;
        parent.verify()?;
        let private = if let Some(pair) = pair {
            if !std::ptr::eq(parent, pair.parent) {
                return Err(Payload);
            }
            Some(pair.stage_private(self.path.parent().ok_or(Payload)?, &mut cancelled)?)
        } else {
            None
        };
        let libraries = self.libraries()?;
        let probe = self.check_inputs(parent, private.as_ref(), &libraries, None, &mut cancelled);
        if let Some(copy) = private {
            let verified = copy.verify();
            copy.remove()?;
            verified?;
        }
        probe?;
        parent.verify()
    }

    fn libraries(&self) -> Result<Vec<(PathBuf, Stamp)>, Failure> {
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
        Ok(libraries)
    }

    fn check_inputs(
        &self,
        parent: &SizingParent<'_>,
        private: Option<&PrivateMatrix<'_, '_, '_>>,
        libraries: &[(PathBuf, Stamp)],
        output: Option<&QuantizerOutput>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        self.require_profile(parent)?;
        let asset = private.map(PrivateMatrix::asset).transpose()?;
        let matrix = asset.as_ref().map(|(path, stamp)| (path.as_path(), *stamp));
        let check = || -> std::io::Result<()> {
            if cancelled() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            parent
                .held()
                .map_err(|_| std::io::ErrorKind::PermissionDenied)?;
            if let Some(copy) = private {
                copy.pair.matrix.verify_held().map_err(|e| e.0)?;
                copy.tree.verify(&copy.path).map_err(|e| e.0)?;
            }
            self.tree
                .verify(&self.path)
                .map_err(|e| std::io::Error::from(e.0))
        };
        match output {
            Some(out) => crate::supervision::check_quantizer_output(
                (&parent.path, parent.input.stamp),
                matrix.ok_or(Payload)?,
                libraries,
                out,
                check,
            ),
            None => crate::supervision::check_quantizer_parent(
                &parent.path,
                parent.input.stamp,
                matrix,
                libraries,
                check,
            ),
        }
        .map_err(|_| Payload)
    }

    fn require_profile(&self, parent: &SizingParent<'_>) -> Result<(), Failure> {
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
        Ok(())
    }
}

/// Only a tensor payload estimate. Neither bound includes the GGUF header
/// or padding. Never use this to accept a file or grant conversion.
pub struct SizingEstimate {
    pub target_bytes: u64,
    pub minimum_tensor_bytes: u64,
    pub maximum_tensor_bytes: u64,
}

impl QuantizerSession<'_> {
    /// A separate, single-use sizing request. The caller must bind the
    /// target and manifest to approval and keep that approval live.
    pub fn estimate_target(
        mut self,
        pair: &SizingPair<'_, '_>,
        manifest_sha256: &str,
        target: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SizingEstimate, Failure> {
        let identity = &self.plan.selection.identity;
        if manifest_sha256 != identity.manifest
            || identity.commit != SOURCE
            || !matches!(
                approval::compare(identity, approval::approved()),
                approval::Decision::Exact(_)
            )
        {
            return Err(Authentication);
        }
        let parent = pair.parent;
        parent.target(target)?;
        if cancelled() {
            return Err(Payload);
        }
        self.require_profile(parent)?;
        pair.verify()?;
        self.verify_while(&mut cancelled)?;
        let private = pair.stage_private(self.path.parent().ok_or(Payload)?, &mut cancelled)?;
        let result = self.run_private(&private, target, None, &mut cancelled);
        let verified = private.verify();
        private.remove()?;
        verified?;
        let estimate = result?;
        self.verify_while(&mut cancelled)?;
        self.remove()?;
        pair.verify()?;
        if cancelled() {
            return Err(Payload);
        }
        Ok(estimate)
    }

    fn run_private(
        &mut self,
        private: &PrivateMatrix<'_, '_, '_>,
        target: u64,
        output: Option<&QuantizerOutput>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SizingEstimate, Failure> {
        use std::time::{Duration, Instant};
        let pair = private.pair;
        let parent = pair.parent;
        let libraries = self.libraries()?;
        self.check_inputs(parent, Some(private), &libraries, output, &mut cancelled)?;
        self.verify_while(&mut cancelled)?;
        let (matrix, stamp) = private.asset()?;
        let name = self
            .plan
            .selection
            .files
            .keys()
            .find(|p| Path::new(p).file_name() == Some(std::ffi::OsStr::new("llama-quantize")))
            .ok_or(Payload)?;
        let program = self.path.join(name);
        let executable = self.tree.arm_session_quantizer(
            &self.path,
            name,
            self.tree.data_stamp(name)?,
            &self.plan.selection.identity.program,
            &mut cancelled,
        )?;
        let request = crate::supervision::QuantizerSizing {
            program: &program,
            executable,
            model: (&parent.path, parent.input.stamp),
            matrix: (&matrix, stamp),
            libraries: &libraries,
            target,
            requantize: parent.input.requantize,
        };
        let mut last = None::<Instant>;
        let check = || -> std::io::Result<()> {
            if cancelled() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
                parent
                    .held()
                    .map_err(|_| std::io::ErrorKind::PermissionDenied)?;
                pair.matrix.verify_held().map_err(|e| e.0)?;
                private.tree.verify(&private.path).map_err(|e| e.0)?;
                self.tree.verify(&self.path).map_err(|e| e.0)?;
                last = Some(Instant::now());
            }
            Ok(())
        };
        let result = match output {
            Some(out) => request.write_target(out, check),
            None => request.estimate(check),
        };
        self.tree.disarm_session_quantizer()?.ok_or(Payload)?;
        let (minimum_tensor_bytes, maximum_tensor_bytes) = result.map_err(|_| Payload)?;
        Ok(SizingEstimate {
            target_bytes: target,
            minimum_tensor_bytes,
            maximum_tensor_bytes,
        })
    }
}
