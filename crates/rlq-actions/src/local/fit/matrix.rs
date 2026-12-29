//! Check a separate importance matrix as local data. A tensor match
//! cannot establish the origin or quality of calibration measurements.
use super::*;
pub(super) struct Selection<'a> {
    pub folder: &'a Path,
    pub expected: Option<(&'a str, &'a str)>,
}
impl<'a> Selection<'a> {
    pub(super) fn new(folder: &'a Path, expected: Option<(&'a str, &'a str)>) -> Result<Self> {
        if let Some((model, matrix)) = expected
            && [model, matrix]
                .iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Fault::Invalid);
        }
        Ok(Self { folder, expected })
    }
}

impl Context {
    pub fn shrink_matrix(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
        folder: &str,
        expected: Option<(&str, &str)>,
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
            Some(Selection::new(Path::new(folder), expected)?),
        )
    }

    pub fn desktop_shrink_matrix(
        &self,
        model: &str,
        on: Option<&str>,
        context: Option<u64>,
        folder: &Path,
        expected: Option<(&str, &str)>,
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
            Some(Selection::new(folder, expected)?),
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
    pub(super) observed: disk::SizingMatrix,
    pub report: ImportanceMatrixCheck,
}
impl Checked {
    pub fn verify(&self) -> Result<()> {
        self.observed.verify().map_err(|_| Fault::Changed)
    }
}
pub(super) fn review(
    path: &Path,
    dir: &Directory,
    input: &disk::SizingInput,
    expected: Option<(&str, &str)>,
) -> Result<Checked> {
    let observed = disk::SizingMatrix::review(path, dir, input).map_err(|e| match e.0 {
        std::io::ErrorKind::InvalidData => Fault::Unsupported,
        _ => Fault::from(e),
    })?;
    if let Some((model, matrix)) = expected
        && !observed.matches(model, matrix)
    {
        return Err(Fault::Changed);
    }
    let summary = observed.summary();
    Ok(Checked {
        report: ImportanceMatrixCheck {
            private_bytes: observed.private_bytes(),
            private_sha256: observed.private_sha256().to_owned(),
            model_sha256: input.digest.clone(),
            hashes_matched: expected.is_some(),
            sha256: observed.digest().to_owned(),
            bytes: observed.bytes(),
            entries: summary.entries,
            matched_tensors: summary.matched_tensors,
            chunk_count: summary.chunk_count,
            chunk_size: summary.chunk_size,
        },
        observed,
    })
}
