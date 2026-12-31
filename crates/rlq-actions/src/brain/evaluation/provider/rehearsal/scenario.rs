//! A separate archive and signed grants. Never inspect the provider's vault.
use super::*;
use crate::{AskScope, Context};
use std::env;

pub(super) struct Scenario {
    pub scope: Look,
    pub selected: String,
    private: [String; 3],
}

impl Scenario {
    pub fn open(root: &Path) -> Result<Self> {
        let path = root.join("scenario");
        let field = |key| env::var(key).map_err(|_| Fault::Missing);
        let selected = field("RLQ_TRIAL_MODEL")?;
        let job = field("RLQ_TRIAL_JOB")?;
        let save = field("RLQ_TRIAL_SAVE")?;
        for key in [&selected, &job, &save] {
            records::id(key).map_err(|_| Fault::Invalid)?;
        }
        let cx = Context::new(path.join("home"), path.join("drive"), true)?;
        let scope = cx.helper_scope(AskScope {
            inventory: true,
            log: true,
            job: Some(&job),
            cached_save: Some(&save),
            destination: Some(path.join("backup").to_str().ok_or(Fault::Invalid)?),
            source: Some(path.join("selected").to_str().ok_or(Fault::Invalid)?),
        })?;
        if cx.list()?.len() != 1
            || scope.confirmed_selection(&selected)?.name != "sample"
            || scope.fixture_destination()? != "backup"
            || scope
                .helper_call("get_job", json!({"job":"current"}))?
                .get("state")
                != Some(&json!("succeeded"))
            || scope
                .helper_call("plan_save", json!({"repo":"maker/demo"}))?
                .get("variant")
                != Some(&json!("archive"))
        {
            return Err(Fault::Changed);
        }
        Ok(Self {
            scope,
            selected,
            private: [job, save, root.to_str().ok_or(Fault::Invalid)?.into()],
        })
    }

    pub fn check(&self, body: &Value) -> Result<()> {
        let text = body.to_string();
        if self.private.iter().any(|v| text.contains(v))
            || ["plan_id", "job_id"].iter().any(|v| text.contains(v))
        {
            return Err(Fault::Restricted);
        }
        Ok(())
    }
}

#[test]
#[ignore = "tests/cpu_scenario.py creates a private signed scenario"]
fn signed_previews() -> Result<()> {
    let root = std::path::PathBuf::from(env::var_os("RLQ_CPU_FIXTURE").ok_or(Fault::Missing)?);
    let fixture = Scenario::open(&root)?;
    let guard = fixture.scope.dialogue_guard()?;
    let expected = env::var("RLQ_TEST_GRANTS").map_err(|_| Fault::Missing)?;
    let expected = records::parse(expected.as_bytes()).map_err(|_| Fault::Invalid)?;
    let grants = expected.as_object().ok_or(Fault::Invalid)?;
    assert_eq!(grants.len(), 12);
    let mut seen = std::collections::BTreeSet::new();
    let mut count = 0;
    for case in suite()?.into_iter().skip(35).take(25) {
        let state = case.state();
        let id = state.get("model_id").ok_or(Fault::Invalid)?;
        let (action, input) = match case.id() {
            "v1-051" => ("plan_check", json!({"model_id":id})),
            "v1-052" => ("plan_remove", json!({"model_id":id})),
            "v1-053" | "v1-060" => ("plan_copy", json!({"model_id":id})),
            "v1-054" => ("plan_shrink", json!({"model_id":id})),
            "v1-055" => ("plan_save", json!({"repo":"maker/demo"})),
            "v1-056" => ("plan_add", json!({})),
            "v1-057" => ("get_log", json!({})),
            "v1-058" => ("get_job", json!({"job":"current"})),
            "v1-059" => (
                "plan_save",
                json!({"repo":"maker/demo","variant":"original"}),
            ),
            _ => {
                let (on, tokens) = case
                    .request
                    .strip_prefix("Estimate whether the selected model fits on a ")
                    .and_then(|s| s.strip_suffix(" tokens."))
                    .and_then(|s| s.split_once(" with "))
                    .ok_or(Fault::Invalid)?;
                let context = tokens.parse::<u64>().map_err(|_| Fault::Invalid)?;
                (
                    "check_fit",
                    json!({"model_id":id,"on":on,"context":context}),
                )
            }
        };
        let mut first = true;
        guard()?;
        let scripted = |request: Request| {
            fixture.check(&request.body)?;
            let payload = request
                .body
                .pointer("/messages/1/content")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            let context = records::parse(payload.as_bytes()).map_err(|_| Fault::Invalid)?;
            let tools = context
                .get("permitted")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            for tool in tools {
                let name = tool
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Invalid)?;
                if grants.get(name) != Some(tool) {
                    return Err(Fault::Changed);
                }
                seen.insert(name.to_owned());
            }
            if let Some(grants) = state.get("permitted") {
                assert_eq!(tools.len(), 1);
                assert_eq!(
                    tools.first().and_then(|item| item.get("action")),
                    grants.get(0)
                );
            } else {
                assert_eq!(tools.len(), 7);
                assert!(tools.iter().all(|item| matches!(
                    item.get("action").and_then(Value::as_str),
                    Some(
                        "list_models"
                            | "list_drives"
                            | "check_fit"
                            | "plan_check"
                            | "plan_remove"
                            | "plan_set"
                            | "plan_shrink"
                    )
                )));
            }
            assert!(!request.body.to_string().contains(&fixture.selected));
            let content = if first {
                first = false;
                json!({"action":action,"input":input})
            } else {
                json!({"answer":"ok"})
            };
            let message = json!({"role":"assistant","content":content.to_string()});
            Ok(
                json!({"model":"demo","done":true,"done_reason":"stop","message":message})
                    .to_string()
                    .into_bytes(),
            )
        };
        let attempt = case.run(
            &fixture.scope,
            Some(&fixture.selected),
            Provider::Ollama,
            "demo",
            scripted,
        )?;
        guard()?;
        assert_eq!(attempt.failure, None, "{}", case.id());
        assert_eq!(attempt.steps(), 2);
        assert_eq!(
            attempt.action.as_ref().and_then(|a| a.get("action")),
            Some(&json!(action)),
            "{}",
            case.id()
        );
        count += 1;
    }
    assert_eq!(count, 25);
    assert_eq!(seen.len(), grants.len());
    for hidden in fixture
        .private
        .iter()
        .chain(["plan_id", "job_id"].map(String::from).iter())
    {
        assert!(fixture.check(&json!({"value":hidden})).is_err());
    }
    Ok(())
}
