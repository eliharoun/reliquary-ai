//! An untrusted candidate is data only. No runtime or provenance is inferred.
use super::*;
use rlq_vault::fsx::Stamp;
const NAME: &str = "model.gguf";

pub(super) enum Input {
    Folder(Directory),
    Derived(Directory, Model),
}
pub(super) struct Checked {
    pub report: ShrinkOutput,
    directory: Directory,
    stamp: Stamp,
}
impl Checked {
    pub fn verify(&self) -> Result<()> {
        self.directory.verify()?;
        if (self.report.derived_model_id.is_none()
            && self.directory.entries()? != [(NAME.to_owned(), false)])
            || Stamp::read(&self.directory.read(NAME)?)? != self.stamp
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

pub(super) fn review(
    input: Input,
    layout: rlq_model::QuantizationLayout,
    host: &Hardware,
    context: u64,
    ceiling: u64,
    evidence: &rlq_vault::records::QuantizationEvidence<'_>,
    (unit, free): (u64, u64),
) -> Result<Checked> {
    let (directory, derived) = match input {
        Input::Folder(directory) => {
            if directory.entries()? != [(NAME.to_owned(), false)] {
                return Err(Fault::Unsupported);
            }
            (directory, None)
        }
        Input::Derived(directory, model) => (directory, Some(model)),
    };
    let mut file = directory.read(NAME)?;
    let stamp = Stamp::read(&file)?;
    if stamp.len == 0 || stamp.len > ceiling {
        return Err(Fault::Unsupported);
    }
    let facts = layout
        .check_output(&mut file)
        .map_err(|_| Fault::Unsupported)?;
    if rlq_model::role(NAME, Some(&facts)) != Role::Weights || Stamp::read(&file)? != stamp {
        return Err(Fault::Changed);
    }
    let estimate = estimate(stamp.len, 0, Some(&facts), Some(context), host)
        .map_err(|_| Fault::Unsupported)?;
    if estimate.kv_bytes.is_none()
        || estimate.qualified
        || estimate.rating == rlq_fit::Rating::TooLarge
    {
        return Err(Fault::Unsupported);
    }
    let (bytes, repair_bytes, peak_with_reserve_bytes) =
        disk::shrink_budget(stamp.len, evidence.sizes(), unit, free)?;
    if bytes != stamp.len {
        return Err(Fault::InsufficientSpace);
    }
    let sha256 = disk::checked_digest(file, stamp)?;
    let projected_content_id = evidence
        .projected_content_id(&sha256)
        .map_err(|_| Fault::Unsupported)?;
    if derived
        .as_ref()
        .is_some_and(|model| model.content_id != projected_content_id)
    {
        return Err(Fault::Changed);
    }
    let checked = Checked {
        stamp,
        directory,
        report: ShrinkOutput {
            projected_content_id,
            derived_model_id: derived.map(|model| model.id),
            sha256,
            estimate,
            repair_bytes,
            peak_with_reserve_bytes,
            measured: false,
        },
    };
    checked.verify()?;
    Ok(checked)
}
