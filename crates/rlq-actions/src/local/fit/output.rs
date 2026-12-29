//! An untrusted candidate is data only. No runtime or provenance is inferred.
use super::*;
use rlq_vault::fsx::Stamp;
const NAME: &str = "model.gguf";

impl Context {
    /// Offer signed relationships only. Checking the selected pair still
    /// requires a full scan of both models and comparison of their tensors.
    pub fn desktop_shrink_children(&self, model: &str) -> Result<serde_json::Value> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        records::id(model).map_err(|_| Fault::Invalid)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let models = self.list()?;
        let parent = models
            .iter()
            .find(|m| m.id == model)
            .ok_or(Fault::Missing)?;
        let pinned = |m: &Model| {
            if !m.confirmed {
                return Err(Fault::UnknownIdentity);
            }
            let (group, leaf) = m.location.split_once('/').ok_or(Fault::Damage)?;
            let directory = vault.models.child(group)?.child(leaf)?;
            let (record, replicas) = disk::metadata(&vault, &directory)?;
            let pin = record.pin();
            if pin.model.to_string() != m.id
                || pin.content != m.content_id
                || replicas.contains(&rlq_vault::inspect::Replica::Altered)
                || local.pin(vault.id, pin.model)?.as_ref() != Some(pin)
            {
                return Err(Fault::Changed);
            }
            Ok(record)
        };
        let original = pinned(parent)?;
        let mut children = Vec::new();
        for child in models.iter().filter(|m| m.confirmed && m.id != model) {
            let record = pinned(child)?;
            if original
                .manifest()
                .verify_quantized_child(record.manifest())
                .is_ok()
            {
                children.push(serde_json::json!({"id":child.id,"content_id":child.content_id}));
            }
        }
        generation.verify_vault(&vault, &self.vault)?;
        profile.verify(self, &binding)?;
        Ok(serde_json::json!({"parent_content_id":parent.content_id,"children":children}))
    }

    pub fn desktop_shrink_output(
        &self,
        model: &str,
        on: Option<&str>,
        context: Option<u64>,
        output: ShrinkCandidate<'_>,
    ) -> Result<ShrinkCheck> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if records::id(model).is_err() || context == Some(0) {
            return Err(Fault::Invalid);
        }
        let expected = match output {
            ShrinkCandidate::Folder(path) => {
                host_path(path.into())?;
                None
            }
            ShrinkCandidate::Derived(id) => {
                if id == model || records::id(id).is_err() {
                    return Err(Fault::Invalid);
                }
                Some(id)
            }
        };
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let report = self.inspect_shrink(
            model,
            Self::shrink_host(on)?,
            context,
            Some(output),
            None,
            None,
        )?;
        profile.verify(self, &binding)?;
        let candidate = report.candidate.as_ref().ok_or(Fault::Unsupported)?;
        if report.model_id != model || candidate.derived_model_id.as_deref() != expected {
            return Err(Fault::Changed);
        }
        if report.execution
            || report.quantizer_verified
            || report.conversion_kit_verified
            || report.quantizer.is_some()
            || report.conversion_kit.is_some()
            || candidate.measured
            || candidate.estimate.qualified
            || report.output_bytes != Some(candidate.estimate.weights_bytes)
            || report.workspace_bytes.is_some()
            || report.target.is_none()
        {
            return Err(Fault::Restricted);
        }
        Ok(report)
    }
}

pub(super) enum Input {
    Folder(PathBuf),
    Derived(Directory, Model),
}
pub(super) struct Checked {
    pub report: ShrinkOutput,
    observed: Observation,
}
impl Checked {
    pub fn verify(&self) -> Result<()> {
        self.observed.verify()
    }
}

struct Observation {
    directory: Directory,
    path: Option<PathBuf>,
    file: std::fs::File,
    stamp: Stamp,
}

impl Input {
    fn open(self) -> Result<(Observation, Option<Model>)> {
        let (directory, path, derived) = match self {
            Self::Folder(path) => {
                let directory = Directory::absolute(&path)?;
                if directory.entries()? != [(NAME.to_owned(), false)] {
                    return Err(Fault::Unsupported);
                }
                (directory, Some(path), None)
            }
            Self::Derived(directory, model) => (directory, None, Some(model)),
        };
        let file = directory.read(NAME)?;
        let stamp = Stamp::read(&file)?;
        Ok((
            Observation {
                directory,
                path,
                file,
                stamp,
            },
            derived,
        ))
    }
}

impl Observation {
    fn verify(&self) -> Result<()> {
        self.directory.verify()?;
        if (self.path.is_some() && self.directory.entries()? != [(NAME.to_owned(), false)])
            || Stamp::read(&self.file)? != self.stamp
            || Stamp::read(&self.directory.read(NAME)?)? != self.stamp
        {
            return Err(Fault::Changed);
        }
        // Absolute handles have no retained parent. Even identical files in
        // another folder must not stand in for the directory we inspected.
        if let Some(path) = &self.path {
            let named = Directory::absolute(path).map_err(|_| Fault::Changed)?;
            if named.identity() != self.directory.identity() {
                return Err(Fault::Changed);
            }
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
    let (mut observed, derived) = input.open()?;
    let stamp = observed.stamp;
    let file = &mut observed.file;
    let minimum = layout
        .minimum_layout_bytes()
        .map_err(|_| Fault::Unsupported)?
        .ok_or(Fault::Unsupported)?;
    if stamp.len < minimum || stamp.len > ceiling {
        return Err(Fault::Unsupported);
    }
    // Only the authenticated parent/child path may compare the saved
    // writer annotations. Never retry a failed folder check as a seal.
    let facts = if derived.is_some() {
        layout.check_saved_output(&mut *file)
    } else {
        layout.check_output(&mut *file)
    }
    .map_err(|_| Fault::Unsupported)?;
    if rlq_model::role(NAME, Some(&facts)) != Role::Weights || Stamp::read(file)? != stamp {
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
    let sha256 = disk::checked_digest(file.try_clone().map_err(Failure::from)?, stamp)?;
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
        observed,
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

#[test]
fn standalone_output_requires_the_original_named_directory() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let folder = tmp.join(name);
    let path = folder.join("candidate");
    root.mkdir("candidate")?.put_new(NAME, b"inert")?;
    let (observed, _) = Input::Folder(path.clone()).open()?;
    observed.verify()?;
    std::fs::rename(&path, folder.join("original")).map_err(|_| Fault::Storage)?;
    assert_eq!(observed.verify(), Err(Fault::Changed));
    std::os::unix::fs::symlink("original", &path).map_err(|_| Fault::Storage)?;
    assert_eq!(observed.verify(), Err(Fault::Changed));
    std::fs::remove_file(&path).map_err(|_| Fault::Storage)?;
    root.mkdir("candidate")?.put_new(NAME, b"inert")?;
    assert_eq!(observed.verify(), Err(Fault::Changed));
    let (new, _) = Input::Folder(path.clone()).open()?;
    new.verify()?;
    std::fs::rename(path.join(NAME), folder.join("old.gguf")).map_err(|_| Fault::Storage)?;
    root.child("candidate")?.put_new(NAME, b"inert")?;
    assert_eq!(new.verify(), Err(Fault::Changed));
    std::fs::remove_dir_all(folder).map_err(|_| Fault::Storage)
}
