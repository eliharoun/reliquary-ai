#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod chat_drill;
#[cfg(test)]
mod drill_tests;
mod generation;
mod matrix;
mod sizing;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use sizing::quantize_worker;
pub use sizing::{ConversionReview, SizingReview};
mod output;
use super::*;
use rlq_fit::{Hardware, estimate};
use rlq_model::{Candidate, Role};
use std::collections::BTreeMap;

#[cfg(test)]
use crate::fit::suggest_smaller;

#[derive(PartialEq, Eq)]
enum DrillEntry {
    Group(String, rlq_vault::fsx::Object),
    Invalid(String),
    Leaf(String, String, Result<(rlq_vault::fsx::Object, Model)>),
}

// Retain identities rather than open handles for the entire collection.
// Unreadable records have no usable ID and still get individual failure rows.
fn drill_inventory(v: &Vault, local: Option<&Directory>) -> Result<Vec<DrillEntry>> {
    let mut entries = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for (name, is_dir) in v.models.entries()? {
        if !is_dir {
            entries.push(DrillEntry::Invalid(name));
            continue;
        }
        let group = v.models.child(&name)?;
        entries.push(DrillEntry::Group(name.clone(), group.identity()));
        for (leaf, is_dir) in group.entries()? {
            if !is_dir {
                entries.push(DrillEntry::Invalid(format!("{name}/{leaf}")));
                continue;
            }
            let record = (|| {
                let dir = group.child(&leaf)?;
                let model = info(&dir, v, local, format!("{name}/{leaf}"))?;
                Ok((dir.identity(), model))
            })();
            if let Ok((_, model)) = &record
                && !ids.insert(model.id.clone())
            {
                return Err(Fault::Damage);
            }
            entries.push(DrillEntry::Leaf(name.clone(), leaf, record));
        }
        group.verify()?;
    }
    v.models.verify()?;
    Ok(entries)
}

impl Context {
    pub fn fit_listing(
        &self,
        selector: Option<&str>,
        on: Option<&str>,
        context: Option<u64>,
        device: &str,
        placement: Option<&str>,
        input: impl std::io::Read,
    ) -> Result<FitReport> {
        let host = crate::fit::listing_host(on, device, placement, input)?;
        let (mut report, _) = self.fit_on(selector, context, host, true)?;
        if on.is_none() {
            report.supplied_device = Some(device.to_owned());
        }
        Ok(report)
    }
    pub fn fit(
        &self,
        selector: Option<&str>,
        on: Option<&str>,
        context: Option<u64>,
    ) -> Result<FitReport> {
        let host = crate::fit::host(on)?;
        self.fit_on(selector, context, host, on.is_some())
            .map(|(report, _)| report)
    }
    fn fit_on(
        &self,
        selector: Option<&str>,
        context: Option<u64>,
        host: Hardware,
        hypothetical: bool,
    ) -> Result<(FitReport, Vec<Model>)> {
        if context == Some(0) {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        let generation = v.generation(&self.vault)?;
        let models = self.list()?;
        let selected = selector.map(|s| select_model(&models, s)).transpose()?;
        let mut estimates = vec![];
        let mut observations = Vec::new();
        for model in &models {
            if selected.as_ref().is_some_and(|id| id != &model.id) {
                continue;
            }
            let (group, leaf) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(group)?.child(leaf)?;
            let (reference, replicas) = disk::metadata(&v, &dir)?;
            if replicas.contains(&rlq_vault::inspect::Replica::Altered) {
                return Err(Fault::Altered);
            }
            if reference.pin().model.to_string() != model.id
                || reference.pin().content != model.content_id
            {
                return Err(Fault::Changed);
            }
            let mut headers = Vec::new();
            crate::fit::append_rows(
                &mut estimates,
                model.clone(),
                &reference.manifest().data,
                context,
                &host,
                |path, len| {
                    let file = dir.read_path(path)?;
                    let stamp = rlq_vault::fsx::Stamp::read(&file)?;
                    let (facts, names) =
                        rlq_model::gguf_named(&file).map_err(|_| Fault::Unsupported)?;
                    if stamp.len != len || rlq_vault::fsx::Stamp::read(&file)? != stamp {
                        return Err(Fault::Changed);
                    }
                    headers.push((path.to_owned(), stamp));
                    Ok((facts, names))
                },
            )?;
            dir.verify()?;
            observations.push((
                group,
                leaf,
                dir.identity(),
                reference.pin().clone(),
                replicas,
                headers,
            ));
        }
        // A later shard or model can take time to parse. Reopen the names
        // before using any earlier estimate in a recommendation or baseline.
        for (group, leaf, identity, pin, replicas, headers) in observations {
            let dir = v.models.child(group)?.child(leaf)?;
            let (reference, current) = disk::metadata(&v, &dir)?;
            if current.contains(&rlq_vault::inspect::Replica::Altered) {
                return Err(Fault::Altered);
            }
            if identity != dir.identity() || &pin != reference.pin() || replicas != current {
                return Err(Fault::Changed);
            }
            for (path, stamp) in headers {
                if rlq_vault::fsx::Stamp::read(&dir.read_path(&path)?)? != stamp {
                    return Err(Fault::Changed);
                }
            }
            dir.verify()?;
        }
        if self.list()? != models {
            return Err(Fault::Changed);
        }
        v.unchanged()?;
        generation.verify_vault(&v, &self.vault)?;
        Ok((
            crate::fit::report(estimates, selector.is_none(), host, hypothetical)?,
            models,
        ))
    }
}

impl DriveRead {
    fn new(speed: u64, bytes: u64, same_volume: bool, free: u64) -> Result<Self> {
        let copy_peak_bytes = fresh_copy_peak(bytes)?;
        let required_local_bytes = copy_peak_bytes.checked_add(2 << 30).ok_or(Fault::Invalid)?;
        Ok(Self {
            sample_bytes: disk::SAMPLE_BYTES,
            bytes_per_second: speed,
            below_threshold: speed < 200_000_000,
            same_volume,
            copy_bytes: bytes,
            copy_peak_bytes,
            runtime_peak_bytes: None,
            required_local_bytes,
            local_shortfall_bytes: required_local_bytes.saturating_sub(free),
            local_space_sufficient: required_local_bytes <= free,
        })
    }
    fn with_runtime(&mut self, cache: u64, session: u64, free: u64) -> Result<()> {
        let peak = cache.checked_add(session).ok_or(Fault::Invalid)?;
        let required = self
            .copy_peak_bytes
            .checked_add(peak)
            .and_then(|n| n.checked_add(2 << 30))
            .ok_or(Fault::Invalid)?;
        self.runtime_peak_bytes = Some(peak);
        self.required_local_bytes = required;
        self.local_shortfall_bytes = required.saturating_sub(free);
        self.local_space_sufficient = required <= free;
        Ok(())
    }
}

impl Context {
    pub fn run_check(&self, selector: &str, context: Option<u64>) -> Result<RunCheck> {
        if context == Some(0) {
            return Err(Fault::Invalid);
        }
        self.inspect_run(selector, context, None)
    }
    /// Offline gallery preview. A release pin selects a candidate only under
    /// the separately supplied key. Neither input grants execution authority.
    pub fn desktop_run_check(
        &self,
        model: &str,
        context: Option<u64>,
        key: Option<&str>,
        pin: Option<&str>,
    ) -> Result<RunCheck> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if records::id(model).is_err() || context == Some(0) || (key.is_none() && pin.is_some()) {
            return Err(Fault::Invalid);
        }
        if let Some(key) = key {
            Self::validate_runtime_key(key, pin)?;
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let report = self.inspect_run(model, context, key.map(|k| (k, pin)))?;
        profile.verify(self, &binding)?;
        if report.model_id != model {
            return Err(Fault::Changed);
        }
        if report.execution
            || report.history
            || report
                .runtime
                .as_ref()
                .is_some_and(|candidate| candidate.launch_authorized || candidate.loader_verified)
        {
            return Err(Fault::Restricted);
        }
        Ok(report)
    }

