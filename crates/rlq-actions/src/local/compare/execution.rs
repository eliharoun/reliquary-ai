//! Dedicated offline comparison worker. A reviewed batch authorises no client
//! sessions, saved reports, diagnostic history, or subsequent judge pass.
use super::*;
use crate::local::diagnostic::{self, handoff::relay};
use rlq_engine::{release::Qualification, supervision::ReviewedComparison};
use rlq_vault::fsx::DiagnosticSession;
use std::{
    cell::OnceCell,
    collections::BTreeMap,
    os::{fd::AsFd, unix::net::UnixStream},
    time::{Duration, Instant},
};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod native;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use native::DesktopComparison;
mod wire;
use wire::Wire;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pin {
    id: String,
    content: String,
    signer: String,
    manifest: String,
    scope: String,
}

#[derive(Serialize)]
struct Selection {
    pin: Pin,
    policy: String,
    baseline: String,
    #[serde(skip)]
    review: ReviewedComparison,
}

impl Selection {
    // The handoff challenge is short-lived. Revalidate the sealed inputs and
    // signed cache here. The worker independently scans all bytes before bind.
    fn recheck(&self, cx: &Context) -> Result<()> {
        let vault = cx.open()?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if self.policy != diagnostic::policy(cx, &vault, &local, &self.pin.id)?
            || self.baseline != diagnostic::baseline(&vault, &local, &self.pin.id)?
        {
            return Err(Fault::Changed);
        }
        self.review.verify().map_err(|_| Fault::Changed)
    }
}

fn select(cx: &Context, selector: &str, version: &str, key: &str) -> Result<Selection> {
    if cx.offline_desktop() {
        records::id(selector).map_err(|_| Fault::Invalid)?;
        Context::validate_runtime_key(key, Some(version))?;
    } else {
        cx.validate_runtime_review(key, Some(version))?;
    }
    let (vault, dir, model, check) = cx.scan(selector)?;
    if cx.offline_desktop() && model.id != selector {
        return Err(Fault::Changed);
    }
    let local = cx.local(false)?.ok_or(Fault::Changed)?;
    let generation = vault.generation(&cx.vault)?;
    let policy = diagnostic::policy(cx, &vault, &local, &model.id)?;
    let baseline = diagnostic::baseline(&vault, &local, &model.id)?;
    if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
        return Err(Fault::Changed);
    }
    let observation = check.observation.clone();
    let (row, inputs) = cx.assess_selection(&vault, &dir, model.clone(), check, None)?;
    let review =
        ReviewedComparison::review(inputs.ok_or(Fault::Unsupported)?, &cx.home, version, key)
            .map_err(|_| Fault::Unsupported)?;
    let runtime = review.candidate();
    if runtime.qualification != Qualification::Matched
        || !runtime.capabilities.comparison
        || !runtime.pinned
        || !runtime.cache_verified
        || runtime.version != version
        || runtime.launch_authorized
        || runtime.loader_verified
        || !runtime.local_space_sufficient
    {
        return Err(Fault::Restricted);
    }
    let (temp, needed, free) = DiagnosticSession::storage()?;
    let (unit, available) = local.available()?;
    let profile = runtime
        .session_peak_bytes
        .checked_add(unit)
        .ok_or(Fault::Invalid)?;
    diagnostic::combined_space([
        (local.identity().device, profile, available),
        (temp.device, needed, free),
    ])?;
    let scope = digest(&(
        "comparison-selection-v1",
        &model,
        observation,
        row.inputs.ok_or(Fault::Unsupported)?,
        generation.handoff_digest()?,
        &policy,
        &baseline,
        version,
        key,
        profile,
        needed,
    ))?;
    review.verify().map_err(|_| Fault::Changed)?;
    dir.verify()?;
    generation.verify().map_err(|_| Fault::Changed)?;
    if policy != diagnostic::policy(cx, &vault, &local, &model.id)?
        || baseline != diagnostic::baseline(&vault, &local, &model.id)?
    {
        return Err(Fault::Changed);
    }
    Ok(Selection {
        pin: Pin {
            id: model.id,
            content: model.content_id,
            signer: vault.public_key.clone(),
            manifest: runtime.manifest_sha256.clone(),
            scope,
        },
        policy,
        baseline,
        review,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parent: u32,
    home: PathBuf,
    vault: PathBuf,
    pin: Pin,
    version: String,
    key: String,
    approval: String,
    first_issued: Option<i64>,
    prompts: Vec<String>,
    repeat: u8,
    temperature_bits: u64,
    seed: u64,
    max_tokens: u32,
}
impl Request {
    fn check_start(&self, now: i64) -> Result<()> {
        if self
            .first_issued
            .is_some_and(|issued| !(0..1800).contains(&now.saturating_sub(issued)))
        {
            return Err(Fault::Expired);
        }
        Ok(())
    }
    fn proof(&self) -> Result<String> {
        if !(1..=100).contains(&self.prompts.len())
            || !(1..=10).contains(&self.repeat)
            || !(1..=8192).contains(&self.max_tokens)
            || !(0.0..=2.0).contains(&f64::from_bits(self.temperature_bits))
        {
            return Err(Fault::Invalid);
        }
        for hash in self.prompts.iter().chain([
            &self.approval,
            &self.pin.scope,
            &self.pin.manifest,
            &self.pin.content,
        ]) {
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Fault::Invalid);
            }
        }
        digest(&("comparison-task-worker-v1", self))
    }
    fn check(&self, cx: &Context) -> Result<ReviewedComparison> {
        let Selection { pin, review, .. } = select(cx, &self.pin.id, &self.version, &self.key)?;
        if pin != self.pin {
            return Err(Fault::Changed);
        }
        Ok(review)
    }
}

