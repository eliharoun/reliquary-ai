//! Comparison input is data. The host supplies a separately qualified runner.
use super::*;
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
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 262144 {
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
        budget.max_total_scalar_bytes = 262144;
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
pub struct Comparison {
    tasks: Tasks,
    identities: Vec<String>,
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
    fn start(&mut self, content: &str) -> Result<String>;
    fn generate(&mut self, prompt: &str, settings: &Settings) -> Result<Measurement>;
    fn stop(&mut self) -> Result<()>;
}
impl Context {
    pub fn comparison(
        &self,
        file: &Path,
        models: &[String],
        repeat: u8,
        blind: bool,
    ) -> Result<Comparison> {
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
        let (dir, leaf) = parent(&path)?;
        let mut raw = String::new();
        dir.read(leaf)?
            .take(262145)
            .read_to_string(&mut raw)
            .map_err(|_| Fault::Invalid)?;
        let tasks = Tasks::parse(&raw)?;
        if tasks.tasks.len() * models.len() * usize::from(repeat) > 1000 {
            return Err(Fault::Invalid);
        }
        let mut identities = vec![];
        for selector in models {
            let (_, _, m, c) = self.scan(selector)?;
            if !c.intact() || !m.confirmed {
                return Err(Fault::Damage);
            }
            if identities.contains(&m.content_id) {
                return Err(Fault::Invalid);
            }
            identities.push(m.content_id)
        }
        if blind {
            let mut shuffled = identities
                .into_iter()
                .map(|id| (records::digest(Uuid::now_v7().as_bytes()), id))
                .collect::<Vec<_>>();
            shuffled.sort();
            identities = shuffled.into_iter().map(|(_, id)| id).collect()
        }
        Ok(Comparison {
            tasks,
            identities,
            repeat,
            blind,
        })
    }
}
pub struct Reports {
    private: Value,
    pub judging: Value,
    pub html: String,
}
impl Reports {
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
    pub fn preview(&self) -> Value {
        json!({"model_count":self.identities.len(),"task_count":self.tasks.tasks.len(),"repeat":self.repeat,"blind":self.blind,"execution":false,"runtime_verified":false})
    }
    pub fn evaluate(&self, runner: &mut impl Runner) -> Result<Reports> {
        let mut rows = vec![];
        let mut used = 0usize;
        for (i, content) in self.identities.iter().enumerate() {
            let digest = runner.start(content)?;
            let execute = || -> Result<Value> {
                if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(Fault::Invalid);
                }
                let mut tasks = vec![];
                for task in &self.tasks.tasks {
                    let mut runs = vec![];
                    let mut variants = BTreeSet::new();
                    for _ in 0..self.repeat {
                        match runner.generate(&task.prompt, &self.tasks.settings) {
                            Ok(m) => {
                                used = used.checked_add(m.text.len()).ok_or(Fault::Invalid)?;
                                if m.text.len() > 65536
                                    || used > 4_194_304
                                    || !m.tokens_per_second.is_finite()
                                    || m.tokens_per_second < 0.0
                                {
                                    return Err(Fault::Invalid);
                                }
                                variants.insert(records::digest(m.text.as_bytes()));
                                runs.push(json!({"response":m.text,"checks":task.checks.iter().map(|c|c.passes(&m.text)).collect::<Vec<_>>(),"first_visible_ms":m.first_visible_ms,"tokens_per_second":m.tokens_per_second,"peak_bytes":m.peak_bytes}));
                            }
                            Err(Fault::Cancelled) => return Err(Fault::Cancelled),
                            Err(e) => runs.push(json!({"error":e.status().1})),
                        }
                    }
                    tasks.push(
                        json!({"id":task.id,"distinct_responses":variants.len(),"runs":runs}),
                    );
                }
                Ok(json!({"slot":i+1,"model_digest":content,"runtime_digest":digest,"tasks":tasks}))
            };
            let mut execute = execute;
            let row = execute();
            runner.stop()?;
            rows.push(row?);
        }
        let private =
            json!({"settings":self.tasks.settings,"tasks":self.tasks.tasks,"models":rows});
        let mut judging = private.clone();
        if self.blind {
            for row in judging
                .get_mut("models")
                .and_then(Value::as_array_mut)
                .ok_or(Fault::Invalid)?
            {
                let obj = row.as_object_mut().ok_or(Fault::Invalid)?;
                obj.remove("model_digest");
                obj.remove("runtime_digest");
            }
        }
        let escaped = serde_json::to_string_pretty(&judging)
            .map_err(|_| Fault::Invalid)?
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let html = format!(
            r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'"><pre>{escaped}</pre>"#
        );
        Ok(Reports {
            private,
            judging,
            html,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = r#"name: Sample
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
    struct Synthetic {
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
                peak_bytes: None,
            })
        }
        fn stop(&mut self) -> Result<()> {
            assert!(self.loaded);
            self.loaded = false;
            Ok(())
        }
    }
    #[test]
    fn f28_blind_inert_repeat() -> Result<()> {
        let mut fake = Synthetic::default();
        let run = Comparison {
            tasks: Tasks::parse(RAW)?,
            identities: vec!["first-model".into(), "second-model".into()],
            blind: true,
            repeat: 2,
        };
        let reports = run.evaluate(&mut fake)?;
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
        let locked = reports.lock_choices(&[2, 1])?;
        assert_eq!(
            locked.pointer("/report/models/0/model_digest"),
            Some(&json!("first-model"))
        );
        Ok(())
    }
}