    fn inspect_run(
        &self,
        selector: &str,
        context: Option<u64>,
        review: Option<(&str, Option<&str>)>,
    ) -> Result<RunCheck> {
        let generation = self.open()?.generation(&self.vault)?;
        let (v, dir, model) = self.resolve(selector)?;
        generation
            .verify_vault(&v, &self.vault)
            .map_err(|_| Fault::Changed)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let (check, rate) = disk::inspect_run(&v, &local, &dir)?;
        if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        let bytes = model.total_bytes;
        let expected = self.offline_desktop().then(|| model.clone());
        let (mut report, selection) = self.assess_inputs(&v, &dir, model, check, context)?;
        if let Some(speed) = rate
            && matches!(report.status, RunStatus::MissingRuntime)
        {
            report.drive_read = Some(DriveRead::new(
                speed,
                bytes,
                local.identity().device == dir.identity().device,
                local.available()?.1,
            )?);
        }
        let verify = || -> Result<()> {
            dir.verify()?;
            v.unchanged()?;
            generation.verify().map_err(|_| Fault::Changed)
        };
        if review.is_some() {
            verify()?;
        }
        if let Some((key, pin)) = review
            && matches!(report.status, RunStatus::MissingRuntime)
            && let Some(candidate) =
                generation::Reviews::default().choose(self, &v, key, pin, &report)?
        {
            if let Some(read) = report.drive_read.as_mut() {
                let free = self
                    .local(false)?
                    .ok_or(Fault::UnknownIdentity)?
                    .available()?
                    .1;
                read.with_runtime(
                    candidate.cache_peak_bytes,
                    candidate.session_peak_bytes,
                    free,
                )?;
            }
            report.runtime = Some(candidate);
            report.status = RunStatus::RuntimeChecksPending;
        }
        if let Some(selection) = selection {
            self.verify_input(&v, &selection)?;
        }
        if let Some(expected) = expected
            && info(&dir, &v, Some(&local), expected.location.clone())? != expected
        {
            return Err(Fault::Changed);
        }
        verify()?;
        Ok(report)
    }

    pub fn review_stored_run(
        &self,
        selector: &str,
        context: Option<u64>,
        key: &str,
        pin: Option<&str>,
    ) -> Result<RunCheck> {
        self.validate_runtime_review(key, pin)?;
        self.inspect_run(selector, context, Some((key, pin)))
    }

    pub(super) fn verify_input(
        &self,
        vault: &Vault,
        input: &rlq_engine::inputs::InputReview,
    ) -> Result<()> {
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        input.verify(vault, &local).map_err(|_| Fault::Changed)?;
        if self
            .local(false)?
            .is_none_or(|dir| dir.identity() != local.identity())
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(super) fn validate_runtime_review(&self, key: &str, pin: Option<&str>) -> Result<()> {
        if self.caller != "cli" {
            return Err(Fault::Invalid);
        }
        Self::validate_runtime_key(key, pin)
    }

    pub(super) fn validate_runtime_key(key: &str, pin: Option<&str>) -> Result<()> {
        if pin.is_some_and(|p| !rlq_engine::release::stable_tag(p)) {
            return Err(Fault::Invalid);
        }
        records::public(key).map_err(|_| Fault::UnknownIdentity)?;
        Ok(())
    }

    pub(super) fn native_candidate(
        &self,
        v: &Vault,
        key: &str,
        pin: Option<&str>,
    ) -> Result<Option<rlq_engine::release::Candidate>> {
        let Some((target, os)) = rlq_fit::native_runtime() else {
            return Ok(None);
        };
        if let Some(engines) = optional(v.root.child("engines"))?
            && let Some(versions) = optional(engines.child("llama.cpp"))?
        {
            let home = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
            return rlq_engine::archive::stored::select(&versions, &home, target, &os, key, pin)
                .map_err(engine_cache::fault);
        }
        Ok(None)
    }
    pub(super) fn assess(
        &self,
        vault: &Vault,
        dir: &Directory,
        model: Model,
        check: Check,
        context: Option<u64>,
    ) -> Result<RunCheck> {
        self.assess_inputs(vault, dir, model, check, context)
            .map(|(report, _)| report)
    }
    pub(super) fn assess_inputs(
        &self,
        vault: &Vault,
        dir: &Directory,
        model: Model,
        check: Check,
        context: Option<u64>,
    ) -> Result<(RunCheck, Option<rlq_engine::inputs::InputReview>)> {
        let (report, selected) = self.assess_selection(vault, dir, model, check, context)?;
        let review = selected
            .map(|s| s.into_review().ok_or(Fault::Changed))
            .transpose()?;
        Ok((report, review))
    }
    pub(super) fn assess_selection(
        &self,
        vault: &Vault,
        dir: &Directory,
        model: Model,
        check: Check,
        context: Option<u64>,
    ) -> Result<(RunCheck, Option<rlq_engine::inputs::SelectedInputs>)> {
        if !model.confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if !check.intact() {
            return Err(Fault::Damage);
        }
        let (reference, _) = disk::metadata(vault, dir)?;
        if *reference.pin() != check.pin {
            return Err(Fault::Changed);
        }
        let field = |key: &str| {
            reference
                .manifest()
                .data
                .pointer(key)
                .and_then(|x| x.as_str())
        };
        let mut selection = None;
        let mut inputs = None;
        let status = if field("/variant/purpose") != Some("ready") {
            RunStatus::ArchiveOnly
        } else if field("/capabilities/chat") == Some("incomplete") {
            RunStatus::Incomplete
        } else {
            let entry = field("/variant/entry")
                .and_then(|p| p.strip_prefix("files/"))
                .ok_or(Fault::Damage)?;
            let facts =
                rlq_model::gguf(&dir.read_path(field("/variant/entry").ok_or(Fault::Damage)?)?)
                    .map_err(|_| Fault::Unsupported)?;
            if !facts.tokenizer || !facts.template {
                RunStatus::Incomplete
            } else {
                let fit = self.fit(Some(&model.id), None, context)?;
                let row = fit
                    .estimates
                    .iter()
                    .find(|row| row.variant.as_deref() == Some(entry))
                    .ok_or(Fault::Unsupported)?;
                if let Some(limit) = &row.context_exceeded {
                    return Err(Fault::ContextExceeded(limit.clone()));
                }
                let row = row.estimate.as_ref().ok_or(Fault::Unsupported)?;
                match row.rating {
                    rlq_fit::Rating::TooLarge => RunStatus::TooLarge,
                    _ if row.qualified => RunStatus::Unsupported,
                    _ => {
                        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                        let root = self.vault.join("models").join(&model.location);
                        let (selected, summary) = rlq_engine::inputs::SelectedInputs::review(
                            &check,
                            vault,
                            &local,
                            dir,
                            &root,
                            row.context,
                            &self.vault,
                        )?;
                        selection = Some(selected);
                        inputs = Some(summary);
                        RunStatus::MissingRuntime
                    }
                }
            }
        };
        Ok((
            RunCheck {
                inputs,
                drive_read: None,
                measurement: None,
                runtime: None,
                model_id: model.id,
                status,
                execution: false,
                history: false,
            },
            selection,
        ))
    }
}

impl Context {
    pub fn drill(&self) -> Result<Drill> {
        self.inspect_drill_with(None, || Ok(()))
    }

