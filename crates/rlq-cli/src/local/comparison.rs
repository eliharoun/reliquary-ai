//! Only the live offline review may start a comparison. Saving its results
//! requires a second approval over a separate, newly prepared plan.
use super::*;

fn consent(hash: &str, answer: String) -> Result<String> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Fault::Invalid);
    }
    if answer != hash {
        return Err(Fault::Cancelled);
    }
    Ok(answer)
}

fn review_text(review: &Value, blind: bool) -> Result<String> {
    if review.get("purpose").and_then(Value::as_str) != Some("comparison")
        || review.get("destination").and_then(Value::as_str) != Some("memory")
        || review.get("blind").and_then(Value::as_bool) != Some(blind)
        || review.get("execution").and_then(Value::as_bool) != Some(true)
        || ["network", "save_report", "ai_judging"]
            .iter()
            .any(|k| review.get(k).and_then(Value::as_bool) != Some(false))
    {
        return Err(Fault::Invalid);
    }
    let mut lines = vec![
        t("compare-effects"),
        t(if blind {
            "compare-blind-review"
        } else {
            "compare-open-review"
        }),
    ];
    for (label, path) in [
        ("compare-operation", "/operation_id"),
        ("compare-created", "/created_at"),
        ("agent-expiry", "/expires_at"),
        ("diagnostic-runtime", "/runtime_digest"),
        ("compare-batch", "/batch_sha256"),
        ("compare-bytes", "/batch_bytes"),
        ("task_count", "/task_count"),
        ("repeat", "/repeat"),
        ("compare-temperature", "/settings/temperature"),
        ("compare-seed", "/settings/seed"),
        ("compare-limit", "/settings/max_tokens"),
        ("generations", "/generations"),
        ("max_output_tokens", "/max_output_tokens"),
        ("compare-reply-limit", "/max_response_bytes"),
        ("compare-total-limit", "/max_total_response_bytes"),
    ] {
        let value = review.pointer(path).ok_or(Fault::Invalid)?;
        lines.push(format!("{}  {}", t(label), safe_json(value)));
    }
    for digest in review
        .get("model_digests")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
    {
        lines.push(format!("{}  {}", t("compare-digest"), safe_json(digest)));
    }
    Ok(lines.join("\n"))
}

fn judge_review(review: &Value, model: &str) -> Result<String> {
    if review.get("purpose").and_then(Value::as_str) != Some("ai_judging")
        || review.get("includes_prompts").and_then(Value::as_bool) != Some(true)
        || review.get("includes_responses").and_then(Value::as_bool) != Some(true)
        || review.get("network").and_then(Value::as_bool) != Some(false)
    {
        return Err(Fault::Invalid);
    }
    let mut lines = vec![
        t("compare-judge-effects"),
        format!("{}  {}", t("compare-judge-id"), safe(model)),
    ];
    for (label, path) in [
        ("compare-judge-operation", "/operation_id"),
        ("compare-created", "/created_at"),
        ("agent-expiry", "/expires_at"),
        ("compare-digest", "/model_digest"),
        ("diagnostic-runtime", "/runtime_digest"),
        ("compare-batch", "/batch_sha256"),
        ("compare-bytes", "/batch_bytes"),
        ("task_count", "/task_count"),
        ("compare-temperature", "/settings/temperature"),
        ("compare-seed", "/settings/seed"),
        ("compare-limit", "/settings/max_tokens"),
        ("diagnostic-hash", "/plan_hash"),
    ] {
        let field = review.pointer(path).ok_or(Fault::Invalid)?;
        let text = match field {
            Value::String(s) => safe(s),
            Value::Number(n) => n.to_string(),
            _ => return Err(Fault::Invalid),
        };
        lines.push(format!("{}  {text}", t(label)));
    }
    Ok(lines.join("\n"))
}

fn judge_choice(hash: &str, answer: String) -> Result<Option<String>> {
    if answer.is_empty() {
        return Ok(None);
    }
    consent(hash, answer).map(Some)
}