struct Active {
    wire: Wire,
    worker: relay::Handle,
    index: u32,
}
struct Prepared {
    comparison: Comparison,
    pins: BTreeMap<String, Selection>,
}
struct Batch<'a> {
    cx: &'a Context,
    comparison: &'a Comparison,
    pins: &'a BTreeMap<String, Selection>,
    runtime: (&'a str, &'a str),
    live: &'a dyn Fn() -> bool,
    approval: &'a OnceCell<(String, i64, Instant)>,
    active: Option<Active>,
}
impl Context {
    #[allow(clippy::too_many_arguments)]
    pub fn run_comparison(
        &self,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: (&str, &str),
        judge: Option<&str>,
        live: &dyn Fn() -> bool,
        approve: impl FnOnce(&Value) -> Result<String>,
    ) -> Result<Reports> {
        if !self.offline || self.kit.is_some() || tokio::runtime::Handle::try_current().is_ok() {
            return Err(Fault::Restricted);
        }
        if !live() {
            return Err(Fault::Cancelled);
        }
        let comparison = self.comparison(file, models, repeat, blind, runtime)?;
        if let Some(id) = judge {
            self.judge_content(&comparison, id)?;
        }
        let prepared = self.qualify_batch(comparison, models, runtime, live)?;
        self.execute_batch(prepared, runtime, live, None, approve)
    }

    fn judge_content(&self, comparison: &Comparison, id: &str) -> Result<String> {
        records::id(id).map_err(|_| Fault::Invalid)?;
        let (_, _, model) = self.resolve(id)?;
        if model.id != id || comparison.identities.contains(&model.content_id) {
            return Err(Fault::Invalid);
        }
        if !model.confirmed {
            return Err(Fault::UnknownIdentity);
        }
        Ok(model.content_id)
    }
    fn qualify_batch(
        &self,
        comparison: Comparison,
        models: &[String],
        runtime: (&str, &str),
        live: &dyn Fn() -> bool,
    ) -> Result<Prepared> {
        let manifest = (comparison.runtime)()?;
        let mut pins = BTreeMap::new();
        for selector in models {
            if !live() {
                return Err(Fault::Cancelled);
            }
            let selection = select(self, selector, runtime.1, runtime.0)?;
            let pin = &selection.pin;
            if pin.manifest != manifest
                || !comparison.identities.contains(&pin.content)
                || pins.insert(pin.content.clone(), selection).is_some()
            {
                return Err(Fault::Changed);
            }
        }
        Ok(Prepared { comparison, pins })
    }
    fn execute_batch(
        &self,
        prepared: Prepared,
        runtime: (&str, &str),
        live: &dyn Fn() -> bool,
        drive: Option<&str>,
        approve: impl FnOnce(&Value) -> Result<String>,
    ) -> Result<Reports> {
        if !self.offline
            || self.kit.is_some()
            || tokio::runtime::Handle::try_current().is_ok()
            || self.offline_desktop() != drive.is_some()
        {
            return Err(Fault::Restricted);
        }
        let Prepared { comparison, pins } = prepared;
        let approval = OnceCell::new();
        let mut runner = Batch {
            cx: self,
            comparison: &comparison,
            pins: &pins,
            runtime,
            live,
            approval: &approval,
            active: None,
        };
        comparison.evaluate(&mut runner, |view| {
            let signed = authorize(self, &pins, runtime.1, live, drive, view, |v| {
                approve(v).map(Some)
            })?;
            approval
                .set(signed.ok_or(Fault::Cancelled)?)
                .map_err(|_| Fault::Restricted)
        })
    }
}

