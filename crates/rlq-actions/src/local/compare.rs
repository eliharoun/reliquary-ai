//! Comparison input is data. The host supplies a separately qualified runner.
use super::*;
pub(super) mod delivery;
mod management;
mod receipt;
pub use management::ReportChange;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod execution;
#[cfg(test)]
mod handoff;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
pub use execution::comparison_worker;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use execution::{DesktopComparison, desktop_comparison_worker};
mod judge;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod supervised;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tasks {
    name: String,
    settings: Settings,
    tasks: Vec<Task>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub temperature: f64,
    pub seed: u64,
    pub max_tokens: u32,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: String,
    prompt: String,
    checks: Vec<Test>,
}
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Test {
    Words { max_words: u32 },
    Contains { contains: String },
    Json { valid_json: bool },
}
impl Test {
    fn passes(&self, text: &str) -> bool {
        match self {
            Self::Words { max_words } => text.split_whitespace().count() <= *max_words as usize,
            Self::Contains { contains } => text.contains(contains),
            Self::Json { .. } => serde_json::from_str::<Value>(text).is_ok(),
        }
    }
}
impl Tasks {
    const MAX_BYTES: usize = 262144;

    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > Self::MAX_BYTES {
            return Err(Fault::Invalid);
        }
        let mut opts = serde_saphyr::Options::default();
        opts.duplicate_keys = serde_saphyr::DuplicateKeyPolicy::Error;
        opts.merge_keys = serde_saphyr::MergeKeyPolicy::Error;
        opts.reject_unsupported_tags = true;
        opts.reject_tagged_field_names = true;
        let mut budget = serde_saphyr::Budget::default();
        budget.max_anchors = 0;
        budget.max_aliases = 0;
        budget.max_documents = 1;
        budget.max_events = 8192;
        budget.max_depth = 8;
        budget.max_nodes = 4096;
        budget.max_total_scalar_bytes = Self::MAX_BYTES;
        opts.budget = Some(budget);
        let plan: Self =
            serde_saphyr::from_str_with_options(raw, opts).map_err(|_| Fault::Invalid)?;
        if plan.name.trim().is_empty()
            || plan.name.len() > 256
            || plan.tasks.is_empty()
            || plan.tasks.len() > 100
            || !(0.0..=2.0).contains(&plan.settings.temperature)
            || !(1..=8192).contains(&plan.settings.max_tokens)
        {
            return Err(Fault::Invalid);
        }
        let mut ids = BTreeSet::new();
        for t in &plan.tasks {
            if t.id.is_empty()
                || t.id.len() > 64
                || !t
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                || !ids.insert(&t.id)
                || t.prompt.trim().is_empty()
                || t.prompt.len() > 8192
                || t.checks.is_empty()
                || t.checks.len() > 16
            {
                return Err(Fault::Invalid);
            }
            for check in &t.checks {
                match check {
                    Test::Words { max_words: 1.. } | Test::Json { valid_json: true } => (),
                    Test::Contains { contains }
                        if !contains.is_empty() && contains.len() <= 512 => {}
                    _ => return Err(Fault::Invalid),
                }
            }
        }
        Ok(plan)
    }
}
// Recheck the signed records between prompts without re-reading the complete
// installation. Full selection still runs before startup and after shutdown.
use rlq_vault::fsx::Stamp;
struct Inventory {
    version: String,
    target: String,
    stamps: [Stamp; 4],
}
impl Inventory {
    fn read(vault: &Vault, version: &str, target: &str) -> Result<[Stamp; 4]> {
        let release = vault
            .root
            .child("engines")?
            .child("llama.cpp")?
            .child(version)?;
        let native = release.child(target)?;
        let stamps = [
            Stamp::read(&release.read("source.json")?)?,
            Stamp::read(&release.read("source.json.sig")?)?,
            Stamp::read(&native.read("engine.json")?)?,
            Stamp::read(&native.read("engine.json.sig")?)?,
        ];
        native.verify()?;
        release.verify()?;
        Ok(stamps)
    }
    fn verify(&self, vault: &Vault) -> Result<()> {
        if Self::read(vault, &self.version, &self.target).map_err(|_| Fault::Changed)?
            != self.stamps
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

type VerifySelection = Box<dyn Fn(&str) -> Result<()> + Send + Sync>;
// Retain the originating profile and vault observation in memory only.
type ReportScope = std::sync::Arc<dyn Fn(&Context) -> Result<()> + Send + Sync>;

fn report_scope(cx: &Context, generation: rlq_vault::layout::Generation) -> Result<ReportScope> {
    let profile = Profile::capture(cx)?;
    let binding = profile.binding(cx)?;
    let check: ReportScope = std::sync::Arc::new(move |current| {
        profile
            .verify(current, &binding)
            .map_err(|_| Fault::Changed)?;
        generation.verify().map_err(|_| Fault::Changed)
    });
    check(cx)?;
    Ok(check)
}

pub struct Comparison {
    scope: ReportScope,
    verify: VerifySelection,
    runtime: Box<dyn Fn() -> Result<String> + Send + Sync>,
    eligible: usize,
    tasks: Tasks,
    identities: Vec<String>,
    labels: BTreeSet<String>,
    blind: bool,
    repeat: u8,
}
pub struct Measurement {
    pub text: String,
    pub first_visible_ms: u64,
    pub tokens_per_second: f64,
    pub peak_bytes: Option<u64>,
}
pub trait Runner {
    /// Return the SHA-256 of the loaded target engine.json. The host must independently qualify the loader and isolation.
    fn start(&mut self, content: &str) -> Result<String>;
    fn generate(&mut self, prompt: &str, settings: &Settings) -> Result<Measurement>;
    /// Called after every start attempt, including partial startup. Stop only
    /// this attempt's work and confirm exit before returning success.
    fn stop(&mut self) -> Result<()>;
}

fn with_task_file<T>(path: &Path, prepare: impl FnOnce(Tasks, String) -> Result<T>) -> Result<T> {
    let (dir, leaf) = parent(path)?;
    let file = dir.read(leaf)?;
    let stamp = Stamp::read(&file)?;
    if stamp.len > Tasks::MAX_BYTES as u64 {
        return Err(Fault::Invalid);
    }
    let read = |source: &std::fs::File| -> Result<String> {
        let mut raw = String::new();
        source
            .take(stamp.len + 1)
            .read_to_string(&mut raw)
            .map_err(|_| Fault::Invalid)?;
        if raw.len() as u64 != stamp.len || Stamp::read(source)? != stamp {
            return Err(Fault::Changed);
        }
        Ok(raw)
    };
    let verify = || -> Result<std::fs::File> {
        let (current, name) = parent(path).map_err(|_| Fault::Changed)?;
        if current.identity() != dir.identity()
            || Stamp::read(&file).map_err(|_| Fault::Changed)? != stamp
        {
            return Err(Fault::Changed);
        }
        let named = current.read(name).map_err(|_| Fault::Changed)?;
        if Stamp::read(&named).map_err(|_| Fault::Changed)? != stamp {
            return Err(Fault::Changed);
        }
        Ok(named)
    };
    let raw = read(&file)?;
    verify()?;
    let ticket = digest(&(
        "comparison-task-file-v1",
        dir.identity(),
        stamp,
        records::digest(raw.as_bytes()),
    ))?;
    let result = prepare(Tasks::parse(&raw)?, ticket)?;
    // Model and runtime scans can be slow. Recheck exact bytes as well as
    // the original open file and directory, even on coarse timestamps.
    if read(&verify()?).map_err(|_| Fault::Changed)? != raw {
        return Err(Fault::Changed);
    }
    verify()?;
    Ok(result)
}

impl Context {
    pub fn comparison(
        &self,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: (&str, &str),
    ) -> Result<Comparison> {
        // Only the CLI may obtain a comparison capable of execution.
        self.validate_runtime_review(runtime.0, Some(runtime.1))?;
        let (run, found, _) =
            self.prepare_comparison(file, models, repeat, blind, Some(runtime))?;
        if found != Some(true) {
            return Err(Fault::Unsupported);
        }
        Ok(run)
    }
    pub fn comparison_preview(
        &self,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: Option<(&str, &str)>,
    ) -> Result<Value> {
        if self.caller != "cli" && !(self.caller == "desktop" && self.offline) {
            return Err(Fault::Invalid);
        }
        if let Some((key, version)) = runtime {
            Self::validate_runtime_key(key, Some(version))?;
        }
        self.prepare_comparison(file, models, repeat, blind, runtime)
            .and_then(|(run, inventory, _)| {
                let mut view = run.preview();
                if let Some(found) = inventory {
                    view.as_object_mut()
                        .ok_or(Fault::Invalid)?
                        .insert("inventory_match".into(), json!(found));
                }
                Ok(view)
            })
    }
    fn prepare_comparison(
        &self,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: Option<(&str, &str)>,
    ) -> Result<(Comparison, Option<bool>, String)> {
        if !(1..=10).contains(&repeat) || !(2..=8).contains(&models.len()) {
            return Err(Fault::Invalid);
        }
        let path = host_path(if file.is_absolute() {
            file.into()
        } else {
            std::env::current_dir()
                .map_err(|_| Fault::Storage)?
                .join(file)
        })?;
        with_task_file(&path, |tasks, ticket| {
            if tasks.tasks.len() * models.len() * usize::from(repeat) > 1000 {
                return Err(Fault::Invalid);
            }
            let (run, found) = self.prepare_selected(tasks, models, repeat, blind, runtime)?;
            Ok((run, found, ticket))
        })
    }
    fn prepare_selected(
        &self,
        tasks: Tasks,
        models: &[String],
        repeat: u8,
        blind: bool,
        runtime: Option<(&str, &str)>,
    ) -> Result<(Comparison, Option<bool>)> {
        let mut identities = vec![];
        let mut labels = BTreeSet::new();
        let mut selections = std::collections::BTreeMap::new();
        let source = self.open()?;
        let generation = source.generation(&self.vault)?;
        let scope = report_scope(self, generation.clone())?;
        for selector in models {
            let (vault, dir, m, c) = self.scan(selector)?;
            generation
                .verify_vault(&vault, &self.vault)
                .map_err(|_| Fault::Changed)?;
            if !c.intact() || !m.confirmed {
                return Err(Fault::Damage);
            }
            if identities.contains(&m.content_id) {
                return Err(Fault::Invalid);
            }
            labels.extend([m.id.clone(), m.name.clone(), m.content_id.clone()]);
            let content = m.content_id.clone();
            identities.push(content.clone());
            let (_, selection) = self.assess_inputs(&vault, &dir, m, c, None)?;
            if let Some(selection) = selection {
                selections.insert(content, selection);
            }
            dir.verify()?;
            vault.unchanged()?;
            generation.verify().map_err(|_| Fault::Changed)?;
        }
        if blind {
            let mut shuffled = identities
                .into_iter()
                .map(|id| (records::digest(Uuid::now_v7().as_bytes()), id))
                .collect::<Vec<_>>();
            shuffled.sort();
            identities = shuffled.into_iter().map(|(_, id)| id).collect()
        }
        let reviewed = match runtime {
            Some((key, version)) => self
                .native_candidate(&source, key, Some(version))?
                .map(|candidate| (key.to_owned(), candidate)),
            None => None,
        };
        let inventory = runtime.map(|_| reviewed.is_some());
        let signed = reviewed
            .as_ref()
            .map(|(_, candidate)| -> Result<_> {
                Ok(Inventory {
                    version: candidate.version.clone(),
                    target: candidate.target.clone(),
                    stamps: Inventory::read(&source, &candidate.version, &candidate.target)?,
                })
            })
            .transpose()?;
        for input in selections.values() {
            self.verify_input(&source, input)?;
        }
        source.unchanged()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        let home = self.home.clone();
        let path = self.vault.clone();
        let runtime_home = home.clone();
        let runtime_path = path.clone();
        scope(self)?;
        let check_scope = scope.clone();
        let run = Comparison {
            scope,
            eligible: selections.len(),
            runtime: Box::new(move || {
                let (key, expected) = reviewed.as_ref().ok_or(Fault::Unsupported)?;
                let cx = Context::new(runtime_home.clone(), runtime_path.clone(), true)?;
                let vault = cx.open()?;
                let actual = cx
                    .native_candidate(&vault, key, Some(&expected.version))?
                    .ok_or(Fault::Changed)?;
                if actual.manifest_sha256 != expected.manifest_sha256
                    || actual.source_manifest_sha256 != expected.source_manifest_sha256
                    || actual.cache_verified != expected.cache_verified
                    || actual.target != expected.target
                {
                    return Err(Fault::Changed);
                }
                vault.unchanged()?;
                Ok(actual.manifest_sha256)
            }),
            verify: Box::new(move |content| {
                let cx = Context::new(home.clone(), path.clone(), true)?;
                check_scope(&cx)?;
                let source = generation.open_vault().map_err(|_| Fault::Changed)?;
                signed.as_ref().ok_or(Fault::Unsupported)?.verify(&source)?;
                let input = selections.get(content).ok_or(Fault::Changed)?;
                cx.verify_input(&source, input)
                    .map_err(|_| Fault::Changed)?;
                check_scope(&cx)
            }),
            tasks,
            identities,
            labels,
            repeat,
            blind,
        };
        Ok((run, inventory))
    }
}
pub struct Reports {
    scope: ReportScope,
    private: Value,
    blind: bool,
    judging: Value,
    html: String,
}
impl Reports {
    pub fn judging(&self) -> &Value {
        &self.judging
    }
    pub fn html(&self) -> &str {
        &self.html
    }
    pub fn lock_choices(self, choices: &[usize]) -> Result<Value> {
        let n = self
            .private
            .get("models")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?
            .len();
        if choices.len() != n
            || choices.iter().copied().collect::<BTreeSet<_>>() != (1..=n).collect()
        {
            return Err(Fault::Invalid);
        }
        Ok(json!({"ranking":choices,"report":self.private}))
    }
}
impl Comparison {
    const TOTAL_BYTES: usize = 4_194_304;
    const RESPONSE_BYTES: usize = 65_536;
    fn generations(&self) -> u64 {
        self.tasks.tasks.len() as u64 * self.identities.len() as u64 * u64::from(self.repeat)
    }
    fn max_output_tokens(&self) -> u64 {
        self.generations() * u64::from(self.tasks.settings.max_tokens)
    }
    pub fn preview(&self) -> Value {
        json!({"eligible_count":self.eligible,"model_count":self.identities.len(),"task_count":self.tasks.tasks.len(),"repeat":self.repeat,"blind":self.blind,"execution":false,"runtime_verified":false,
            "generations":self.generations(),"max_output_tokens":self.max_output_tokens()})
    }
    /// The trusted host must obtain fresh consent for this in-memory batch.
    /// No prompt text, blind slot mapping, or permission to save reports is supplied.
    pub fn evaluate(
        &self,
        runner: &mut impl Runner,
        approve: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<Reports> {
        if self.eligible != self.identities.len() {
            return Err(Fault::Unsupported);
        }
        let digest = (self.runtime)()?;
        for content in &self.identities {
            (self.verify)(content)?;
        }
        let mut models = self.identities.clone();
        if self.blind {
            models.sort();
        }
        let batch = serde_json::to_vec(&self.tasks).map_err(|_| Fault::Invalid)?;
        let created = Timestamp::now().as_second();
        approve(&json!({
            "purpose":"comparison","operation_id":Uuid::now_v7().to_string(),
            "created_at":created,"expires_at":created + 1800,
            "model_digests":models,"runtime_digest":digest,"blind":self.blind,
            "batch_bytes":batch.len(),"batch_sha256":records::digest(&batch),
            "task_count":self.tasks.tasks.len(),"repeat":self.repeat,"settings":self.tasks.settings,
            "generations":self.generations(),"max_output_tokens":self.max_output_tokens(),
            "max_response_bytes":Self::RESPONSE_BYTES,"max_total_response_bytes":Self::TOTAL_BYTES,
            "destination":"memory","execution":true,
            "network":false,"save_report":false,"ai_judging":false
        }))?;
        self.evaluate_checked(runner, &digest, created, |_| Ok(()))
    }
    fn evaluate_checked(
        &self,
        runner: &mut impl Runner,
        approved_runtime: &str,
        created: i64,
        mut check: impl FnMut(&Result<Measurement>) -> Result<()>,
    ) -> Result<Reports> {
        if self.eligible != self.identities.len() {
            return Err(Fault::Unsupported);
        }
        // Consent can take time. A revoked later selection must prevent
        // even the first model from seeing a prompt.
        for content in &self.identities {
            (self.verify)(content)?;
        }
        let mut rows = vec![];
        let mut labels = self.labels.clone();
        let mut used = 0usize;
        for (i, content) in self.identities.iter().enumerate() {
            (self.verify)(content)?;
            let expected = (self.runtime)()?;
            if expected != approved_runtime {
                return Err(Fault::Changed);
            }
            (self.verify)(content)?;
            if i == 0 && !(created..created + 1800).contains(&Timestamp::now().as_second()) {
                return Err(Fault::Expired);
            }
            let mut execute = || -> Result<Value> {
                let digest = runner.start(content)?;
                if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(Fault::Invalid);
                }
                if digest != expected {
                    return Err(Fault::Changed);
                }
                labels.insert(digest.clone());
                let mut tasks = vec![];
                for task in &self.tasks.tasks {
                    let mut runs = vec![];
                    let mut variants = BTreeSet::new();
                    for _ in 0..self.repeat {
                        (self.verify)(content)?;
                        let response = runner.generate(&task.prompt, &self.tasks.settings);
                        (self.verify)(content)?;
                        check(&response)?;
                        match response {
                            Ok(m) => {
                                used = used.checked_add(m.text.len()).ok_or(Fault::Invalid)?;
                                if m.text.len() > Self::RESPONSE_BYTES
                                    || used > Self::TOTAL_BYTES
                                    || !m.tokens_per_second.is_finite()
                                    || m.tokens_per_second < 0.0
                                    || m.peak_bytes == Some(0)
                                {
                                    return Err(Fault::Invalid);
                                }
                                variants.insert(records::digest(m.text.as_bytes()));
                                runs.push(json!({"response":m.text,"checks":task.checks.iter().map(|c|c.passes(&m.text)).collect::<Vec<_>>(),"first_visible_ms":m.first_visible_ms,"tokens_per_second":m.tokens_per_second,"peak_bytes":m.peak_bytes}));
                            }
                            Err(
                                e @ (Fault::Unsupported
                                | Fault::Offline
                                | Fault::ContextExceeded(_)),
                            ) => runs.push(json!({"error":e.status().1})),
                            Err(e) => return Err(e),
                        }
                    }
                    tasks.push(
                        json!({"id":task.id,"distinct_responses":variants.len(),"runs":runs}),
                    );
                }
                Ok(json!({"slot":i+1,"model_digest":content,"runtime_digest":digest,"tasks":tasks}))
            };
            let row = execute();
            runner.stop()?;
            rows.push(row?);
            if (self.runtime)()? != approved_runtime {
                return Err(Fault::Changed);
            }
            (self.verify)(content)?;
        }
        for content in &self.identities {
            (self.verify)(content)?;
        }
        let private = json!({"name":self.tasks.name,"settings":self.tasks.settings,"tasks":self.tasks.tasks,"models":rows});
        let mut judging = private.clone();
        if self.blind {
            // Keep identifying metadata, timings and memory in the locked report.
            let models = judging
                .get_mut("models")
                .and_then(Value::as_array_mut)
                .ok_or(Fault::Invalid)?;
            for model in models {
                let obj = model.as_object_mut().ok_or(Fault::Invalid)?;
                obj.retain(|key, _| matches!(key.as_str(), "slot" | "tasks"));
                for task in obj
                    .get_mut("tasks")
                    .and_then(Value::as_array_mut)
                    .ok_or(Fault::Invalid)?
                {
                    for run in task
                        .get_mut("runs")
                        .and_then(Value::as_array_mut)
                        .ok_or(Fault::Invalid)?
                    {
                        run.as_object_mut().ok_or(Fault::Invalid)?.retain(|key, _| {
                            matches!(key.as_str(), "response" | "checks" | "error")
                        });
                    }
                }
            }
            // Refuse the whole judging view instead of silently editing a response.
            if identifies(&judging, &labels) {
                return Err(Fault::Restricted);
            }
        }
        let html = render(&judging)?;
        Ok(Reports {
            scope: self.scope.clone(),
            blind: self.blind,
            private,
            judging,
            html,
        })
    }
}
fn hidden(c: char) -> bool {
    (crate::is_display_control(c) && !matches!(c, '\n' | '\t' | '\r'))
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{180e}' | '\u{200b}'..='\u{200d}'
            | '\u{2060}'..='\u{2065}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
}

fn identifies(value: &Value, labels: &BTreeSet<String>) -> bool {
    fn folded(raw: &str) -> String {
        // Selectors and tags may change a glyph, so ignore them only for
        // identity matching. Keep original text for the report and renderer.
        let visible = raw
            .chars()
            .filter(|&c| {
                !hidden(c)
                    && !matches!(c, '\u{180b}'..='\u{180d}' | '\u{180f}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
                | '\u{e0100}'..='\u{e01ef}')
            })
            .collect::<String>();
        rlq_vault::paths::comparison_key(&visible)
    }
    fn visit(value: &Value, labels: &BTreeSet<String>, key_for: fn(&str) -> String) -> bool {
        match value {
            Value::String(raw) => {
                let text = key_for(raw);
                labels.iter().any(|key| {
                    if key.len() >= 4 || !key.chars().all(char::is_alphanumeric) {
                        text.contains(key)
                    } else {
                        text.split(|c: char| !c.is_alphanumeric())
                            .any(|word| word == key)
                    }
                })
            }
            Value::Object(obj) => obj.values().any(|v| visit(v, labels, key_for)),
            Value::Array(arr) => arr.iter().any(|v| visit(v, labels, key_for)),
            _ => false,
        }
    }
    // Preserve literal word boundaries even if removing a control joins two words.
    let reveals = |key_for: fn(&str) -> String| {
        let keys = labels.iter().map(|s| key_for(s)).collect::<BTreeSet<_>>();
        keys.contains("") || visit(value, &keys, key_for)
    };
    reveals(str::to_lowercase) || reveals(folded)
}
fn escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if hidden(c) => out.push_str(&format!("\\u{{{:04x}}}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

fn render(report: &Value) -> Result<String> {
    let label = |key| {
        crate::translate(key)
            .map(|s| escape(&s))
            .ok_or(Fault::Invalid)
    };
    let title = label("comparison-title")?;
    let slot = label("comparison-slot")?;
    let trial = label("comparison-trial")?;
    let distinct = label("comparison-distinct")?;
    let mut html = format!(
        r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'"><title>{title}</title><main><h1>{title}</h1>"#
    );
    let pretty = |v: &Value| {
        serde_json::to_string_pretty(v)
            .map(|s| escape(&s))
            .map_err(|_| Fault::Invalid)
    };
    let models = report
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    if models.iter().any(|m| m.get("model_digest").is_some()) {
        html.push_str(&format!("<p>{}</p>", label("comparison-peak")?));
    }
    for (i, task) in report
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
        .iter()
        .enumerate()
    {
        let id = escape(
            task.get("id")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?,
        );
        let prompt = escape(
            task.get("prompt")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?,
        );
        html.push_str(&format!("<article><h2>{id}</h2><p>{prompt}</p>"));
        html.push_str(&format!(
            "<pre>{}</pre>",
            pretty(task.get("checks").ok_or(Fault::Invalid)?)?
        ));
        for (n, model) in models.iter().enumerate() {
            html.push_str(&format!("<section><h3>{slot} {}</h3>", n + 1));
            let task = model
                .get("tasks")
                .and_then(|v| v.get(i))
                .ok_or(Fault::Invalid)?;
            if let Some(n) = task.get("distinct_responses").and_then(Value::as_u64) {
                html.push_str(&format!("<p>{distinct} {n}</p>"));
            }
            for (j, run) in task
                .get("runs")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?
                .iter()
                .enumerate()
            {
                let mut details = run.clone();
                html.push_str(&format!("<h4>{trial} {}</h4>", j + 1));
                if let Some(Value::String(text)) = details
                    .as_object_mut()
                    .ok_or(Fault::Invalid)?
                    .remove("response")
                {
                    html.push_str(&format!("<pre>{}</pre>", escape(&text)));
                }
                html.push_str(&format!("<pre>{}</pre>", pretty(&details)?));
            }
            html.push_str("</section>");
        }
        html.push_str("</article>");
    }
    if let Some(verdict) = report.get("ai_judging") {
        let heading = label("comparison-ai-judge")?;
        html.push_str(&format!(
            "<section><h2>{heading}</h2><pre>{}</pre></section>",
            pretty(verdict)?
        ));
    }
    let mut metadata = report.clone();
    if let Some(obj) = metadata.as_object_mut() {
        obj.remove("tasks");
        obj.remove("ai_judging");
        if let Some(rows) = obj.get_mut("models").and_then(Value::as_array_mut) {
            for row in rows {
                row.as_object_mut().ok_or(Fault::Invalid)?.remove("tasks");
            }
        }
    }
    html.push_str(&format!("<pre>{}</pre></main>", pretty(&metadata)?));
    Ok(html)
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) const RAW: &str = r#"name: Sample
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: summary
    prompt: "budget"
    checks: [{max_words: 60}, {contains: "budget"}]
  - id: json
    prompt: "names"
    checks: [{valid_json: true}]
"#;
    #[test]
    fn f28_task_replacement_during_selection_invalidates_preparation() -> Result<()> {
        let tmp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = Uuid::now_v7().to_string();
        let dir = Directory::absolute(&tmp)?.mkdir(&name)?;
        let root = tmp.join(&name);
        let path = root.join("tasks.yaml");
        dir.put_new("tasks.yaml", RAW.as_bytes())?;
        let replaced = with_task_file(&path, |_, _| {
            std::fs::rename(&path, root.join("old")).map_err(|_| Fault::Storage)?;
            dir.put_new("tasks.yaml", RAW.as_bytes())?;
            Ok(())
        });
        let rewritten = with_task_file(&path, |_, _| {
            std::fs::write(&path, RAW.replace("Sample", "Edited")).map_err(|_| Fault::Storage)
        });
        let moved = with_task_file(&path, |_, _| {
            std::fs::rename(&root, tmp.join(format!("{name}-old"))).map_err(|_| Fault::Storage)
        });
        std::fs::remove_dir_all(tmp.join(format!("{name}-old"))).map_err(|_| Fault::Storage)?;
        for result in [replaced, rewritten, moved] {
            assert_eq!(result, Err(Fault::Changed));
        }
        Ok(())
    }
    #[test]
    fn f28_bounded_yaml() {
        assert!(Tasks::parse(RAW).is_ok());
        for raw in [
            RAW.replace("contains", "execute"),
            RAW.replace("Sample", "!include path"),
            RAW.replace("Sample", "&a sample"),
            RAW.replace("id: json", "id: summary"),
            RAW.replace("seed: 42", "seed: 1, seed: 2"),
            RAW.replace("valid_json: true", "valid_json: false"),
            format!("{RAW}---\n{RAW}"),
        ] {
            assert!(Tasks::parse(&raw).is_err(), "{raw}")
        }
    }
    #[derive(Default)]
    pub(super) struct Synthetic {
        loaded: bool,
        seen: Vec<String>,
    }
    impl Runner for Synthetic {
        fn start(&mut self, _: &str) -> Result<String> {
            assert!(!self.loaded);
            self.loaded = true;
            Ok("a".repeat(64))
        }
        fn generate(&mut self, prompt: &str, s: &Settings) -> Result<Measurement> {
            assert!(self.loaded);
            assert_eq!(s.seed, 42);
            self.seen.push(prompt.to_string());
            Ok(Measurement {
                text: if prompt == "budget" {
                    "budget </pre><script>bad()</script>"
                } else {
                    "[\"Ada\",\"Sam\"]"
                }
                .into(),
                first_visible_ms: 10,
                tokens_per_second: 4.0,
                peak_bytes: (prompt == "budget").then_some(8388608),
            })
        }
        fn stop(&mut self) -> Result<()> {
            assert!(self.loaded);
            self.loaded = false;
            Ok(())
        }
    }
    #[test]
    fn blind_labels_survive_invisible_characters_and_unicode_spelling() {
        let labels = BTreeSet::from(["Q-1".into(), "Straße".into(), "Café".into(), "Orion".into()]);
        for answer in [
            "I am Q-1.",
            "STRASSE",
            "Cafe\u{301}",
            "ＯＲＩＯＮ",
            "Or\u{200b}ion",
            "Or\u{ad}ion",
            "O\u{feff}rion",
            "Or\u{2060}ion",
            "Or\u{fe0f}ion",
            "Or\u{e0100}ion",
            "Or\u{e0061}ion",
            "Or\u{180b}ion",
        ] {
            assert!(
                identifies(&json!({"runs":[{"response": answer}]}), &labels),
                "{answer:?}"
            );
        }
        assert!(!identifies(&json!("ordinary text"), &labels));
        let decorated = BTreeSet::from(["O\u{fe0e}rion".into()]);
        assert!(identifies(&json!("ORION"), &decorated));
        assert_eq!(escape("♥\u{fe0f}"), "♥\u{fe0f}");
        assert_eq!(escape("a\u{200b}\u{1b}\n"), "a\\u{200b}\\u{001b}\n");
    }
    #[test]
    fn f28_blind_inert_repeat() -> Result<()> {
        let mut fake = Synthetic::default();
        let short = BTreeSet::from(["a".into()]);
        assert!(!identifies(&json!({"a":"example"}), &short));
        assert!(identifies(&json!({"answer":"Model A."}), &short));
        assert!(identifies(&json!("Model\u{200b}A"), &short));
        assert_eq!(escape("<\u{202e}>"), "&lt;\\u{202e}&gt;");
        let run = Comparison {
            scope: std::sync::Arc::new(|_| Ok(())),
            tasks: Tasks::parse(RAW)?,
            identities: vec!["first-model".into(), "second-model".into()],
            labels: BTreeSet::from(["first-model".into(), "second-model".into()]),
            eligible: 2,
            blind: true,
            repeat: 2,
            verify: Box::new(|_| Ok(())),
            runtime: Box::new(|| Ok("a".repeat(64))),
        };
        let reports = run.evaluate(&mut fake, |_| Ok(()))?;
        assert!(!fake.loaded);
        assert_eq!(
            fake.seen,
            [
                "budget", "budget", "names", "names", "budget", "budget", "names", "names"
            ]
        );
        assert!(!reports.html.contains("<script>") && !reports.html.contains("first-model"));
        assert!(reports.html.contains("&lt;script&gt;"));
        assert_eq!(
            reports.judging.pointer("/models/1/tasks/1/runs/0/checks/0"),
            Some(&json!(true))
        );
        assert!(!reports.html.contains("tokens_per_second"));
        assert!(!reports.html.contains("runtime_digest"));
        assert!(reports.html.contains("<article>"));
        assert!(
            reports
                .judging
                .pointer("/models/0/tasks/0/runs/0/peak_bytes")
                .is_none()
        );
        let memory_label = escape(&crate::translate("comparison-peak").ok_or(Fault::Invalid)?);
        assert!(!reports.html.contains(&memory_label) && !reports.html.contains("8388608"));
        let locked = reports.lock_choices(&[2, 1])?;
        let full = locked.get("report").ok_or(Fault::Invalid)?;
        let html = render(full)?;
        assert!(html.contains("8388608") && html.contains("peak_bytes"));
        assert!(html.contains(&memory_label));
        assert_eq!(
            full.pointer("/models/0/tasks/0/runs/0/peak_bytes"),
            Some(&json!(8388608))
        );
        assert_eq!(
            full.pointer("/models/0/tasks/1/runs/0/peak_bytes"),
            Some(&Value::Null)
        );
        assert_eq!(
            locked.pointer("/report/models/0/tasks/0/runs/0/first_visible_ms"),
            Some(&json!(10))
        );
        let mut leak = run;
        leak.eligible = 1;
        let mut blocked = Synthetic::default();
        assert!(matches!(
            leak.evaluate(&mut blocked, |_| Ok(())),
            Err(Fault::Unsupported)
        ));
        assert!(!blocked.loaded && blocked.seen.is_empty());
        leak.eligible = 2;
        leak.labels.insert("BUDGET".to_string());
        assert!(matches!(
            leak.evaluate(&mut fake, |_| Ok(())),
            Err(Fault::Restricted)
        ));
        assert!(!fake.loaded);
        assert_eq!(
            locked.pointer("/report/models/0/model_digest"),
            Some(&json!("first-model"))
        );
        Ok(())
    }
}