fn judging_text(view: &Value) -> Result<String> {
    // Group responses by task. JSON quotes untrusted fields and keeps embedded
    // line breaks escaped, even when a response looks like a terminal prompt.
    let mut lines = vec![t("compare-judging")];
    let models = view
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    if models.iter().any(|m| m.get("model_digest").is_some()) {
        lines.push(t("comparison-peak"));
    }
    for model in models {
        if let Some(digest) = model.get("model_digest") {
            lines.push(format!(
                "{} {}  {}",
                t("comparison-slot"),
                model
                    .get("slot")
                    .and_then(Value::as_u64)
                    .ok_or(Fault::Invalid)?,
                safe_json(digest)
            ));
        }
    }
    let tasks = view
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    let rankings = if let Some(judge) = view.get("ai_judging") {
        let rows = judge
            .get("rankings")
            .and_then(Value::as_array)
            .filter(|r| r.len() == tasks.len())
            .ok_or(Fault::Invalid)?;
        lines.push(t("comparison-ai-judge"));
        Some(rows)
    } else {
        None
    };
    for (index, task) in tasks.iter().enumerate() {
        lines.push(format!(
            "\n{} {}  {}",
            t("compare-task"),
            index + 1,
            safe_json(task)
        ));
        for model in models {
            let row = model
                .get("tasks")
                .and_then(|v| v.get(index))
                .ok_or(Fault::Invalid)?;
            let slot = model
                .get("slot")
                .and_then(Value::as_u64)
                .ok_or(Fault::Invalid)?;
            let distinct = row
                .get("distinct_responses")
                .and_then(Value::as_u64)
                .ok_or(Fault::Invalid)?;
            lines.push(format!(
                "{} {slot}    {}  {distinct}",
                t("comparison-slot"),
                t("comparison-distinct")
            ));
            let runs = row
                .get("runs")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            for (n, run) in runs.iter().enumerate() {
                lines.push(format!(
                    "{} {}  {}",
                    t("comparison-trial"),
                    n + 1,
                    safe_json(run)
                ));
            }
        }
        if let Some(rows) = rankings {
            let row = rows
                .get(index)
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            let mut order = row
                .iter()
                .map(Value::as_u64)
                .collect::<Option<Vec<_>>>()
                .ok_or(Fault::Invalid)?;
            order.sort_unstable();
            if order.into_iter().ne(1..=models.len() as u64) {
                return Err(Fault::Invalid);
            }
            lines.push(format!(
                "{}  {}",
                t("compare-judge-order"),
                row.iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
    }
    lines.push(t("compare-end"));
    Ok(lines.join("\n"))
}

#[derive(Debug, PartialEq)]
enum Save {
    Skip,
    View,
    Locked(Vec<usize>),
}

fn choice(answer: &str, blind: bool, count: usize) -> Result<Save> {
    if answer.is_empty() {
        return Ok(Save::Skip);
    }
    if answer == "save" {
        return Ok(Save::View);
    }
    if !blind || !(2..=8).contains(&count) {
        return Err(Fault::Invalid);
    }
    let ranking = answer
        .split(' ')
        .map(|v| {
            let value = v.parse::<usize>().map_err(|_| Fault::Invalid)?;
            if value.to_string() != v {
                return Err(Fault::Invalid);
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut sorted = ranking.clone();
    sorted.sort_unstable();
    if sorted.into_iter().ne(1..=count) {
        return Err(Fault::Invalid);
    }
    Ok(Save::Locked(ranking))
}

pub(super) fn run(o: Options, interactive: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Compare {
        file,
        models,
        repeat,
        blind,
        runtime_key: Some(key),
        engine_version: Some(version),
        judge,
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    if !offline_mode(o.offline)
        || o.dry_run
        || o.yes
        || o.permanently
        || o.apply_plan.is_some()
        || o.kit.is_some()
    {
        return Err(Fault::Invalid);
    }
    let vault = o.vault.ok_or(Fault::Invalid)?;
    if o.json || !interactive || !io::stdout().is_terminal() {
        return Err(Fault::Restricted);
    }
    let home = home_path()?;
    let mut cx = Context::new(home.clone(), vault.clone(), true)?;
    let selected = diagnostic::registered(&cx, &home, &vault)?;
    install_interrupt()?;
    let stop = transfer_cancellation();
    let live = || !stop.load(std::sync::atomic::Ordering::Acquire);
    let recheck = || {
        if !live() {
            return Err(Fault::Cancelled);
        }
        if selected.confirm(&home)? != vault {
            return Err(Fault::Changed);
        }
        Ok(())
    };
    let mut reviewed = false;
    let result = cx.run_comparison(
        &file,
        &models,
        repeat,
        blind,
        (&key, &version),
        judge.as_deref(),
        &live,
        |review: &Value| {
            reviewed = true;
            recheck()?;
            let hash = review
                .get("plan_hash")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            emit(
                true,
                &format!(
                    "{}  {}\n{}  {}\n{}  {}",
                    t("vault-id"),
                    safe(&selected.id),
                    t("destination"),
                    safe(vault.to_str().ok_or(Fault::Invalid)?),
                    t("engine-release"),
                    safe(&version)
                ),
            )?;
            emit(true, &review_text(review, blind)?)?;
            emit(true, &format!("{}  {}", t("diagnostic-hash"), safe(hash)))?;
            let answer = consent(hash, exact_line("compare-type")?)?;
            recheck()?;
            Ok(answer)
        },
    );
    let mut reports = match result {
        Err(Fault::Unsupported) if !reviewed => return Ok(comparison_unavailable()),
        other => other?,
    };
    recheck()?;
    if let Some(model) = judge {
        let mut requested = false;
        let result = reports.run_judge(&cx, &model, (&key, &version), &live, |review: &Value| {
            requested = true;
            recheck()?;
            let hash = review
                .get("plan_hash")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            emit(true, &judge_review(review, &model)?)?;
            let answer = judge_choice(hash, exact_line("compare-judge-type")?)?;
            recheck()?;
            Ok(answer)
        });
        match result {
            Err(Fault::Unsupported) if !requested => emit(true, &t("compare-judge-unavailable"))?,
            Err(error) => return Err(error),
            Ok(false) => emit(true, &t("compare-judge-skipped"))?,
            Ok(true) => {}
        }
        recheck()?;
    }
    emit(true, &judging_text(reports.judging())?)?;
    let answer = exact_line(if blind {
        "compare-rank"
    } else {
        "compare-offer"
    })?;
    let skipped = || (0, success("compare", json!(t("compare-unsaved")), &[]));
    let plan = match choice(&answer, blind, models.len())? {
        Save::Skip => return Ok(skipped()),
        Save::View => reports.plan_view(&mut cx)?,
        Save::Locked(order) => reports.plan_locked(&mut cx, &order)?,
    };
    emit(true, &presentation::render(&json!(plan), o.details))?;
    emit(
        true,
        &format!("{}  {}", t("diagnostic-hash"), safe(&plan.plan_hash)),
    )?;
    let answer = exact_line("compare-save-type")?;
    if answer.is_empty() {
        return Ok(skipped());
    }
    consent(&plan.plan_hash, answer)?;
    recheck()?;
    let result = cx.apply(&plan.input, &plan, Approval::script(&plan), |_| {})?;
    emit(
        true,
        &format!("{}  {}", t("destination"), safe(&plan.destination)),
    )?;
    Ok((0, success("compare", json!(result), &[])))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JUDGE: &str = "0193a000-1111-7000-8000-4444ccdd1234";

    #[test]
    fn judge_requires_an_explicit_interactive_runtime_and_canonical_id() -> Result<()> {
        let args = [
            "rlq",
            "--offline",
            "--vault",
            "/unused",
            "compare",
            "unused.yaml",
            "--model",
            "a",
            "--model",
            "b",
            "--judge",
        ];
        let pins = ["--runtime-key", "public", "--engine-version", "v1.0.0"];
        let parse = |id, flags: &[&str]| {
            Options::try_parse_from(args.into_iter().chain([id]).chain(flags.iter().copied()))
        };
        for flags in [&pins[..0], &pins[..2], &pins[2..]] {
            assert!(parse(JUDGE, flags).is_err());
        }
        for id in [
            "name",
            "0193a000-1111-4000-8000-4444ccdd1234",
            "0193a000-1111-7000-c000-4444ccdd1234",
            "0193A000-1111-7000-8000-4444ccdd1234",
            "0193a000-1111-7000-8000-4444ccdd1234 ",
        ] {
            assert!(parse(id, &pins).is_err());
        }
        for flag in ["--dry-run", "--yes", "--json", "--permanently"] {
            let mut flags = pins.to_vec();
            flags.push(flag);
            assert!(parse(JUDGE, &flags).is_err());
        }
        let options = parse(JUDGE, &pins).map_err(|_| Fault::Invalid)?;
        assert!(matches!(&options.command, Some(Cmd::Compare {judge:Some(id),..}) if id == JUDGE));
        assert_eq!(run(options, false), Err(Fault::Restricted));
        Ok(())
    }

    #[test]
    fn judge_review_is_separate_and_does_not_print_inputs() -> Result<()> {
        let hash = "b".repeat(64);
        let review = json!({
            "purpose":"ai_judging","operation_id":"judge-operation","model_digest":"model-hash",
            "runtime_digest":"runtime-hash","created_at":100,"expires_at":1900,
            "task_count":2,"settings":{"temperature":0.0,"seed":42,"max_tokens":64},
            "batch_bytes":321,"batch_sha256":"batch-hash","plan_hash":hash,
            "includes_prompts":true,"includes_responses":true,"network":false,
            "prompt":"private-prompt","response":"private-response"
        });
        let text = judge_review(&review, JUDGE)?;
        for field in [
            "judge-operation",
            "model-hash",
            "runtime-hash",
            "batch-hash",
            "1900",
            "321",
            JUDGE,
            &hash,
        ] {
            assert!(text.contains(field));
        }
        assert!(!text.contains("private-"));
        assert!(text.contains(&t("compare-judge-effects")));
        for (key, value) in [
            ("purpose", json!("comparison")),
            ("network", json!(true)),
            ("includes_prompts", json!(false)),
            ("includes_responses", json!(false)),
        ] {
            let mut invalid = review.clone();
            *invalid.get_mut(key).ok_or(Fault::Invalid)? = value;
            assert_eq!(judge_review(&invalid, JUDGE), Err(Fault::Invalid));
        }
        assert_eq!(judge_choice(&hash, String::new())?, None);
        for wrong in ["a".repeat(64), "yes".to_owned(), format!("{hash} ")] {
            assert_eq!(judge_choice(&hash, wrong), Err(Fault::Cancelled));
        }
        assert_eq!(judge_choice(&hash, hash.clone())?, Some(hash));
        Ok(())
    }

    #[test]
    fn recommendations_are_labelled_and_do_not_expose_hidden_metadata() -> Result<()> {
        let mut view = json!({"tasks":[{"id":"apple"},{"id":"pear"}],
            "models":[{"slot":1,"tasks":[{"distinct_responses":1,"runs":[]},{"distinct_responses":1,"runs":[]}]},
                      {"slot":2,"tasks":[{"distinct_responses":1,"runs":[]},{"distinct_responses":1,"runs":[]}]}],
            "ai_judging":{"rankings":[[2,1],[1,2]],"model_digest":"private-judge"}});
        let result = judging_text(&view)?;
        assert!(!result.contains("private-judge"));
        assert!(!result.contains(&t("comparison-peak")));
        let mut identified = view.clone();
        identified
            .pointer_mut("/models/0")
            .and_then(Value::as_object_mut)
            .ok_or(Fault::Invalid)?
            .insert("model_digest".into(), json!("known"));
        assert!(judging_text(&identified)?.contains(&t("comparison-peak")));
        let label = t("compare-judge-order");
        assert!(result.contains(&t("comparison-ai-judge")));
        assert_eq!(result.matches(&label).count(), 2);
        let (_, second) = result.split_once("pear").ok_or(Fault::Invalid)?;
        assert!(result.contains(&format!("{label}  2 1")));
        assert!(second.contains(&format!("{label}  1 2")));
        for invalid in [
            json!([[2, 1]]),
            json!([[2, 1], [2, 2]]),
            json!([[1, 2], [1, "2"]]),
        ] {
            *view
                .pointer_mut("/ai_judging/rankings")
                .ok_or(Fault::Invalid)? = invalid;
            assert_eq!(judging_text(&view), Err(Fault::Invalid));
        }
        Ok(())
    }

    #[test]
    fn reject_scripted_comparisons_before_accessing_files() -> Result<()> {
        for (flags, expected) in [
            (&["--json"][..], Fault::Restricted),
            (&["--apply-plan", "-", "--yes"][..], Fault::Invalid),
            (&["--yes"][..], Fault::Invalid),
            (&["--permanently"][..], Fault::Invalid),
        ] {
            let options = Options::try_parse_from(
                ["rlq", "--offline", "--vault", "/unused"]
                    .into_iter()
                    .chain(flags.iter().copied())
                    .chain([
                        "compare",
                        "unused.yml",
                        "--model",
                        "a",
                        "--model",
                        "b",
                        "--runtime-key",
                        "key",
                        "--engine-version",
                        "v1.0.0",
                    ]),
            )
            .map_err(|_| Fault::Invalid)?;
            let mut action = "";
            assert_eq!(dispatch(options, &mut action), Err(expected));
            assert_eq!(action, "compare");
        }
        Ok(())
    }

    #[test]
    fn save_requires_a_fresh_hash_and_blind_permutation() -> Result<()> {
        let execution = "a".repeat(64);
        let report = "b".repeat(64);
        assert_eq!(consent(&execution, execution.clone())?, execution);
        for input in [
            execution,
            report.to_uppercase(),
            format!("{report} "),
            format!("{report}\n{report}"),
            "yes".to_owned(),
        ] {
            assert_eq!(consent(&report, input), Err(Fault::Cancelled));
        }
        assert_eq!(consent("invalid", "invalid".into()), Err(Fault::Invalid));
        assert_eq!(consent(&report, report.clone())?, report);
        assert_eq!(choice("", true, 2)?, Save::Skip);
        assert_eq!(choice("save", true, 2)?, Save::View);
        assert_eq!(choice("2 1", true, 2)?, Save::Locked(vec![2, 1]));
        assert_eq!(choice("2 1", false, 2), Err(Fault::Invalid));
        for bad in [
            "save ",
            "save\nsave",
            "1",
            "2 2",
            "0 1",
            "3 1",
            "1 2 3",
            "1 +2",
            "01 2",
            "1\t2",
            "1\u{1b} 2",
        ] {
            assert_eq!(choice(bad, true, 2), Err(Fault::Invalid));
        }
        Ok(())
    }

    #[test]
    fn review_excludes_prompts_and_judging_quotes_untrusted_text() -> Result<()> {
        let mut review = json!({
            "purpose":"comparison","operation_id":"operation","created_at":100,"expires_at":1900,
            "model_digests":["digest1","digest2"],"runtime_digest":"runtime","blind":true,
            "batch_bytes":500,"batch_sha256":"batch","task_count":3,"repeat":2,
            "settings":{"temperature":0.25,"seed":42,"max_tokens":100},
            "generations":12,"max_output_tokens":1200,"max_response_bytes":65536,
            "max_total_response_bytes":4194304,"destination":"memory","execution":true,
            "network":false,"save_report":false,"ai_judging":false,"prompt":"private-sentinel"
        });
        let text = review_text(&review, true)?;
        for item in [
            "operation",
            "1900",
            "digest1",
            "digest2",
            "runtime",
            "batch",
            "500",
            "0.25",
            "42",
            "1200",
            "65536",
            "4194304",
        ] {
            assert!(text.contains(item));
        }
        assert!(text.contains(&t("compare-blind-review")));
        assert!(!text.contains("private-sentinel"));
        assert_eq!(review_text(&review, false), Err(Fault::Invalid));
        *review.get_mut("network").ok_or(Fault::Invalid)? = json!(true);
        assert_eq!(review_text(&review, true), Err(Fault::Invalid));
        let result = judging_text(&json!({
            "tasks":[{"prompt":"\rabc"}],
            "models":[{"slot":1,"tasks":[{"distinct_responses":1,"runs":[{"response":"\n\u{1b}[2Jsave\u{202e}"}]}]}]
        }))?;
        assert!(result.contains("\\n\\u001b[2Jsave\\u202e") && result.contains("\\rabc"));
        assert!(!result.contains(['\r', '\u{1b}', '\u{202e}']));
        assert!(result.ends_with(&t("compare-end")));
        Ok(())
    }
}