// An execution review and a judge review have different purposes, model
// sets, task bytes and operation IDs. Neither authority is reusable.
fn authorize(
    cx: &Context,
    pins: &BTreeMap<String, Selection>,
    version: &str,
    live: &dyn Fn() -> bool,
    drive: Option<&str>,
    view: &Value,
    approve: impl FnOnce(&Value) -> Result<Option<String>>,
) -> Result<Option<(String, i64, Instant)>> {
    let started = Instant::now();
    let mut view = view.clone();
    if let Some(vault) = drive {
        let fields = view.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("vault_id".into(), json!(vault));
        fields.insert("version".into(), json!(version));
    }
    let hash = digest(&("comparison-review-v1", &cx.caller, &view, &pins))?;
    view.as_object_mut()
        .ok_or(Fault::Invalid)?
        .insert("plan_hash".into(), json!(hash));
    if !live() {
        return Err(Fault::Cancelled);
    }
    let answer = approve(&view)?;
    if !live() {
        return Err(Fault::Cancelled);
    }
    let Some(answer) = answer else {
        return Ok(None);
    };
    if answer != hash {
        return Err(Fault::Cancelled);
    }
    for pin in pins.values() {
        if !live() {
            return Err(Fault::Cancelled);
        }
        pin.recheck(cx)?;
    }
    if started.elapsed() >= Duration::from_secs(1800) {
        return Err(Fault::Expired);
    }
    let issued = view
        .get("created_at")
        .and_then(Value::as_i64)
        .ok_or(Fault::Invalid)?;
    Ok(Some((hash, issued, started)))
}

