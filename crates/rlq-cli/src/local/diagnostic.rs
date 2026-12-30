//! The action owns the live review. The terminal displays its plan and
//! collects the two decisions for that same review.
use super::*;

fn consent(hash: &str, mut ask: impl FnMut(&str) -> Result<String>) -> Result<String> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    let displayed = ask("diagnostic-type")?;
    if displayed != hash || !confirmed(&ask("diagnostic-record")?, true) {
        return Err(Fault::Cancelled);
    }
    Ok(displayed)
}

pub(super) fn registered(
    cx: &Context,
    home: &std::path::Path,
    vault: &std::path::Path,
) -> Result<ConnectedVault> {
    let catalogue = cx.catalogue()?;
    let mut ids = catalogue
        .drives
        .iter()
        .filter(|(_, drive)| std::path::Path::new(&drive.path) == vault);
    let (id, _) = ids.next().ok_or(Fault::Missing)?;
    if ids.next().is_some() {
        return Err(Fault::Changed);
    }
    connected_vaults(home, std::slice::from_ref(id))?
        .pop()
        .ok_or(Fault::Missing)
}

fn confirm_plan(plan: &DiagnosticPlan, vault: &std::path::Path, details: bool) -> Result<String> {
    emit(
        true,
        &format!(
            "{}  {}",
            t("destination"),
            safe(vault.to_str().ok_or(Fault::Invalid)?)
        ),
    )?;
    emit(true, &presentation::render(&json!(plan), details))?;
    consent(&plan.plan_hash, exact_line)
}

