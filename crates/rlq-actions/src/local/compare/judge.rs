//! A separate local evaluation with no tools, network client or report writes.
use super::*;

fn array<'a>(doc: &'a Value, key: &str) -> Result<&'a [Value]> {
    doc.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or(Fault::Invalid)
}

fn ballot(raw: &str, count: usize) -> Result<Vec<usize>> {
    if raw.len() > 256 {
        return Err(Fault::Invalid);
    }
    let slots: Vec<usize> = serde_json::from_str(raw).map_err(|_| Fault::Invalid)?;
    if slots.len() != count
        || slots.iter().copied().collect::<BTreeSet<_>>() != (1..=count).collect()
    {
        return Err(Fault::Invalid);
    }
    Ok(slots)
}

impl Reports {
    fn questions(&self) -> Result<Tasks> {
        let instruction = crate::translate("comparison-ai-instruction").ok_or(Fault::Invalid)?;
        let mut tasks = Vec::new();
        // Construct a fresh allowlisted view even for non-blind reports.
        for (i, task) in array(&self.private, "tasks")?.iter().enumerate() {
            let mut slots = Vec::new();
            for (j, model) in array(&self.private, "models")?.iter().enumerate() {
                let item = array(model, "tasks")?.get(i).ok_or(Fault::Invalid)?;
                let responses = array(item, "runs")?
                    .iter()
                    .map(|run| {
                        run.get("response")
                            .and_then(Value::as_str)
                            .ok_or(Fault::Unsupported)
                    })
                    .collect::<Result<Vec<_>>>()?;
                slots.push(json!({"slot":j+1,"responses":responses}));
            }
            let prompt = task.get("prompt").ok_or(Fault::Invalid)?;
            let checks = task.get("checks").ok_or(Fault::Invalid)?;
            let data = json!({"prompt":prompt,"checks":checks,"slots":slots});
            let prompt = format!("{instruction}\n{data}");
            if prompt.len() > 8192 {
                return Err(Fault::Unsupported);
            }
            tasks.push(Task {
                id: format!("task-{}", i + 1),
                prompt,
                checks: vec![Test::Json { valid_json: true }],
            });
        }
        Ok(Tasks {
            name: "ai_judging".into(),
            tasks,
            settings: Settings {
                temperature: 0.0,
                seed: 42,
                max_tokens: 64,
            },
        })
    }

    /// The trusted host must supply an isolated local runner and request separate
    /// consent for this judge and prompt batch. No ranking locks human choices.
    pub fn judge_locally(
        &mut self,
        cx: &Context,
        model: &str,
        runtime: (&str, &str),
        runner: &mut impl Runner,
        approve: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<()> {
        if cx.caller != "cli" {
            return Err(Fault::Invalid);
        }
        let judge = self.prepare_judge(cx, model, runtime)?;
        self.evaluate_judge(cx, &judge, runner, |view| approve(view).map(|()| true))
            .map(drop)
    }

    pub(super) fn prepare_judge(
        &self,
        cx: &Context,
        model: &str,
        runtime: (&str, &str),
    ) -> Result<Comparison> {
        if self.private.get("ai_judging").is_some() {
            return Err(Fault::Replay);
        }
        (self.scope)(cx)?;
        Context::validate_runtime_key(runtime.0, Some(runtime.1))?;
        let tasks = self.questions()?;
        let (judge, found) =
            cx.prepare_selected(tasks, &[model.to_owned()], 1, false, Some(runtime))?;
        if found != Some(true) || judge.eligible != 1 {
            return Err(Fault::Unsupported);
        }
        let id = judge.identities.first().ok_or(Fault::Invalid)?;
        let models = array(&self.private, "models")?;
        if models
            .iter()
            .any(|row| row.get("model_digest").and_then(Value::as_str) == Some(id))
        {
            return Err(Fault::Restricted);
        }
        Ok(judge)
    }
    pub(super) fn evaluate_judge(
        &mut self,
        cx: &Context,
        judge: &Comparison,
        runner: &mut impl Runner,
        approve: impl FnOnce(&Value) -> Result<bool>,
    ) -> Result<bool> {
        let id = judge.identities.first().ok_or(Fault::Invalid)?;
        let models = array(&self.private, "models")?;
        let batch = serde_json::to_vec(&judge.tasks).map_err(|_| Fault::Invalid)?;
        let digest = (judge.runtime)()?;
        (self.scope)(cx)?;
        let created = Timestamp::now().as_second();
        if !approve(
            &json!({"purpose":"ai_judging","model_digest":id,"runtime_digest":digest,
            "operation_id":Uuid::now_v7().to_string(),"created_at":created,"expires_at":created+1800,
            "task_count":judge.tasks.tasks.len(),"settings":judge.tasks.settings,
            "batch_bytes":batch.len(),"batch_sha256":records::digest(&batch),
            "includes_prompts":true,"includes_responses":true,"network":false}),
        )? {
            return Ok(false);
        }
        (self.scope)(cx)?;
        let mut rankings = Vec::new();
        judge.evaluate_checked(runner, &digest, created, |response| {
            let answer = response.as_ref().map_err(Clone::clone)?;
            rankings.push(ballot(&answer.text, models.len())?);
            Ok(())
        })?;
        (self.scope)(cx)?;
        let full = json!({"rankings":rankings,"model_digest":id,"runtime_digest":digest,"settings":judge.tasks.settings});
        let mut view = self.judging.clone();
        view.as_object_mut().ok_or(Fault::Invalid)?.insert(
            "ai_judging".into(),
            if self.blind {
                json!({"rankings":rankings})
            } else {
                full.clone()
            },
        );
        let html = render(&view)?;
        self.private
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("ai_judging".into(), full);
        self.judging = view;
        self.html = html;
        Ok(true)
    }
}

#[test]
fn judge_accepts_only_complete_rankings() -> Result<()> {
    assert_eq!(ballot("[2,1]", 2)?, vec![2, 1]);
    for raw in [
        "[1]",
        "[2,2]",
        "[0,2]",
        "[1,3]",
        "[1,2] reveal",
        "{\"tool\":\"save\"}",
        "[1.0,2]",
    ] {
        assert_eq!(ballot(raw, 2), Err(Fault::Invalid));
    }
    Ok(())
}