    pub fn drill_with_runtime(&self, key: &str, pin: Option<&str>) -> Result<Drill> {
        // Offline inspections may use a one-time desktop verification key.
        if !matches!(self.caller.as_str(), "cli" | "desktop") {
            return Err(Fault::Invalid);
        }
        Self::validate_runtime_key(key, pin)?;
        self.inspect_drill_with(Some((key, pin)), || Ok(()))
    }

    fn inspect_drill_with(
        &self,
        review: Option<(&str, Option<&str>)>,
        before_recheck: impl FnOnce() -> Result<()>,
    ) -> Result<Drill> {
        if !self.offline {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        let local = self.local(false)?;
        let generation = v.generation(&self.vault)?;
        let markers = || -> Result<_> {
            Ok((
                inspect_all::stamp(local.as_ref(), "host.id")?,
                inspect_all::stamp(local.as_ref(), "drives.json")?,
            ))
        };
        let original = markers()?;
        // The runtime key has no authority over recovery media. Inspect names only.
        let inventory = || rlq_vault::kit::Media::installed_ids(&v.recovery);
        let initial_kits = inventory();
        let mut outcomes = vec![];
        let mut reads = disk::RunReads::new(&v);
        let mut copies = Vec::new();
        let failed = RunCheck::failed;
        let models = drill_inventory(&v, local.as_ref())?;
        let mut observations = Vec::new();
        let mut stable = true;
        let observe = |dir: &Directory, id: &str| -> Result<_> {
            let pin = inspect_all::stamp(local.as_ref(), &format!("{}-{id}.pin", v.id))?;
            Ok((pin, disk::inspection_snapshot(dir)?))
        };
        for entry in &models {
            let (name, leaf, record) = match entry {
                DrillEntry::Group(..) => continue,
                DrillEntry::Invalid(_) => {
                    outcomes.push(failed(String::new()));
                    continue;
                }
                DrillEntry::Leaf(name, leaf, record) => (name, leaf, record),
            };
            let mut id = String::new();
            let inspect = || -> Result<RunCheck> {
                let (identity, model) = record.clone()?;
                id.clone_from(&model.id);
                let dir = v.models.child(name)?.child(leaf)?;
                if dir.identity() != identity {
                    return Err(Fault::Changed);
                }
                let observed = observe(&dir, &id)?;
                let check = match &local {
                    Some(profile) => reads.inspect(profile, &dir)?,
                    None => disk::inspect_unconfirmed(&v, &dir)?,
                };
                // Even a model without runnable inputs can contribute to the
                // shared read sample. Retain stamps, never an open FD per row.
                if !check.matches_snapshot(&observed.1)
                    || check.pin.vault != v.id
                    || check.report.identity_confirmed != model.confirmed
                    || check.pin.model.to_string() != model.id
                    || check.pin.content != model.content_id
                {
                    stable = false;
                    return Err(Fault::Changed);
                }
                observations.push((outcomes.len(), name, leaf, observed));
                if !model.confirmed {
                    if !check.integrity_matches() || check.report.identity_confirmed {
                        return Err(Fault::Damage);
                    }
                    return Ok(RunCheck {
                        status: RunStatus::IdentityUnconfirmed,
                        ..failed(model.id)
                    });
                }
                let bytes = model.total_bytes;
                let (row, selection) = self.assess_inputs(&v, &dir, model, check, None)?;
                if let Some(selection) = selection {
                    copies.push((outcomes.len(), bytes, selection));
                }
                Ok(row)
            };
            let mut inspect = inspect;
            let result = match inspect() {
                Ok(ok) => ok,
                Err(Fault::Unsupported) => RunCheck {
                    status: RunStatus::Unsupported,
                    ..failed(id)
                },
                Err(_) => failed(id),
            };
            outcomes.push(result)
        }
        // Reuse verified candidates within this drill only. Each model has
        // its own input binding and may prefer a different release.
        let mut reviews = generation::Reviews::default();
        if let Some((key, pin)) = review {
            for row in outcomes
                .iter_mut()
                .filter(|r| matches!(r.status, RunStatus::MissingRuntime))
            {
                match reviews.choose(self, &v, key, pin, row) {
                    Ok(Some(candidate)) => {
                        row.runtime = Some(candidate);
                        row.status = RunStatus::RuntimeChecksPending;
                    }
                    Ok(None) => (),
                    Err(Fault::Damage | Fault::UnknownIdentity) => {
                        row.status = RunStatus::RuntimeVerificationFailed;
                    }
                    Err(fault) => return Err(fault),
                }
            }
        }
        before_recheck()?;
        if let Some((key, _)) = review {
            reviews.recheck(self, &v, key, &mut outcomes)?;
        }
        for (index, _, selection) in &copies {
            if self.verify_input(&v, selection).is_err() {
                let row = outcomes.get_mut(*index).ok_or(Fault::Changed)?;
                *row = failed(row.model_id.clone());
                stable = false;
            }
        }
        for (index, name, leaf, expected) in observations {
            let row = outcomes.get_mut(index).ok_or(Fault::Changed)?;
            let current = || -> Result<_> {
                let dir = v.models.child(name)?.child(leaf)?;
                observe(&dir, &row.model_id)
            };
            if current().ok().as_ref() != Some(&expected) {
                *row = failed(row.model_id.clone());
                stable = false;
            }
        }
        // A stale row may have supplied the shared read sample.
        if stable
            && let Some(speed) = reads.rate()
            && !copies.is_empty()
        {
            let home = local.as_ref().ok_or(Fault::UnknownIdentity)?;
            let same = home.identity().device == v.root.identity().device;
            let free = home.available()?.1;
            for (index, bytes, _) in copies {
                let row = outcomes.get_mut(index).ok_or(Fault::Changed)?;
                let mut read = DriveRead::new(speed, bytes, same, free)?;
                if let Some(runtime) = &row.runtime {
                    read.with_runtime(runtime.cache_peak_bytes, runtime.session_peak_bytes, free)?;
                }
                row.drive_read = Some(read);
            }
        }
        if drill_inventory(&v, local.as_ref())? != models
            || markers()? != original
            || self.local(false)?.as_ref().map(Directory::identity)
                != local.as_ref().map(Directory::identity)
        {
            return Err(Fault::Changed);
        }
        let final_kits = inventory();
        v.unchanged()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        Ok(Drill::offline_report(outcomes, initial_kits, final_kits))
    }
}
enum ShrinkHost {
    Local,
    Hypothetical(Hardware),
    Inventory,
}

impl Context {
    pub(super) fn inventory_shrink(&self, selector: &str) -> Result<ShrinkCheck> {
        self.inspect_shrink(selector, ShrinkHost::Inventory, None, None, None, None)
    }
    pub fn shrink_check(&self, selector: &str) -> Result<ShrinkCheck> {
        self.shrink_on(selector, None, None)
    }
    pub fn shrink_on(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
    ) -> Result<ShrinkCheck> {
        self.shrink_preview(selector, on, context, None)
    }

