//! Only a live offline inspection can supply report bytes. An approval
//! consumes the snapshot even if publication cannot be confirmed.
use super::*;
use rlq_vault::{
    fsx::{Phase, Stamp},
    layout::Generation,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

pub struct DrillSnapshot {
    cx: Context,
    vault: Vault,
    generation: Generation,
    profile: Profile,
    binding: String,
    catalogue: Option<Stamp>,
    report: Drill,
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    runtime_review: Option<(String, Option<String>)>,
    start: Instant,
    created: i64,
}

pub struct DrillExport {
    snapshot: DrillSnapshot,
    target: Option<(PathBuf, Directory)>,
    id: Uuid,
    name: String,
    data: [(&'static str, Vec<u8>); 2],
    hash: String,
    preview: Value,
}

// Only static observations belong here. A current measurement replaces the
// pending status and historical measurements never establish readiness.
fn runtime_notes(row: &RunCheck) -> Result<Vec<&'static str>> {
    use rlq_engine::release::Qualification;
    if !matches!(row.status, RunStatus::RuntimeChecksPending) {
        return Ok(vec![]);
    }
    let runtime = row.runtime.as_ref().ok_or(Fault::Damage)?;
    let mut notes = vec![match runtime.qualification {
        Qualification::Unqualified => "run-release-unqualified",
        Qualification::Mismatch => "run-release-mismatch",
        Qualification::Matched if runtime.target == "macos-arm64-metal" => "drill-runtime-mac",
        Qualification::Matched => "run-release-matched",
    }];
    if runtime.qualification == Qualification::Matched && !runtime.pinned {
        notes.push("drill-runtime-pin");
    }
    if !runtime.cache_verified {
        notes.push("run-release-no-cache");
    }
    if !runtime.cache_space_sufficient {
        notes.push("drill-runtime-cache-space");
    } else if !runtime.local_space_sufficient {
        notes.push("drill-runtime-session-space");
    }
    Ok(notes)
}

fn append_outcomes(text: &mut String, rows: &[RunCheck]) -> Result<()> {
    // Resolve each fixed label once even on large collections.
    let mut labels = BTreeMap::new();
    for row in rows {
        if !row.model_id.is_empty() {
            records::id(&row.model_id).map_err(|_| Fault::Damage)?;
        }
        let (tokens, speed) = match &row.measurement {
            Some(hit) => {
                let rate = hit.measured_millitokens_per_second;
                (
                    hit.visible_tokens.to_string(),
                    format!("{}.{:03}", rate / 1000, rate % 1000),
                )
            }
            None => ("-".to_owned(), "-".to_owned()),
        };
        text.push_str(&format!(
            "{:38} {:29} {tokens:>6} {speed:>11}\n",
            if row.model_id.is_empty() {
                "—"
            } else {
                &row.model_id
            },
            json!(row.status).as_str().ok_or(Fault::Invalid)?
        ));
        for key in runtime_notes(row)? {
            let note = labels
                .entry(key)
                .or_insert_with(|| crate::locale::fixed_english(key));
            text.push_str("  - ");
            text.push_str(note.as_deref().ok_or(Fault::Invalid)?);
            text.push('\n');
        }
    }
    Ok(())
}

impl Context {
    pub fn drill_export(
        &self,
        key: Option<&str>,
        pin: Option<&str>,
        destination: Option<PathBuf>,
    ) -> Result<DrillExport> {
        if self.caller != "cli" || !self.offline || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        Self::new(self.home.clone(), self.vault.clone(), true)?
            .drill_snapshot(key, pin)?
            .review(destination)
    }
    pub fn drill_snapshot(self, key: Option<&str>, pin: Option<&str>) -> Result<DrillSnapshot> {
        if !self.offline || self.kit.is_some() || !matches!(self.caller.as_str(), "cli" | "desktop")
        {
            return Err(Fault::Restricted);
        }
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let profile = Profile::capture(&self)?;
        let binding = profile.binding(&self)?;
        let catalogue = inspect_all::stamp(self.local(false)?.as_ref(), "drives.json")?;
        let report = match (key, pin) {
            (None, None) => self.drill()?,
            (Some(k), p) => self.drill_with_runtime(k, p)?,
            _ => return Err(Fault::Invalid),
        };
        let snapshot = DrillSnapshot {
            cx: self,
            vault,
            generation,
            profile,
            binding,
            catalogue,
            report,
            #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
            runtime_review: key.map(|value| (value.to_owned(), pin.map(str::to_owned))),
            start: Instant::now(),
            created: Timestamp::now().as_second(),
        };
        snapshot.verify()?;
        Ok(snapshot)
    }
}

impl DrillSnapshot {
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    pub fn test_chat_native(mut self, drive: &str, key: &str, pin: Option<&str>) -> Result<Self> {
        self.verify()?;
        let (original, version) = self.runtime_review.take().ok_or(Fault::Changed)?;
        if self.cx.caller != "desktop"
            || self.vault.id.to_string() != drive
            || original != key
            || version.as_deref() != pin
        {
            return Err(Fault::Changed);
        }
        Context::desktop(self.cx.home.clone(), self.cx.vault.clone())?
            .drill_chat_native(drive, key, pin, self)
    }

    // Diagnostic writes retire the previous generation. Only the scan
    // covering the final generation can become an export review.
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    pub(super) fn finish_chat(
        mut self,
        reconcile: impl FnOnce(Drill) -> Result<Drill>,
    ) -> Result<Self> {
        self.report = reconcile(self.report)?;
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            self.runtime_review = None;
        }
        self.verify()?;
        Ok(self)
    }

    pub fn into_report(self) -> Drill {
        self.report
    }

    pub fn report(&self) -> &Drill {
        &self.report
    }
    fn authority(&self) -> Result<()> {
        let elapsed = Timestamp::now().as_second().checked_sub(self.created);
        if self.start.elapsed().as_secs() >= 300 || !elapsed.is_some_and(|s| (0..300).contains(&s))
        {
            return Err(Fault::Expired);
        }
        self.profile.verify(&self.cx, &self.binding)?;
        if inspect_all::stamp(self.cx.local(false)?.as_ref(), "drives.json")? != self.catalogue {
            return Err(Fault::Changed);
        }
        self.vault.unchanged()?;
        Ok(())
    }
    fn verify(&self) -> Result<()> {
        self.authority()?;
        self.generation
            .verify_vault(&self.vault, &self.cx.vault)
            .map_err(|_| Fault::Changed)
    }
    fn host(&self) -> Result<Uuid> {
        let catalogue = self.cx.raw_catalogue()?;
        let id = self.vault.id.to_string();
        let drive = catalogue.drives.get(&id).ok_or(Fault::UnknownIdentity)?;
        if catalogue.vault_trash.contains_key(&id)
            || drive.descriptor.as_deref() != Some(self.vault.descriptor_digest())
            || drive.key != self.vault.public_key
            || Path::new(&drive.path) != self.cx.vault
        {
            return Err(Fault::Changed);
        }
        Ok(self
            .cx
            .local(false)?
            .ok_or(Fault::UnknownIdentity)?
            .local_id(false)?)
    }
    pub fn review(self, destination: Option<PathBuf>) -> Result<DrillExport> {
        self.verify()?;
        let id = Uuid::now_v7();
        let name = format!("drill-{id}");
        let target = if let Some(path) = destination {
            let path = host_path(path)?;
            separate(&path, &self.cx.home)?;
            separate(&path, &self.cx.vault)?;
            outside_remembered(&self.cx.raw_catalogue()?, &path)?;
            let dir = Directory::absolute(&path)?;
            dir.require_restore_location(&name)?;
            Some((path, dir))
        } else {
            self.host()?;
            self.vault.preflight_writer()?;
            None
        };
        let parent = target.as_ref().map_or(&self.vault.root, |(_, d)| d);
        parent.require_vault_mount()?;
        let vault = self.vault.id;
        let report = &self.report;
        let document = json!({"vault_id":vault,"report":report});
        let raw = serde_json::to_vec_pretty(&document).map_err(|_| Fault::Invalid)?;
        let steps = crate::drill_next_steps(
            document
                .pointer("/report/outcomes")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?,
        );
        drop(document);
        let label = |value: Value| value.as_str().map(str::to_owned).ok_or(Fault::Invalid);
        let mut text = include_str!("../../../../locales/en/drill.txt")
            .replace("{vault}", &vault.to_string())
            .replace("{kit}", &label(json!(report.recovery_kit))?)
            .replace("{protection}", &label(json!(report.protection))?)
            .replace("{passes}", &report.capability_passes.to_string())
            .replace("{verified}", &report.isolation_verified.to_string());
        append_outcomes(&mut text, &report.outcomes)?;
        if !steps.is_empty() {
            text.push('\n');
            text.push_str(&steps);
            text.push('\n');
        }
        let bytes = raw.len().saturating_add(text.len());
        if bytes > 32 * 1024 * 1024 {
            return Err(Fault::Invalid);
        }
        let hash = digest(&(
            "drill_export",
            id,
            vault,
            &self.binding,
            self.created,
            parent.identity(),
            target.as_ref().map(|(p, _)| p),
            self.vault.descriptor_digest(),
            records::digest(&raw),
            records::digest(text.as_bytes()),
        ))?;
        let preview = json!({"id":id,"vault_id":vault,"bytes":bytes,"hash":hash,"folder":name,"external":target.is_some()});
        let plan = DrillExport {
            snapshot: self,
            target,
            id,
            name,
            data: [("report.json", raw), ("report.txt", text.into_bytes())],
            hash,
            preview,
        };
        plan.preflight()?;
        Ok(plan)
    }
}
impl DrillExport {
    pub fn preview(&self) -> &Value {
        &self.preview
    }
    pub fn report(&self) -> &Drill {
        self.snapshot.report()
    }
    fn parent(&self) -> &Directory {
        self.target
            .as_ref()
            .map_or(&self.snapshot.vault.root, |(_, dir)| dir)
    }
    fn location(&self) -> Result<()> {
        self.snapshot.authority()?;
        let parent = self.parent();
        parent.verify().map_err(|_| Fault::Changed)?;
        if let Some((path, _)) = &self.target {
            if Directory::absolute(path)
                .map_err(|_| Fault::Changed)?
                .identity()
                != parent.identity()
            {
                return Err(Fault::Changed);
            }
            parent.require_restore_location(&self.name)?;
            self.snapshot.verify()?;
        } else {
            parent.require_vault_location()?;
        }
        Ok(())
    }
    fn preflight(&self) -> Result<()> {
        self.snapshot.verify()?;
        self.location()?;
        let parent = self.parent();
        if optional(parent.child(&self.name))?.is_some() {
            return Err(Fault::Changed);
        }
        self.space(parent.available()?)
    }
    fn space(&self, (unit, free): (u64, u64)) -> Result<()> {
        if unit == 0 {
            return Err(Fault::Invalid);
        }
        let peak = self.data.iter().try_fold(
            unit.checked_mul(16).ok_or(Fault::Invalid)?,
            |cost, (_, raw)| {
                cost.checked_add(
                    (raw.len() as u64)
                        .div_ceil(unit)
                        .checked_mul(unit)
                        .ok_or(Fault::Invalid)?,
                )
                .ok_or(Fault::Invalid)
            },
        )?;
        if free < peak.checked_add(2 << 30).ok_or(Fault::Invalid)? {
            return Err(Fault::InsufficientSpace);
        }
        Ok(())
    }
    pub fn approve(self, hash: &str) -> Result<Drill> {
        if self.hash != hash {
            return Err(Fault::Changed);
        }
        self.preflight()?;
        if self.target.is_some() {
            self.publish(&|_| self.location())?;
        } else {
            let s = &self.snapshot;
            let host = s.host()?;
            let guard = || {
                self.location()
                    .and_then(|_| {
                        if s.host()? == host {
                            Ok(())
                        } else {
                            Err(Fault::Changed)
                        }
                    })
                    .map_err(|_| Failure::io(ErrorKind::InvalidData))
            };
            let tx = s
                .generation
                .claim_guarded(&s.vault, &s.cx.vault, host, &guard)?;
            self.publish(&|phase| {
                tx.verify()?;
                if let Some(phase) = phase {
                    tx.drill_event(self.id, phase, &s.cx.caller)?;
                }
                Ok(())
            })?;
        }
        Ok(self.snapshot.report)
    }
    fn publish(&self, check: &dyn Fn(Option<Phase>) -> Result<()>) -> Result<()> {
        let parent = self.parent();
        let tmp = format!(".{}.partial", self.name);
        let guard = || check(None).map_err(|_| Failure::io(ErrorKind::InvalidData));
        check(Some(Phase::Intent))?;
        let folder = parent.mkdir(&tmp)?;
        folder.require_vault_write()?;
        let mut stamps = Vec::new();
        for (name, bytes) in &self.data {
            check(None)?;
            folder.put_new_guarded(name, bytes, guard)?;
            stamps.push(Stamp::read(&folder.read(name)?)?);
        }
        let verify = |dir: &Directory| -> Result<()> {
            dir.require_vault_write()?;
            if dir.identity() != folder.identity()
                || dir.entries()?
                    != [
                        ("report.json".to_owned(), false),
                        ("report.txt".to_owned(), false),
                    ]
            {
                return Err(Fault::Changed);
            }
            for ((name, bytes), stamp) in self.data.iter().zip(&stamps) {
                let file = dir.read(name)?;
                if Stamp::read(&file)? != *stamp || stamp.len != bytes.len() as u64 {
                    return Err(Fault::Changed);
                }
                let mut raw = Vec::new();
                file.take(stamp.len + 1)
                    .read_to_end(&mut raw)
                    .map_err(|_| Fault::Storage)?;
                if &raw != bytes || Stamp::read(&dir.read(name)?)? != *stamp {
                    return Err(Fault::Damage);
                }
            }
            Ok(())
        };
        verify(&folder)?;
        check(Some(Phase::Prepared))?;
        parent.promote_guarded(&tmp, folder.identity(), parent, &self.name, || {
            guard()?;
            verify(&folder).map_err(|_| Failure::io(ErrorKind::InvalidData))
        })?;
        check(Some(Phase::Promoted))?;
        verify(&parent.child(&self.name)?)?;
        check(Some(Phase::Completed))
    }
}

#[test]
fn drill_export_aborts_before_promotion_on_expiry_shortfall_and_interruption() -> Result<()> {
    let base = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&base)?.mkdir(&name)?;
    let path = base.join(name);
    let cx = || Context::desktop(path.join("local"), path.join("vault"));
    let review = DesktopReview::prepare(
        cx()?,
        Input::Create {
            name: "Travel".into(),
        },
    )?;
    let hash = review.plan().plan_hash.clone();
    review.approve(&hash, |_| {})?;
    let target = root.mkdir("alternate")?;
    let plan = || {
        cx()?
            .drill_snapshot(None, None)?
            .review(Some(path.join("alternate")))
    };
    let mut expired = plan()?;
    assert_eq!(
        expired.space((4096, 2 << 30)),
        Err(Fault::InsufficientSpace)
    );
    assert_eq!(expired.space((u64::MAX, u64::MAX)), Err(Fault::Invalid));
    expired.snapshot.created -= 300;
    let hash = expired.hash.clone();
    assert!(matches!(expired.approve(&hash), Err(Fault::Expired)));
    assert!(target.entries()?.is_empty());
    let changed = plan()?;
    let _writer = changed.snapshot.vault.writer(Uuid::now_v7())?;
    assert_eq!(changed.preflight(), Err(Fault::Changed));
    drop(_writer);
    let stopped = plan()?;
    let result = stopped.publish(&|phase| {
        if phase == Some(Phase::Prepared) {
            Err(Fault::Cancelled)
        } else {
            stopped.location()
        }
    });
    assert_eq!(result, Err(Fault::Cancelled));
    assert_eq!(
        target.entries()?,
        [(format!(".{}.partial", stopped.name), true)]
    );
    Ok(())
}