impl Reports {
    /// A separate interactive review covers a single local judge and the
    /// responses it will receive. Declining leaves the original view intact.
    pub fn run_judge(
        &mut self,
        cx: &Context,
        model_id: &str,
        runtime: (&str, &str),
        live: &dyn Fn() -> bool,
        approve: impl FnOnce(&Value) -> Result<Option<String>>,
    ) -> Result<bool> {
        cx.validate_runtime_review(runtime.0, Some(runtime.1))?;
        self.execute_judge(cx, model_id, runtime, live, None, approve)
    }
    fn execute_judge(
        &mut self,
        cx: &Context,
        model_id: &str,
        runtime: (&str, &str),
        live: &dyn Fn() -> bool,
        desktop: Option<(&str, &Pin)>,
        approve: impl FnOnce(&Value) -> Result<Option<String>>,
    ) -> Result<bool> {
        if !cx.offline
            || cx.kit.is_some()
            || tokio::runtime::Handle::try_current().is_ok()
            || cx.offline_desktop() != desktop.is_some()
        {
            return Err(Fault::Restricted);
        }
        if !live() {
            return Err(Fault::Cancelled);
        }
        records::id(model_id).map_err(|_| Fault::Invalid)?;
        let judge = self.prepare_judge(cx, model_id, runtime)?;
        let Prepared { comparison, pins } =
            cx.qualify_batch(judge, &[model_id.to_owned()], runtime, live)?;
        let pin = &pins.values().next().ok_or(Fault::Changed)?.pin;
        if pin.id != model_id || desktop.is_some_and(|(_, expected)| pin != expected) {
            return Err(Fault::Changed);
        }
        let approval = OnceCell::new();
        let mut runner = Batch {
            cx,
            comparison: &comparison,
            pins: &pins,
            runtime,
            live,
            approval: &approval,
            active: None,
        };
        let drive = desktop.map(|(drive, _)| drive);
        self.evaluate_judge(cx, &comparison, &mut runner, |view| {
            let Some(signed) = authorize(cx, &pins, runtime.1, live, drive, view, approve)? else {
                return Ok(false);
            };
            approval.set(signed).map_err(|_| Fault::Restricted)?;
            Ok(true)
        })
    }
}
impl Runner for Batch<'_> {
    fn start(&mut self, content: &str) -> Result<String> {
        if self.active.is_some() {
            return Err(Fault::Restricted);
        }
        let settings = &self.comparison.tasks.settings;
        let (approval, issued, started) = self.approval.get().ok_or(Fault::Restricted)?;
        let first = self
            .comparison
            .identities
            .first()
            .is_some_and(|id| id == content);
        let selection = self.pins.get(content).ok_or(Fault::Changed)?;
        let request = Request {
            parent: std::process::id(),
            home: self.cx.home.clone(),
            vault: self.cx.vault.clone(),
            pin: selection.pin.clone(),
            version: self.runtime.1.into(),
            key: self.runtime.0.into(),
            approval: approval.clone(),
            first_issued: first.then_some(*issued),
            prompts: self
                .comparison
                .tasks
                .tasks
                .iter()
                .map(|task| records::digest(task.prompt.as_bytes()))
                .collect(),
            repeat: self.comparison.repeat,
            temperature_bits: settings.temperature.to_bits(),
            seed: settings.seed,
            max_tokens: settings.max_tokens,
        };
        let proof = request.proof()?;
        let confirm = || {
            (self.comparison.verify)(content)?;
            selection.recheck(self.cx)?;
            if first && started.elapsed() >= Duration::from_secs(1800) {
                return Err(Fault::Expired);
            }
            request.check_start(Timestamp::now().as_second())
        };
        let signer = &request.pin.signer;
        let (socket, worker) = match self.cx.caller.as_str() {
            "cli" => relay::open_comparison(self.cx, signer, &proof, &request, self.live, confirm)?,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            "desktop" => relay::desktop_open_comparison(
                self.cx, signer, &proof, &request, self.live, confirm,
            )?,
            _ => return Err(Fault::Restricted),
        };
        let active = self.active.insert(Active {
            wire: Wire::new(socket)?,
            worker,
            index: 0,
        });
        if active
            .wire
            .ready(&mut || (self.live)() && active.worker.live())?
            != proof.as_bytes()
        {
            return Err(Fault::Restricted);
        }
        Ok(request.pin.manifest)
    }
    fn generate(&mut self, prompt: &str, _: &Settings) -> Result<Measurement> {
        let active = self.active.as_mut().ok_or(Fault::Restricted)?;
        let response = active
            .wire
            .turn(active.index, prompt, &mut || (self.live)())
            // Signal owner loss before the evaluator rechecks the model files.
            .inspect_err(|_| active.worker.cancel())?;
        active.index += 1;
        Ok(response)
    }
    fn stop(&mut self) -> Result<()> {
        let stopped = self.active.take().map_or(Ok(()), |mut active| {
            drop(active.wire);
            active.worker.stop()
        });
        // A cancelled worker can exit unsuccessfully. Always reap it first.
        if !(self.live)() {
            return Err(Fault::Cancelled);
        }
        stopped
    }
}
pub fn comparison_worker() -> u8 {
    match worker(false) {
        Ok(()) => 0,
        Err(error) => error.status().0,
    }
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub fn desktop_comparison_worker() -> u8 {
    match worker(true) {
        Ok(()) => 0,
        Err(f) => f.status().0,
    }
}
fn worker(desktop: bool) -> Result<()> {
    let (socket, request) = relay::channel::<Request>()?;
    let proof = request.proof()?;
    let (cx, watcher) = if desktop {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            let cx = Context::desktop(request.home.clone(), request.vault.clone())?;
            let watcher = relay::desktop_authenticate_comparison(
                socket,
                &cx,
                &request.pin.signer,
                request.parent,
                &proof,
            )?;
            (cx, watcher)
        }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        return Err(Fault::Restricted);
    } else {
        let cx = Context::new(request.home.clone(), request.vault.clone(), true)?;
        let watcher = relay::authenticate_comparison(
            socket,
            &cx,
            &request.pin.signer,
            request.parent,
            &proof,
        )?;
        (cx, watcher)
    };
    request.check_start(Timestamp::now().as_second())?;
    let review = request.check(&cx)?;
    watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
    let mut session = DiagnosticSession::create()?;
    let result = (|| {
        let launch = review.bind(session.path()).map_err(|_| Fault::Changed)?;
        session.verify()?;
        watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
        request.check_start(Timestamp::now().as_second())?;
        let mut job = launch
            .start(watcher, &request.pin.content)
            .map_err(|_| Fault::Restricted)?;
        let result = serve(&request, &proof, &mut job);
        job.stop().map_err(|_| Fault::Storage)?;
        result
    })();
    session.remove()?;
    result
}
fn serve(r: &Request, proof: &str, job: &mut rlq_engine::supervision::Job) -> Result<()> {
    if job
        .comparison_identity(&r.pin.content)
        .map_err(|_| Fault::Restricted)?
        != r.pin.manifest
    {
        return Err(Fault::Changed);
    }
    // Only duplicate the private socket and create runtime descriptors after launch.
    let wire = Wire::new(UnixStream::from(
        std::io::stdout()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|_| Fault::Restricted)?,
    ))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Storage)?;
    wire.send(proof.as_bytes(), &mut || matches!(job.tick(), Ok(None)))?;
    let mut index = 0;
    for hash in &r.prompts {
        for _ in 0..r.repeat {
            let prompt = wire.prompt(index, hash, &mut || matches!(job.tick(), Ok(None)))?;
            let turn = runtime
                .block_on(job.comparison_turn(
                    &r.pin.content,
                    &prompt,
                    f64::from_bits(r.temperature_bits),
                    r.seed,
                    r.max_tokens,
                ))
                .map_err(|_| Fault::Restricted)?;
            wire.reply(
                index,
                Measurement {
                    text: turn.text,
                    first_visible_ms: turn.first_visible_ms,
                    tokens_per_second: turn.tokens_per_second,
                    peak_bytes: None,
                },
                &mut || matches!(job.tick(), Ok(None)),
            )?;
            index += 1;
        }
    }
    Ok(())
}