    pub fn shrink_preview(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
        output: Option<&str>,
    ) -> Result<ShrinkCheck> {
        self.shrink_preview_with_tool(selector, on, context, output, None)
    }
    pub fn shrink_preview_with_tool(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
        output: Option<&str>,
        kit: Option<ShrinkTool<'_>>,
    ) -> Result<ShrinkCheck> {
        self.shrink_candidate(
            selector,
            on,
            context,
            output.map(ShrinkCandidate::Folder),
            kit,
        )
    }
    pub fn shrink_candidate(
        &self,
        selector: &str,
        on: Option<&str>,
        context: Option<u64>,
        output: Option<ShrinkCandidate<'_>>,
        kit: Option<ShrinkTool<'_>>,
    ) -> Result<ShrinkCheck> {
        if (output.is_some() || kit.is_some()) && self.caller != "cli" {
            return Err(Fault::Invalid);
        }
        self.inspect_shrink(selector, Self::shrink_host(on)?, context, output, kit, None)
    }
    fn shrink_host(on: Option<&str>) -> Result<ShrinkHost> {
        let host = match on {
            Some(spec) => ShrinkHost::Hypothetical(
                Hardware::parse(spec).map_err(|_| Fault::HardwareDescription)?,
            ),
            None => ShrinkHost::Local,
        };
        Ok(host)
    }

