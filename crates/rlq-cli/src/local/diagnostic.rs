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
    let data = json!(plan);
    if o.dry_run {
        return Ok((0, success("diagnostic.chat-v1", data, &[])));
    }
    emit(
        true,
        &format!(
            "{}  {}",
            t("destination"),
            safe(vault.to_str().ok_or(Fault::Invalid)?)
        ),
    )?;
    emit(true, &presentation::render(&data, o.details))?;
    let displayed = consent(&plan.plan_hash, exact_line)?;
    if selected.confirm(&home)? != vault {
        return Err(Fault::Changed);
    }
    let receipt = review.approve(&displayed, true)?;
    Ok((0, success("diagnostic.chat-v1", json!(receipt), &[])))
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
