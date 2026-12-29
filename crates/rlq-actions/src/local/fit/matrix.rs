//! Check a separate importance matrix as local data. A tensor match
//! cannot establish the origin or quality of calibration measurements.
use super::*;
use rlq_vault::fsx::Stamp;

impl Context {
    pub fn shrink_matrix(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
        folder: &str,
    ) -> Result<ShrinkCheck> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.inspect_shrink(
            selector,
            Self::shrink_host(on)?,
            context,
            None,
            None,
            Some(Path::new(folder)),
        )
    }

    pub fn desktop_shrink_matrix(
        &self,
        model: &str,
        on: Option<&str>,
        context: Option<u64>,
        folder: &Path,
    ) -> Result<ShrinkCheck> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if records::id(model).is_err() || context == Some(0) {
            return Err(Fault::Invalid);
        }
        host_path(folder.to_owned())?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let report = self.inspect_shrink(
            model,
            Self::shrink_host(on)?,
            context,
            None,
            None,
            Some(folder),
        )?;
        profile.verify(self, &binding)?;
        if report.model_id != model {
            return Err(Fault::Changed);
        }
        if !report.matrix_check_available
            || report.importance_matrix.is_none()
            || report.execution
            || report.quantizer_verified
            || report.conversion_kit_verified
            || report.candidate.is_some()
            || report.output_bytes.is_some()
            || report.workspace_bytes.is_some()
            || report.conversion_kit.is_some()
            || report.quantizer.is_some()
        {
            return Err(Fault::Restricted);
        }
        Ok(report)
    }
}

pub(super) struct Checked {
    observed: output::Observation,
    pub report: ImportanceMatrixCheck,
}
impl Checked {
    pub fn verify(&self) -> Result<()> {
        self.observed
            .directory
            .require_vault_location()
            .map_err(|_| Fault::Changed)?;
        self.observed.verify()
    }
}

pub(super) fn review(path: PathBuf, dir: &Directory, input: &disk::SizingInput) -> Result<Checked> {
    let (observed, _) = output::Input::Folder(path).open_named("imatrix.gguf")?;
    observed
        .directory
        .require_vault_location()
        .map_err(|_| Fault::Invalid)?;
    if !(1..=1 << 30).contains(&observed.stamp.len) {
        return Err(Fault::Unsupported);
    }
    let parent = dir.read_path(&input.path)?;
    if Stamp::read(&parent)? != input.stamp {
        return Err(Fault::Changed);
    }
    let summary = rlq_model::check_imatrix(&parent, &observed.file).map_err(|e| match e {
        rlq_model::Error::Io(kind) => Fault::from(Failure::io(kind)),
        _ => Fault::Unsupported,
    })?;
    let sha256 = disk::checked_digest(
        observed.file.try_clone().map_err(Failure::from)?,
        observed.stamp,
    )?;
    if Stamp::read(&parent)? != input.stamp {
        return Err(Fault::Changed);
    }
    observed.verify()?;
    Ok(Checked {
        report: ImportanceMatrixCheck {
            sha256,
            bytes: observed.stamp.len,
            entries: summary.entries,
            matched_tensors: summary.matched_tensors,
            chunk_count: summary.chunk_count,
            chunk_size: summary.chunk_size,
        },
        observed,
    })
}