    /// A desktop tool check accepts a single installed selection and no
    /// output path. Verifying the inventory never authorizes execution.
    pub fn desktop_shrink_tool(
        &self,
        model: &str,
        on: Option<&str>,
        context: Option<u64>,
        tool: ShrinkTool<'_>,
    ) -> Result<ShrinkCheck> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if records::id(model).is_err() || context == Some(0) {
            return Err(Fault::Invalid);
        }
        let selection = match &tool {
            ShrinkTool::Conversion(s) if rlq_vault::kit::TARGETS.contains(&s.target) => s,
            ShrinkTool::Quantizer(s)
                if !s.target.ends_with("-cudart")
                    && rlq_engine::release::STANDARD
                        .iter()
                        .chain(rlq_engine::release::EXTRA)
                        .any(|(id, _)| *id == s.target) =>
            {
                s
            }
            _ => return Err(Fault::Invalid),
        };
        Self::validate_runtime_key(selection.key, Some(selection.release))?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let report = self.inspect_shrink(
            model,
            Self::shrink_host(on)?,
            context,
            None,
            Some(tool),
            None,
        )?;
        profile.verify(self, &binding)?;
        if report.model_id != model {
            return Err(Fault::Changed);
        }
        if report.execution
            || report.candidate.is_some()
            || report.quantizer_verified
            || report.output_bytes.is_some()
            || report.workspace_bytes.is_some()
            || report.conversion_kit.is_some() == report.quantizer.is_some()
            || report.conversion_kit_verified != report.conversion_kit.is_some()
            || report
                .conversion_kit
                .as_ref()
                .is_some_and(|kit| kit.qualified)
        {
            return Err(Fault::Restricted);
        }
        Ok(report)
    }
    fn inspect_shrink(
        &self,
        selector: &str,
        machine: ShrinkHost,
        context: Option<u64>,
        output: Option<ShrinkCandidate<'_>>,
        kit: Option<ShrinkTool<'_>>,
        matrix_folder: Option<matrix::Selection<'_>>,
    ) -> Result<ShrinkCheck> {
        Ok(self
            .inspect_inputs(selector, machine, context, output, kit, matrix_folder)?
            .0)
    }
    fn inspect_inputs(
        &self,
        selector: &str,
        machine: ShrinkHost,
        context: Option<u64>,
        output: Option<ShrinkCandidate<'_>>,
        kit: Option<ShrinkTool<'_>>,
        matrix_folder: Option<matrix::Selection<'_>>,
    ) -> Result<(ShrinkCheck, sizing::Observation)> {
        let requests = [output.is_some(), kit.is_some(), matrix_folder.is_some()]
            .into_iter()
            .filter(|v| *v)
            .count();
        if requests > 1 || requests == 1 && self.caller != "cli" && !self.offline_desktop() {
            return Err(Fault::Invalid);
        }
        let mut headers = rlq_model::ShrinkHeaders::default();
        let mut layout = output.map(|_| rlq_model::QuantizationLayout::default());
        let mut candidate = None;
        let mut sealed = None;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        if context == Some(0) {
            return Err(Fault::Invalid);
        }
        let generation = self.open()?.generation(&self.vault)?;
        let (v, dir, m, c) = self.scan(selector)?;
        generation
            .verify_vault(&v, &self.vault)
            .map_err(|_| Fault::Changed)?;
        if !m.confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if !c.intact() {
            return Err(Fault::Damage);
        }
        let (r, _) = disk::metadata(&v, &dir)?;
        if *r.pin() != c.pin {
            return Err(Fault::Changed);
        }
        let mut candidates = vec![];
        let mut precision = true;
        let mut names = std::collections::BTreeSet::new();
        let mut originals = Vec::new();
        let mut weight_bytes = 0u64;
        for item in r
            .manifest()
            .data
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or(Fault::Damage)?
        {
            let path = item
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or(Fault::Damage)?;
            let rel = path.strip_prefix("files/").ok_or(Fault::Damage)?;
            let lower = rel.to_ascii_lowercase();
            if lower.ends_with(".safetensors.index.json") {
                if !rel.ends_with(".safetensors.index.json") {
                    return Err(Fault::Unsupported);
                }
                originals.push(rel);
                continue;
            }
            let len = item
                .get("size")
                .and_then(|s| s.as_u64())
                .ok_or(Fault::Damage)?;
            if !lower.ends_with(".gguf") && !lower.ends_with(".safetensors") {
                continue;
            }
            weight_bytes = weight_bytes.checked_add(len).ok_or(Fault::Damage)?;
            if lower.ends_with(".safetensors") {
                if !rel.ends_with(".safetensors") || rlq_model::role(rel, None) != Role::Weights {
                    return Err(Fault::Unsupported);
                }
                originals.push(rel);
                continue;
            }
            let facts = if let Some(parent) = layout.take() {
                let (updated, facts) = parent
                    .add_parent(dir.read_path(path)?)
                    .map_err(|_| Fault::Unsupported)?;
                layout = Some(updated);
                facts
            } else {
                let (facts, part) = headers
                    .inspect(dir.read_path(path)?)
                    .map_err(|_| Fault::Unsupported)?;
                if names.len().saturating_add(part.len()) > 1_000_000
                    || !part.into_iter().all(|n| names.insert(n))
                {
                    return Err(Fault::Unsupported);
                }
                facts
            };
            if rlq_model::role(rel, Some(&facts)) != Role::Weights {
                return Err(Fault::Unsupported);
            }
            precision &= facts.shrinkable();
            candidates.push(Candidate { path: rel, facts });
        }
        let variants = rlq_model::variants(&candidates);
        let eligible_precision = precision && variants.as_ref().is_ok_and(|v| v.len() == 1);
        let (input_kind, tensor_count) = match (candidates.is_empty(), originals.is_empty()) {
            (true, true) => (ShrinkInput::Unsupported, 0),
            (false, true) => (
                ShrinkInput::Gguf,
                layout.as_ref().map_or(names.len(), |l| l.count()),
            ),
            (true, false) => (
                ShrinkInput::Safetensors,
                disk::safetensor_set(&dir.child("files")?, &originals)
                    .map_err(|_| Fault::Unsupported)?,
            ),
            (false, false) => return Err(Fault::Unsupported),
        };
        let (unit, free_bytes) = v.staging.available()?;
        let mut target = None;
        if eligible_precision
            && !matches!(machine, ShrinkHost::Inventory)
            && !v.staging.fat_file_limit()?
        {
            let evidence = r
                .manifest()
                .quantization_evidence()
                .map_err(|_| Fault::Unsupported)?;
            let retained = evidence.sizes();
            let primary = variants
                .as_ref()
                .ok()
                .and_then(|v| v.first())
                .and_then(|v| v.paths.first())
                .ok_or(Fault::Damage)?;
            let unusual = candidates.iter().any(|f| f.facts.nonstandard_attention);
            let facts = &mut candidates
                .iter_mut()
                .find(|f| f.path == *primary)
                .ok_or(Fault::Damage)?
                .facts;
            facts.nonstandard_attention |= unusual;
            if let (Some(requested), Some(maximum)) = (context, facts.context)
                && requested > maximum
            {
                return Err(Fault::ContextExceeded(ContextExceeded {
                    requested,
                    maximum,
                }));
            }
            if facts.context.is_some() {
                let (host, hypothetical) = match machine {
                    ShrinkHost::Local => {
                        (Hardware::detect().map_err(|_| Fault::Unsupported)?, false)
                    }
                    ShrinkHost::Hypothetical(host) => (host, true),
                    ShrinkHost::Inventory => return Err(Fault::Restricted),
                };
                let parent = estimate(weight_bytes, 0, Some(facts), context, &host)
                    .map_err(|_| Fault::Invalid)?;
                if let (Some(kv_bytes), Some(memory_ceiling_bytes)) =
                    (parent.kv_bytes, parent.shrink_ceiling())
                {
                    let (weight_ceiling_bytes, repair_at_ceiling_bytes, peak_with_reserve_bytes) =
                        disk::shrink_budget(memory_ceiling_bytes, retained, unit, free_bytes)?;
                    let minimum_layout_bytes = match &layout {
                        Some(full) => full.minimum_layout_bytes(),
                        None => headers.minimum_layout_bytes(),
                    }
                    .map_err(|_| Fault::Unsupported)?;
                    if let (Some(output), Some(layout)) = (output, layout) {
                        if minimum_layout_bytes.is_none_or(|n| n > weight_ceiling_bytes) {
                            return Err(Fault::Unsupported);
                        }
                        let input = match output {
                            ShrinkCandidate::Folder(path) => {
                                let path = host_path(path.into())?;
                                separate(&path, &self.home)?;
                                separate(&path, &self.vault)?;
                                output::Input::Folder(path)
                            }
                            ShrinkCandidate::Derived(id) => {
                                let (vault, child, model, check) = self.scan(id)?;
                                generation
                                    .verify_vault(&vault, &self.vault)
                                    .map_err(|_| Fault::Changed)?;
                                if !model.confirmed {
                                    return Err(Fault::UnknownIdentity);
                                }
                                if !check.intact() {
                                    return Err(Fault::Damage);
                                }
                                let (record, _) = disk::metadata(&vault, &child)?;
                                if record.pin() != &check.pin {
                                    return Err(Fault::Changed);
                                }
                                r.manifest()
                                    .verify_quantized_child(record.manifest())
                                    .map_err(|_| Fault::Unsupported)?;
                                let files = child.child("files")?;
                                sealed = Some((child, check));
                                output::Input::Derived(files, model)
                            }
                        };
                        candidate = Some(output::review(
                            input,
                            layout,
                            &host,
                            parent.context,
                            weight_ceiling_bytes,
                            &evidence,
                            (unit, free_bytes),
                        )?);
                    }
                    target = Some(ShrinkBudget {
                        hypothetical,
                        context: parent.context,
                        kv_bytes,
                        memory_ceiling_bytes,
                        weight_ceiling_bytes,
                        minimum_layout_bytes,
                        retained_bytes: retained
                            .iter()
                            .try_fold(0u64, |a, (_, n)| a.checked_add(*n))
                            .ok_or(Fault::Damage)?,
                        repair_at_ceiling_bytes,
                        peak_with_reserve_bytes,
                    });
                }
            }
        }
        let matrix_check_available = eligible_precision
            && matches!(input_kind, ShrinkInput::Gguf)
            && matches!(candidates.as_slice(),[single] if single.facts.split.is_none());
        let matrix = if let Some(selection) = matrix_folder {
            if !matrix_check_available {
                return Err(Fault::Unsupported);
            }
            let input = c
                .sizing_input(&v, &local, &dir)
                .map_err(|_| Fault::Unsupported)?;
            let path = host_path(selection.folder.to_owned())?;
            separate(&path, &self.home)?;
            separate(&path, &self.vault)?;
            outside_remembered(&self.raw_catalogue()?, &path)?;
            Some(matrix::review(&path, &dir, &input, selection.expected)?)
        } else {
            None
        };
        let (conversion_kit, quantizer) = match kit {
            Some(ShrinkTool::Conversion(selection))
                if matches!(input_kind, ShrinkInput::Safetensors) =>
            {
                (Some(conversion::shrink_proof(&v.root, selection)?), None)
            }
            Some(ShrinkTool::Quantizer(selection))
                if eligible_precision && matches!(input_kind, ShrinkInput::Gguf) =>
            {
                (
                    None,
                    Some(conversion::quantizer_proof(&v.root, &local, selection)?),
                )
            }
            Some(_) => return Err(Fault::Unsupported),
            None => (None, None),
        };
        if output.is_some() && candidate.is_none() {
            return Err(Fault::Unsupported);
        }
        if let Some((child, check)) = sealed {
            check
                .verify_snapshot(&v, &local, &child)
                .map_err(|_| Fault::Changed)?;
        }
        c.verify_snapshot(&v, &local, &dir)
            .map_err(|_| Fault::Changed)?;
        generation.verify().map_err(|_| Fault::Changed)?;
        if Directory::absolute(&self.home)?.identity() != local.identity() {
            return Err(Fault::Changed);
        }
        if let Some(result) = &candidate {
            result.verify()?;
            let (current, remaining) = v.staging.available()?;
            if unit != current || remaining < result.report.peak_with_reserve_bytes {
                return Err(Fault::Changed);
            }
        }
        if let Some(checked) = &matrix {
            checked.verify()?;
        }
        let (importance_matrix, observed) = matrix.map(|m| (m.report, m.observed)).unzip();
        let scan = sizing::Observation {
            v,
            dir,
            local,
            check: c,
            generation,
            matrix: observed,
            location: m.location,
        };
        Ok((
            ShrinkCheck {
                matrix_check_available,
                importance_matrix,
                output_bytes: candidate.as_ref().map(|r| r.report.estimate.weights_bytes),
                candidate: candidate.map(|r| r.report),
                target,
                parent_content_id: m.content_id,
                input_kind,
                weight_bytes,
                tensor_count,
                free_bytes,
                budget_bytes: free_bytes.saturating_sub(2 << 30),
                conversion_kit_verified: conversion_kit.is_some(),
                conversion_kit,
                model_id: m.id,
                original_bytes: m.total_bytes,
                eligible_precision,
                quantizer,
                quantizer_verified: false,
                workspace_bytes: None,
                execution: false,
            },
            scan,
        ))
    }
}

pub(super) fn provider_weight(meta: &serde_json::Value) -> Result<(&str, u64, &str)> {
    let entry = meta
        .pointer("/variant/entry")
        .and_then(|v| v.as_str())
        .ok_or(Fault::Damage)?;
    let mut files = meta
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or(Fault::Damage)?
        .iter()
        .filter(|f| {
            f.get("path").and_then(|p| p.as_str()).is_some_and(|p| {
                matches!(
                    rlq_model::role(p, None),
                    Role::Weights
                        | Role::Projector
                        | Role::Helper
                        | Role::Adapter
                        | Role::Base
                        | Role::Ambiguous
                )
            })
        });
    let file = files.next().ok_or(Fault::Damage)?;
    if files.next().is_some() || file.get("path").and_then(|v| v.as_str()) != Some(entry) {
        return Err(Fault::Unsupported);
    }
    let size = file
        .get("size")
        .and_then(|v| v.as_u64())
        .ok_or(Fault::Damage)?;
    let digest = file
        .get("sha256")
        .and_then(|v| v.as_str())
        .ok_or(Fault::Damage)?;
    Ok((entry, size, digest))
}

mod hints;

type ProviderObservation = (
    ProviderReview,
    Option<rlq_engine::inputs::InputReview>,
    Option<rlq_source::import::WeightObservation>,
);

impl Context {
    /// Bind just the model folder selected by the native picker. Do not
    /// enumerate its parent or add this selection to the import list.
    pub fn desktop_lmstudio_folder(&self, folder: String) -> Result<LocalCandidate> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let path = host_path(PathBuf::from(&folder))?;
        if path.parent().is_none()
            || path
                == directories::BaseDirs::new()
                    .ok_or(Fault::Invalid)?
                    .home_dir()
        {
            return Err(Fault::Invalid);
        }
        separate(&path, &self.home)?;
        separate(&path, &self.vault)?;
        let dir = Directory::absolute(&path)?;
        let discovery = candidate_binding("lmstudio", &folder, None, &dir)?;
        dir.verify()?;
        Ok(LocalCandidate {
            source: "lmstudio".into(),
            folder,
            item: None,
            verified: false,
            discovery,
        })
    }