#[test]
fn drill_export_runtime_notes_follow_each_pending_model() -> Result<()> {
    use rlq_engine::release::{Candidate, Qualification};

    let candidate = Candidate {
        qualification: Qualification::Unqualified,
        capabilities: Default::default(),
        server_sha256: "a".repeat(64),
        library_count: 1,
        required_library_count: 1,
        code_bytes: 2048,
        session_peak_bytes: 4096,
        local_space_sufficient: true,
        version: "v1.2.3".into(),
        commit: "b".repeat(40),
        target: "macos-arm64-metal".into(),
        minimum_os: "13.3".into(),
        signer: "c".repeat(64),
        manifest_sha256: "d".repeat(64),
        source_manifest_sha256: "e".repeat(64),
        pinned: true,
        generated_text: false,
        previous_generation: None,
        cache_verified: true,
        cache_copy_bytes: 0,
        cache_peak_bytes: 0,
        cache_space_sufficient: true,
        loader_verified: false,
        launch_authorized: false,
    };
    let pending = |runtime| RunCheck {
        model_id: Uuid::now_v7().to_string(),
        status: RunStatus::RuntimeChecksPending,
        runtime,
        execution: false,
        history: false,
        measurement: None,
        inputs: None,
        drive_read: None,
    };
    assert_eq!(runtime_notes(&pending(None)), Err(Fault::Damage));
    let mut row = pending(Some(candidate.clone()));
    assert_eq!(runtime_notes(&row)?, ["run-release-unqualified"]);
    row.status = RunStatus::ChatPassed;
    assert!(runtime_notes(&row)?.is_empty());
    row.status = RunStatus::ChatFailed;
    assert!(runtime_notes(&row)?.is_empty());

    let mismatch = pending(Some(Candidate {
        qualification: Qualification::Mismatch,
        target: "/private/ignored\n".into(),
        ..candidate.clone()
    }));
    assert_eq!(runtime_notes(&mismatch)?, ["run-release-mismatch"]);
    let mac = pending(Some(Candidate {
        qualification: Qualification::Matched,
        pinned: false,
        cache_verified: false,
        cache_copy_bytes: 2048,
        cache_peak_bytes: 4096,
        cache_space_sufficient: false,
        local_space_sufficient: false,
        ..candidate.clone()
    }));
    assert_eq!(
        runtime_notes(&mac)?,
        [
            "drill-runtime-mac",
            "drill-runtime-pin",
            "run-release-no-cache",
            "drill-runtime-cache-space"
        ]
    );
    let linux = pending(Some(Candidate {
        qualification: Qualification::Matched,
        target: "linux-x64-cpu".into(),
        local_space_sufficient: false,
        ..candidate
    }));
    assert_eq!(
        runtime_notes(&linux)?,
        ["run-release-matched", "drill-runtime-session-space"]
    );
    let rows = [mismatch, mac, linux];
    let mut text = String::new();
    append_outcomes(&mut text, &rows)?;
    assert!(!text.contains("/private/"));
    let mut lines = text.lines();
    for row in &rows {
        assert!(
            lines
                .next()
                .is_some_and(|line| line.starts_with(&row.model_id))
        );
        for key in runtime_notes(row)? {
            let note = crate::locale::fixed_english(key).ok_or(Fault::Invalid)?;
            assert_eq!(
                lines.next().and_then(|line| line.strip_prefix("  - ")),
                Some(note.as_str())
            );
        }
    }
    assert!(lines.next().is_none());
    Ok(())
}