#[test]
fn signed_request_binds_the_exact_order_settings_selection_and_start_window() -> Result<()> {
    let mut r = Request {
        parent: 1,
        home: "/home".into(),
        vault: "/vault".into(),
        pin: Pin {
            id: "id".into(),
            content: "a".repeat(64),
            signer: "signer".into(),
            manifest: "b".repeat(64),
            scope: "c".repeat(64),
        },
        version: "v1.0.0".into(),
        key: "key".into(),
        approval: "d".repeat(64),
        first_issued: Some(100),
        prompts: vec![
            records::digest(b"prompt-one"),
            records::digest(b"prompt-two"),
        ],
        repeat: 2,
        temperature_bits: 0.1f64.to_bits(),
        seed: 42,
        max_tokens: 20,
    };
    assert!(r.check_start(99).is_err());
    r.check_start(1899)?;
    assert!(r.check_start(1900).is_err());
    let mut proofs = BTreeSet::new();
    assert!(proofs.insert(r.proof()?));
    r.prompts.reverse();
    assert!(proofs.insert(r.proof()?));
    r.seed += 1;
    assert!(proofs.insert(r.proof()?));
    r.pin.scope = "e".repeat(64);
    assert!(proofs.insert(r.proof()?));
    r.first_issued = None;
    assert!(proofs.insert(r.proof()?));
    let body = serde_json::to_string(&r).map_err(|_| Fault::Invalid)?;
    assert!(!body.contains("prompt-one"));
    let decoded: Request = serde_json::from_str(&body).map_err(|_| Fault::Invalid)?;
    assert_eq!(decoded.proof()?, r.proof()?);
    r.temperature_bits = f64::NAN.to_bits();
    assert!(r.proof().is_err());
    Ok(())
}

#[test]
fn approval_cannot_cross_from_comparison_to_judging() -> Result<()> {
    let base = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let cx = Context::new(base.join("unused-home"), base.join("unused-vault"), true)?;
    let pins = BTreeMap::new();
    let batch = json!({"purpose":"comparison","created_at":1});
    let judge = json!({"purpose":"ai_judging","created_at":1});
    let accept = |view: &Value| {
        Ok(Some(
            view.get("plan_hash")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?
                .to_owned(),
        ))
    };
    let (hash, _, _) =
        authorize(&cx, &pins, "v1.0.0", &|| true, None, &batch, accept)?.ok_or(Fault::Invalid)?;
    assert!(matches!(
        authorize(&cx, &pins, "v1.0.0", &|| true, None, &judge, |_| Ok(Some(
            hash
        ))),
        Err(Fault::Cancelled)
    ));
    assert!(authorize(&cx, &pins, "v1.0.0", &|| true, None, &judge, |_| Ok(None))?.is_none());
    assert!(matches!(
        authorize(&cx, &pins, "v1.0.0", &|| false, None, &judge, |_| panic!()),
        Err(Fault::Cancelled)
    ));
    Ok(())
}