    /// A one-shot desktop comparison uses only the candidate held by the
    /// worker. A matching weight is never permission to import or run it.
    pub fn desktop_provider_check(
        &self,
        model: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        candidate: Option<&LocalCandidate>,
    ) -> Result<ProviderReview> {
        self.desktop_observed(model, context, engine, connected, candidate)
            .map(|(report, _, _)| report)
    }

    pub(super) fn desktop_observed(
        &self,
        model: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        candidate: Option<&LocalCandidate>,
    ) -> Result<ProviderObservation> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if context == Some(0)
            || records::id(model).is_err()
            || !matches!((engine, connected), ("ollama", false) | ("lmstudio", _))
        {
            return Err(Fault::Invalid);
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let held = candidate
            .map(|choice| {
                if choice.source != engine {
                    return Err(Fault::Changed);
                }
                match (engine, choice.item.as_deref()) {
                    ("lmstudio", None) => {}
                    ("ollama", Some(path))
                        if rlq_vault::paths::valid(path)
                            && (path.starts_with("manifests/")
                                || path.starts_with("manifests-v2/")) => {}
                    _ => return Err(Fault::Invalid),
                }
                choice.checked_folder()
            })
            .transpose()?;
        let folder = candidate
            .zip(held.as_ref())
            .map(|(choice, dir)| (Path::new(&choice.folder), Some(dir.identity())));
        let item = candidate.and_then(|choice| choice.item.as_deref());
        let (report, selection, observation) =
            self.observe_provider(model, context, engine, connected, folder, item)?;
        if let Some((choice, dir)) = candidate.zip(held)
            && choice.checked_folder()?.identity() != dir.identity()
        {
            return Err(Fault::Changed);
        }
        profile.verify(self, &binding)?;
        if report.run.model_id != model {
            return Err(Fault::Changed);
        }
        if report.run.execution
            || report.run.history
            || report.run.runtime.is_some()
            || report.provider.as_ref().is_some_and(|p| {
                p.import_approved
                    || p.engine != engine
                    || p.weight_match.is_some() != candidate.is_some()
            })
        {
            return Err(Fault::Restricted);
        }
        Ok((report, selection, observation))
    }

    /// An explicit provider inspection is read-only. Do not select an
    /// external model, import, start a daemon or reveal local paths.
    pub fn provider_review(
        &self,
        selector: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        folder: Option<&Path>,
        item: Option<&str>,
    ) -> Result<ProviderReview> {
        self.provider_selection(
            selector,
            context,
            engine,
            connected,
            folder.map(|p| (p, None)),
            item,
        )
        .map(|(report, _)| report)
    }

    pub(super) fn provider_selection(
        &self,
        selector: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        folder: Option<(&Path, Option<rlq_vault::fsx::Object>)>,
        item: Option<&str>,
    ) -> Result<(ProviderReview, Option<rlq_engine::inputs::InputReview>)> {
        self.observe_provider(selector, context, engine, connected, folder, item)
            .map(|(report, selection, _)| (report, selection))
    }