pub(super) fn drill_chat(o: Options, terminal: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Check {
        drill: true,
        test_chat: true,
        save_report,
        report_to,
        verify_key: Some(key),
        engine_version,
        ..
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    if o.json
        || o.dry_run
        || o.yes
        || o.permanently
        || o.apply_plan.is_some()
        || o.kit.is_some()
        || (save_report && report_to.is_some())
    {
        return Err(Fault::Invalid);
    }
    if !terminal {
        return Err(Fault::Restricted);
    }
    let vault = o.vault.ok_or(Fault::Invalid)?;
    let home = home_path()?;
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let selected = registered(&cx, &home, &vault)?;
    let snapshot = cx.drill_chat(
        &selected.id,
        &key,
        engine_version.as_deref(),
        |plan: &DiagnosticPlan| {
            if plan.vault_id != selected.id || selected.confirm(&home)? != vault {
                return Err(Fault::Changed);
            }
            let answer = confirm_plan(plan, &vault, o.details)?;
            if selected.confirm(&home)? != vault {
                return Err(Fault::Changed);
            }
            Ok(answer)
        },
    )?;
    if save_report || report_to.is_some() {
        if selected.confirm(&home)? != vault {
            return Err(Fault::Changed);
        }
        emit(
            true,
            &presentation::render(&json!(snapshot.report()), o.details),
        )?;
        let review = snapshot.review(report_to.clone())?;
        return drill::save(review, &vault, report_to.as_deref());
    }
    Ok(drill_result(snapshot.into_report(), "rlq engines list"))
}

pub(super) fn run(o: Options, interactive: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Run {
        model,
        diagnostic: true,
        context: Some(tokens),
        engine_version: Some(version),
        verify_key: Some(key),
        engine,
        provider_folder: None,
        provider_item: None,
        check_loaded: false,
        connected_drive: false,
        browser: false,
        ..
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    if !offline_mode(o.offline)
        || o.yes
        || o.permanently
        || o.apply_plan.is_some()
        || o.kit.is_some()
        || engine.as_deref().is_some_and(|e| e != "llama.cpp")
    {
        return Err(Fault::Invalid);
    }
    let vault = o.vault.ok_or(Fault::Invalid)?;
    let context = u32::try_from(tokens)
        .ok()
        .filter(|n| *n > 0)
        .ok_or(Fault::Invalid)?;
    if !o.dry_run && (!interactive || !io::stdout().is_terminal()) {
        return Err(Fault::Restricted);
    }
    let home = home_path()?;
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let selected = registered(&cx, &home, &vault)?;
    let review = cx.review_diagnostic(&selected.id, &model, context, &version, &key)?;
    let plan = review.plan();
    if o.dry_run {
        return Ok((0, success("diagnostic.chat-v1", json!(plan), &[])));
    }
    let displayed = confirm_plan(plan, &vault, o.details)?;
    if selected.confirm(&home)? != vault {
        return Err(Fault::Changed);
    }
    let receipt = review.approve(&displayed, true)?;
    Ok((0, success("diagnostic.chat-v1", json!(receipt), &[])))
}

#[test]
fn drill_chat_requires_live_terminal_and_independent_key_even_with_export() -> Result<()> {
    for args in [
        vec!["check", "--drill", "--test-chat"],
        vec!["check", "sample", "--test-chat", "--verify-key", "key"],
        vec!["run", "sample", "--test-chat"],
    ] {
        assert!(Options::try_parse_from(std::iter::once("rlq").chain(args)).is_err());
    }
    let parse = |extra: Vec<&str>| {
        Options::try_parse_from(
            [
                "rlq",
                "--vault",
                "/vault",
                "check",
                "--drill",
                "--verify-key",
                "key",
                "--test-chat",
                "--engine-version",
                "v1.2.3",
            ]
            .into_iter()
            .chain(extra),
        )
        .map_err(|_| Fault::Invalid)
    };
    assert!(parse(vec!["--save-report", "--report-to", "/tmp"]).is_err());
    for target in [vec!["--save-report"], vec!["--report-to", "/tmp"]] {
        assert!(matches!(
            drill_chat(parse(target)?, false),
            Err(Fault::Restricted)
        ));
    }
    for flag in ["--json", "--dry-run", "--yes", "--permanently"] {
        assert!(matches!(
            drill_chat(parse(vec![flag, "--save-report"])?, true),
            Err(Fault::Invalid)
        ));
    }
    let mut saved = parse(vec![])?;
    saved.apply_plan = Some("-".into());
    assert!(matches!(drill_chat(saved, true), Err(Fault::Invalid)));
    assert!(matches!(
        drill_chat(parse(vec![])?, false),
        Err(Fault::Restricted)
    ));
    Ok(())
}

#[test]
fn diagnostic_needs_exact_hash_and_separate_recording_consent() {
    let hash = "a".repeat(64);
    for answer in [
        String::new(),
        "yes".into(),
        "b".repeat(64),
        format!(" {hash}"),
    ] {
        assert!(matches!(
            consent(&hash, |prompt| {
                assert_eq!(prompt, "diagnostic-type");
                Ok(answer.clone())
            }),
            Err(Fault::Cancelled)
        ));
    }
    for record in ["", "n", "no", "yes"] {
        let mut prompts = vec![];
        let result = consent(&hash, |prompt| {
            prompts.push(prompt.to_owned());
            Ok(if prompt == "diagnostic-type" {
                hash.clone()
            } else {
                record.into()
            })
        });
        assert_eq!(prompts, ["diagnostic-type", "diagnostic-record"]);
        assert_eq!(result.is_ok(), record == "yes");
    }
}

#[test]
fn diagnostic_proposal_and_saved_measurement_have_distinct_terminal_views() {
    let hash = "a".repeat(64);
    let mut data = json!({"plan_hash": hash, "model_id":"model-test", "vault_id":"vault-test",
        "action":"diagnostic.chat-v1","inputs":{"context":512},"runtime":{"version":"v1.10.0"},
        "workspace_budget_bytes":123456});
    let preview = presentation::render(&data, false);
    for field in [
        "v1.10.0",
        "512",
        "model-test",
        "vault-test",
        &hash,
        "123456",
    ] {
        assert!(preview.contains(field));
    }
    for key in ["diagnostic-review", "diagnostic-effects", "diagnostic-hash"] {
        let label = t(key);
        assert!(!label.is_empty() && preview.contains(&label));
    }
    assert!(!preview.contains(&t("diagnostic-saved")));
    data = json!({"plan_hash": hash, "visible_tokens":12, "chat_passed":false,
        "measured_millitokens_per_second":5432});
    let receipt = presentation::render(&data, false);
    assert!(receipt.contains(&t("diagnostic-fail")) && receipt.contains("5432"));
    assert!(!receipt.contains(&t("diagnostic-pass")));
}