    pub(super) fn observe_provider(
        &self,
        selector: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        folder: Option<(&Path, Option<rlq_vault::fsx::Object>)>,
        item: Option<&str>,
    ) -> Result<ProviderObservation> {
        use rlq_engine::provider::{Mode, Preview};
        let mode = match (engine, connected) {
            ("ollama", false) if folder.is_some() == item.is_some() => Mode::Ollama,
            ("lmstudio", false) if item.is_none() => Mode::LmCopy,
            ("lmstudio", true) if item.is_none() => Mode::LmConnected,
            _ => return Err(Fault::Invalid),
        };
        let provider = folder
            .map(|(path, expected)| -> Result<_> {
                let path = host_path(path.to_owned())?;
                separate(&path, &self.home)?;
                separate(&path, &self.vault)?;
                if path.parent().is_none()
                    || directories::BaseDirs::new().is_some_and(|d| d.home_dir() == path)
                {
                    return Err(Fault::Invalid);
                }
                let dir = Directory::absolute(&path)?;
                if expected.is_some_and(|held| dir.identity() != held) {
                    return Err(Fault::Changed);
                }
                Ok((path, dir))
            })
            .transpose()?;
        let generation = self.open()?.generation(&self.vault)?;
        let (v, dir, m, check) = self.scan(selector)?;
        generation
            .verify_vault(&v, &self.vault)
            .map_err(|_| Fault::Changed)?;
        let (run, selection) = self.assess_inputs(&v, &dir, m.clone(), check, context)?;
        let verify_model = || -> Result<()> {
            if self.offline_desktop() {
                let local = self.local(false)?.ok_or(Fault::Changed)?;
                if info(&dir, &v, Some(&local), m.location.clone())? != m {
                    return Err(Fault::Changed);
                }
                dir.verify().map_err(|_| Fault::Changed)?;
            }
            generation.verify().map_err(|_| Fault::Changed)
        };
        verify_model()?;
        if !matches!(run.status, RunStatus::MissingRuntime) {
            return Ok((
                ProviderReview {
                    run,
                    provider: None,
                },
                None,
                None,
            ));
        }
        let (record, _) = disk::metadata(&v, &dir)?;
        if record.pin().model.to_string() != m.id || record.pin().content != m.content_id {
            return Err(Fault::Changed);
        }
        let (entry, size, digest) = provider_weight(&record.manifest().data)?;
        let path = self.vault.join("models").join(&m.location).join(entry);
        let plan = Preview::new(
            mode,
            path.to_str().ok_or(Fault::Invalid)?,
            "reliquary",
            &m.id,
            size,
            digest,
        )
        .ok_or(Fault::Unsupported)?;
        let observation = provider
            .as_ref()
            .map(|(_, root)| rlq_source::import::observe_weight(root, engine, item, digest))
            .transpose()?;
        if !plan.matches(dir.read_path(entry)?) {
            return Err(Fault::Damage);
        }
        dir.verify()?;
        v.unchanged()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        let tested_cli_version = rlq_engine::provider::tested_cli(mode).map(str::to_owned);
        let selection = selection.ok_or(Fault::Changed)?;
        self.verify_input(&v, &selection)?;
        let weight_match = match (provider, observation.as_ref()) {
            (Some((path, root)), Some(observed)) => {
                let matched = observed.checked_match(&root).map_err(|_| Fault::Changed)?;
                if Directory::absolute(&path)?.identity() != root.identity() {
                    return Err(Fault::Changed);
                }
                Some(matched)
            }
            (None, None) => None,
            _ => return Err(Fault::Changed),
        };
        verify_model()?;
        let existing = weight_match == Some(true);
        let lmstudio = if engine == "lmstudio" {
            let compared = observation.as_ref().and_then(|o| o.compared_sha256());
            if existing != (compared == Some(digest)) {
                return Err(Fault::Changed);
            }
            let [_, _, _, _, repository] = plan.arguments.as_slice() else {
                return Err(Fault::Unsupported);
            };
            Some(LmStudioPlacement {
                repository: repository.clone(),
                mode: if plan.requires_drive {
                    "connected"
                } else {
                    "copy"
                }
                .into(),
                source_sha256: digest.into(),
                compared_sha256: compared.map(str::to_owned),
            })
        } else {
            None
        };
        Ok((
            ProviderReview {
                run,
                provider: Some(ProviderCost {
                    lmstudio,
                    engine: engine.into(),
                    weight_match,
                    weight_copy_bytes: if existing { 0 } else { plan.weight_copy_bytes },
                    requires_drive: !existing && plan.requires_drive,
                    installation_checked: tested_cli_version.is_some(),
                    tested_cli_version,
                    import_approved: false,
                }),
            },
            Some(selection),
            observation,
        ))
    }
}

pub(super) struct Snapshot {
    pub vault: Uuid,
    pub generation: rlq_vault::layout::Generation,
    pub baseline: String,
    pub state: Capacity,
    notices: Vec<Model>,
}
fn changes(previous: Option<&Capacity>, current: &Capacity) -> Vec<String> {
    if previous.is_some_and(|p| p.fingerprint == current.fingerprint) {
        return vec![];
    }
    current
        .eligible
        .iter()
        .filter(|id| !previous.is_some_and(|p| p.eligible.contains(*id)))
        .cloned()
        .collect()
}
#[test]
fn capacity_notices_bind_same_name_copies_in_id_order() -> Result<()> {
    let copy = |id: &str| Model {
        id: id.into(),
        name: "same".into(),
        content_id: "a".repeat(64),
        location: format!("same/{id}"),
        total_bytes: 512,
        confirmed: true,
    };
    let large = Capacity {
        fingerprint: "new".into(),
        eligible: ["a".into(), "b".into()].into(),
    };
    let small = Capacity {
        fingerprint: "old".into(),
        eligible: ["b".into()].into(),
    };
    let models = || vec![copy("b"), copy("a")];
    assert_eq!(
        capacity_notices(None, &large, models())?,
        [copy("a"), copy("b")]
    );
    assert_eq!(
        capacity_notices(Some(&small), &large, models())?,
        [copy("a")]
    );
    assert!(capacity_notices(Some(&large), &large, models())?.is_empty());
    let mut unconfirmed = copy("a");
    unconfirmed.confirmed = false;
    for bad in [
        vec![copy("b")],
        vec![unconfirmed, copy("b")],
        vec![copy("a"), copy("a"), copy("b")],
    ] {
        assert!(matches!(
            capacity_notices(None, &large, bad),
            Err(Fault::Changed)
        ));
    }
    Ok(())
}

fn capacity_notices(
    previous: Option<&Capacity>,
    state: &Capacity,
    models: Vec<Model>,
) -> Result<Vec<Model>> {
    let mut copies = BTreeMap::new();
    for model in models {
        if copies.insert(model.id.clone(), model).is_some() {
            return Err(Fault::Changed);
        }
    }
    changes(previous, state)
        .into_iter()
        .map(|id| {
            copies
                .remove(&id)
                .filter(|m| m.confirmed)
                .ok_or(Fault::Changed)
        })
        .collect()
}

impl Snapshot {
    pub(super) fn verify_notices(
        &self,
        cx: &Context,
        local: &Directory,
    ) -> Result<Vec<FittingModel>> {
        let vault = cx.open()?;
        self.generation
            .verify_vault(&vault, &cx.vault)
            .map_err(|_| Fault::Changed)?;
        let mut observations = Vec::new();
        let mut fitting = Vec::new();
        for model in &self.notices {
            let (group, leaf) = model.location.split_once('/').ok_or(Fault::Changed)?;
            let dir = vault.models.child(group)?.child(leaf)?;
            let prior = disk::inspection_snapshot(&dir)?;
            let pin_name = format!("{}-{}.pin", self.vault, model.id);
            let pin = inspect_all::stamp(Some(local), &pin_name)?.ok_or(Fault::Changed)?;
            let check = disk::inspect(&vault, local, &dir)?;
            if check.pin.model.to_string() != model.id
                || check.pin.content != model.content_id
                || check.pin.vault != self.vault
                || !check.intact()
                || !check.matches_snapshot(&prior)
            {
                return Err(Fault::Changed);
            }
            let status = cx.assess(&vault, &dir, model.clone(), check, None)?.status;
            // A temporary shortage of free memory does not change installed capacity.
            if !matches!(status, RunStatus::MissingRuntime | RunStatus::TooLarge) {
                return Err(Fault::Changed);
            }
            fitting.push(FittingModel {
                model_id: model.id.clone(),
                name: model.name.clone(),
                content_id: model.content_id.clone(),
            });
            observations.push((group, leaf, prior, pin_name, pin));
        }
        // Later full scans may take minutes. Reopen earlier named copies
        // before advancing the local baseline and consuming their notices.
        for (group, leaf, prior, pin_name, pin) in observations {
            let dir = vault.models.child(group)?.child(leaf)?;
            if prior != disk::inspection_snapshot(&dir)?
                || Some(pin) != inspect_all::stamp(Some(local), &pin_name)?
            {
                return Err(Fault::Changed);
            }
        }
        self.generation
            .verify_vault(&vault, &cx.vault)
            .map_err(|_| Fault::Changed)?;
        Ok(fitting)
    }
}

impl Context {
    fn capacity_vault(&self, catalogue: &Catalogue) -> Result<Vault> {
        if !matches!(self.caller.as_str(), "cli" | "desktop")
            || (self.caller == "desktop" && !self.offline)
        {
            return Err(Fault::Restricted);
        }
        let v = self.open()?;
        let id = v.id.to_string();
        let registered = catalogue.drives.get(&id).ok_or(Fault::UnknownIdentity)?;
        if registered.key != v.public_key
            || Path::new(&registered.path) != self.vault
            || registered.descriptor.as_deref() != Some(v.descriptor_digest())
        {
            return Err(Fault::Changed);
        }
        Ok(v)
    }

    // Clearing a local setting never depends on scanning model payloads or
    // detecting current hardware. Still require the registered vault identity.
    pub(super) fn capacity_reset(&self, catalogue: &Catalogue) -> Result<(Uuid, String)> {
        let v = self.capacity_vault(catalogue)?;
        let state = catalogue
            .capacity
            .get(&v.id.to_string())
            .ok_or(Fault::Missing)?;
        let root = v.root.identity();
        let baseline = digest(&(v.descriptor_digest(), root.device, root.inode, state))?;
        v.unchanged()?;
        if Directory::absolute(&self.vault)?.identity() != root {
            return Err(Fault::Changed);
        }
        Ok((v.id, baseline))
    }

    pub(super) fn capacity(&self, catalogue: &Catalogue) -> Result<Snapshot> {
        let v = self.capacity_vault(catalogue)?;
        let generation = v.generation(&self.vault)?;
        let id = v.id.to_string();
        // Memory pressure varies even between a plan and its application.
        // Only installed capacity belongs in the host comparison.
        let mut host = Hardware::detect().map_err(|_| Fault::Unsupported)?;
        host.available_bytes = None;
        let fingerprint = digest(&(std::env::consts::OS, std::env::consts::ARCH, &host))?;
        let (report, models) = self.fit_on(None, None, host, false)?;
        let eligible = report
            .estimates
            .iter()
            .filter(|row| {
                matches!(row.chat_input, ChatInput::Declared)
                    && row
                        .estimate
                        .as_ref()
                        .is_some_and(|e| !e.qualified && e.rating != rlq_fit::Rating::TooLarge)
            })
            .map(|row| row.model_id.clone())
            .collect();
        let state = Capacity {
            fingerprint,
            eligible,
        };
        let notices = capacity_notices(catalogue.capacity.get(&id), &state, models)?;
        let root = v.root.identity();
        let baseline = digest(&(
            v.descriptor_digest(),
            root.device,
            root.inode,
            &state,
            &report,
            &notices,
        ))?;
        generation.verify().map_err(|_| Fault::Changed)?;
        Ok(Snapshot {
            vault: v.id,
            generation,
            baseline,
            state,
            notices,
        })
    }
}
#[test]
fn hardware_notices_require_a_transition() {
    let state = |n: &str, items: &[&str]| Capacity {
        fingerprint: n.into(),
        eligible: items.iter().map(|s| s.to_string()).collect(),
    };
    let small = state("small", &["a"]);
    let large = state("large", &["a", "b"]);
    assert_eq!(changes(None, &small), ["a"]);
    assert_eq!(changes(Some(&small), &large), ["b"]);
    assert!(changes(Some(&large), &large).is_empty());
    assert!(changes(Some(&large), &small).is_empty());
    assert!(changes(Some(&small), &state("small", &["a", "c"])).is_empty());
}

#[test]
fn suggestions_exclude_uncertain_entries_and_break_ties_by_identity() -> Result<()> {
    let host = Hardware::parse("4GB").map_err(|_| Fault::Invalid)?;
    let row = |id: &str, chat_input, weights, qualified| -> Result<FitRow> {
        let mut memory =
            estimate(weights, 0, None, Some(512), &host).map_err(|_| Fault::Invalid)?;
        memory.qualified = qualified;
        Ok(FitRow {
            model_id: id.into(),
            name: "duplicate".into(),
            variant: None,
            chat_input,
            estimate: Some(memory),
            weight_files: 1,
            auxiliary_files: 0,
            context_exceeded: None,
            smaller_model: None,
        })
    };
    let mut rows = [
        row("a", ChatInput::ArchiveOnly, 4 << 30, false)?,
        row("other", ChatInput::Declared, 4 << 30, false)?,
        row("unknown", ChatInput::Declared, 1, true)?,
        row("incomplete", ChatInput::Incomplete, 2, false)?,
        row("unconfirmed", ChatInput::Unconfirmed, 3, false)?,
        row("c", ChatInput::Declared, 100, false)?,
        row("b", ChatInput::Declared, 100, false)?,
        row("a", ChatInput::Declared, 100, false)?,
    ];
    suggest_smaller(&mut rows);
    let suggested = rows
        .iter()
        .filter_map(|r| r.smaller_model.as_ref().map(|m| m.model_id.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(suggested, ["b", "a"]);
    Ok(())
}

#[test]
fn local_copy_and_runtime_share_one_reserve() -> Result<()> {
    let data = 256 << 20;
    let copy = fresh_copy_peak(data)?;
    let reserve = 2 << 30;
    let free = copy + reserve;
    let mut sample = DriveRead::new(199_999_999, data, false, free)?;
    assert!(sample.local_space_sufficient && sample.below_threshold);
    assert_eq!(sample.required_local_bytes, free);
    assert_eq!(sample.runtime_peak_bytes, None);
    sample.with_runtime(1024, 512, free)?;
    assert!(!sample.local_space_sufficient);
    assert_eq!(sample.local_shortfall_bytes, 1536);
    assert_eq!(sample.required_local_bytes, free + 1536);
    sample.with_runtime(0, 512, free + 512)?;
    assert!(sample.local_space_sufficient);
    assert_eq!(sample.local_shortfall_bytes, 0);
    assert_eq!(sample.runtime_peak_bytes, Some(512));
    assert!(sample.with_runtime(u64::MAX, 1, free).is_err());
    assert!(sample.with_runtime(u64::MAX - copy, 0, free).is_err());
    Ok(())
}

#[test]
fn nvidia_query_only_accepts_canonical_csv_and_one_explicit_placement() {
    let rows = b"0, 4096, 1024\n1, 8192, 2048\n";
    assert!(nvidia_inventory(rows).is_ok());
    for bad in [
        b"0, 4096, 1024".as_slice(),
        b"0, 8, 9\n",
        b"Available devices:\n  CUDA0: name (10 MiB, 9 MiB free)\n",
        b"0, 8, 7\n0, 9, 8\n",
    ] {
        assert!(nvidia_inventory(bad).is_err());
    }
    for id in ["CUDA0", "nvidia01", "nvidia", "nvidia65536", "nvidia0\n"] {
        assert!(!valid_nvidia_selection(Some(id), Some("dedicated")));
    }
    assert!(valid_nvidia_selection(None, None));
    assert!(valid_nvidia_selection(Some("nvidia0"), Some("integrated")));
    assert!(!valid_nvidia_selection(Some("nvidia0"), None));
    assert!(!valid_nvidia_selection(None, Some("dedicated")));
    assert!(!valid_nvidia_selection(Some("nvidia0"), Some("unified")));
}

fn valid_nvidia_selection(device: Option<&str>, placement: Option<&str>) -> bool {
    match (device, placement) {
        (None, None) => true,
        (Some(id), Some("dedicated" | "integrated")) => id
            .strip_prefix("nvidia")
            .is_some_and(|suffix| suffix.parse::<u16>().is_ok_and(|n| n.to_string() == suffix)),
        _ => false,
    }
}

pub(super) fn nvidia_inventory(raw: &[u8]) -> Result<Vec<rlq_fit::DeviceMemory>> {
    let devices = rlq_fit::inventory(raw).map_err(|_| Fault::Unsupported)?;
    if devices.iter().any(|d| !d.id.starts_with("nvidia")) {
        return Err(Fault::Unsupported);
    }
    Ok(devices)
}

pub(super) struct Probe {
    #[cfg(target_os = "linux")]
    utility: rlq_engine::supervision::Nvidia,
    pub baseline: String,
}

impl Probe {
    pub fn query(self) -> Result<Vec<u8>> {
        #[cfg(target_os = "linux")]
        {
            self.utility.query().map_err(|_| Fault::Unsupported)
        }
        #[cfg(not(target_os = "linux"))]
        Err(Fault::Unsupported)
    }
}

impl Context {
    pub(super) fn prepare_probe(&self, input: &Input) -> Result<Probe> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        let Input::ProbeNvidia {
            sha256,
            model,
            context,
            device,
            placement,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        validate_identity_digest(sha256)?;
        if !valid_nvidia_selection(device.as_deref(), placement.as_deref())
            || context == &Some(0)
            || (device.is_none() && (model.is_some() || context.is_some()))
        {
            return Err(Fault::Invalid);
        }
        #[cfg(target_os = "linux")]
        {
            let utility =
                rlq_engine::supervision::Nvidia::open(sha256).map_err(|_| Fault::Unsupported)?;
            let selected = model
                .as_deref()
                .map(|s| self.resolve(s).map(|(_, _, m)| m.id))
                .transpose()?;
            let baseline = digest(&(
                "nvidia-smi-index-memory-v1",
                utility.identity().map_err(|_| Fault::Unsupported)?,
                selected,
            ))?;
            Ok(Probe { utility, baseline })
        }
        #[cfg(not(target_os = "linux"))]
        Err(Fault::Unsupported)
    }
}
