#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod comparison;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod diagnostic;
mod drill;
#[cfg(all(
    feature = "https",
    any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )
))]
mod private_question;
mod reports;
mod resume;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod serving;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod vault_chat;
use super::*;
fn line(prompt: &str) -> Result<String> {
    Ok(exact_line(prompt)?.trim().to_owned())
}
fn exact_line(prompt: &str) -> Result<String> {
    emit(true, &t(prompt))?;
    let mut s = String::new();
    if io::stdin()
        .lock()
        .take(4097)
        .read_line(&mut s)
        .map_err(|_| Fault::Invalid)?
        == 0
        || s.len() > 4096
    {
        return Err(Fault::Invalid);
    }
    if s.len() > 4096 || !s.ends_with('\n') {
        return Err(Fault::Invalid);
    }
    s.pop();
    Ok(s)
}
use std::io::BufRead;
fn drive_history(home: &std::path::Path, c: Catalogue) -> Result<Value> {
    let checks = historical_checks(home, &c, None)?;
    let mut rows = json!(c.drives);
    let annotations = c.drives.values().next().and_then(|d| {
        Context::new(home.to_owned(), d.path.clone().into(), true)
            .ok()?
            .organizer()
            .ok()
    });
    for (id, row) in rows.as_object_mut().ok_or(Fault::Invalid)? {
        if c.vault_trash.contains_key(id) {
            row["trashed"] = json!(true);
        }
        if let Some(name) = annotations
            .as_ref()
            .and_then(|a| a.get("vault_names")?.get(id))
        {
            row["display_name"] = name.clone();
        }
    }
    Ok(json!({"drives":rows,"checks":checks}))
}
pub(super) fn home_path() -> Result<PathBuf> {
    match std::env::var_os("RELIQUARY_HOME") {
        Some(h) => Ok(PathBuf::from(h)),
        None => default_home(),
    }
}
fn alerts(cx: &Context) -> Vec<String> {
    match cx.opening_alerts() {
        Ok(rows) => rows
            .into_iter()
            .map(|row| text(&json!({"observations":[row]})))
            .collect(),
        Err(Fault::Changed) => vec![t("alerts-review")],
        Err(_) => vec![t("alerts-failed")],
    }
}
fn offline_mode(flag: bool) -> bool {
    flag || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
}
fn dashboard(path: PathBuf, offline: bool) -> Result<()> {
    let cx = Context::new(home_path()?, path, offline)?;
    let free = match cx.free_space() {
        Ok(n) => n,
        Err(Fault::Missing) => return Ok(()),
        Err(e) => return Err(e),
    };
    if free < 2 << 30 {
        emit(true, &t("low-space"))?;
    }
    emit(
        true,
        &format!("{}  {:.2} GB", t("available"), free as f64 / 1e9),
    )?;
    let (models, evidence, signer) = cx.inventory_with_signer()?;
    if models.iter().any(|m| !m.confirmed) {
        emit(true, &t("unconfirmed"))?;
        emit(true, &format!("{}  {}", t("engine-signer"), safe(&signer)))?;
    }
    for warning in alerts(&cx) {
        emit(true, &warning)?;
    }
    let c = cx.catalogue()?;
    let groups = cx.protection(&models, &c)?;
    let mut names = std::collections::BTreeMap::new();
    for m in &models {
        names.insert(m.id.as_str(), m.name.as_str());
    }
    for warning in journal_warnings(&json!(cx.journal_report()?)) {
        emit(true, &warning)?;
    }
    if !cx.unfinished()?.is_empty() {
        emit(true, &t("unfinished-hint"))?;
    }
    if groups.is_empty() {
        return emit(true, &t("empty"));
    }
    emit(true, &t("independence"))?;
    for group in groups.iter().take(5) {
        let entry = group
            .current_models
            .iter()
            .min_by_key(|e| &e.status)
            .ok_or(Fault::Damage)?;
        let name = names.get(entry.model_id.as_str()).ok_or(Fault::Damage)?;
        emit(true, &safe(name))?;
        if let Some(facts) = evidence.get(&entry.model_id) {
            emit(true, &evidence_text(facts))?;
        }
        if group.at_risk {
            emit(true, &t("risk-copy"))?;
            emit(
                true,
                &format!("rlq copy DRIVE --model {} --dry-run", safe(&entry.model_id)),
            )?;
        }
        if let Some(n) = group.copy_goal {
            emit(true, &format!("{}  {n}", t("copy-goal")))?;
        }
        if group.high_priority {
            emit(true, &t("high-priority"))?;
        }
        if entry.incomplete_scan {
            emit(true, &t("incomplete-scan"))?;
            emit(
                true,
                &format!("rlq check {} --dry-run", safe(&entry.model_id)),
            )?;
            continue;
        }
        let key = serde_json::to_value(&entry.status).map_err(|_| Fault::Invalid)?;
        emit(
            true,
            &t(&format!("health-{}", key.as_str().ok_or(Fault::Invalid)?)),
        )?;
        emit(
            true,
            &format!("rlq check {} --no-repair", safe(&entry.model_id)),
        )?;
    }
    if groups.len() > 5 {
        emit(true, &t("more-models"))?;
    }
    Ok(())
}
fn choice(o: &Options, options: &[String]) -> Result<usize> {
    choice_named(o, options, "menu")
}
fn choice_named(o: &Options, options: &[String], prompt: &str) -> Result<usize> {
    let index = if o.plain || std::env::var_os("NO_COLOR").is_some() {
        for (i, item) in options.iter().enumerate() {
            emit(true, &format!("{} {item}", i + 1))?;
        }
        line(prompt)?
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or(Fault::Invalid)?
    } else {
        let selected = inquire::Select::new(&t(prompt), options.to_vec())
            .without_help_message()
            .prompt_skippable()
            .map_err(|_| Fault::Invalid)?
            .ok_or(Fault::Cancelled)?;
        options
            .iter()
            .position(|s| s == &selected)
            .ok_or(Fault::Invalid)?
    };
    if index >= options.len() {
        return Err(Fault::Invalid);
    }
    Ok(index)
}
fn pick_vault(o: &Options, ids: &[String]) -> Result<PathBuf> {
    let home = home_path()?;
    let connected = connected_vaults(&home, ids)?;
    let mut options = connected
        .iter()
        .map(|v| {
            let label = safe(&v.label)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(18)
                .collect::<String>();
            format!("{}  {}  {:.2} GB", v.id, label, v.free_bytes as f64 / 1e9)
        })
        .collect::<Vec<_>>();
    options.push(t("cancel"));
    let index = choice_named(o, &options, "pick-vault")?;
    connected.get(index).ok_or(Fault::Cancelled)?.confirm(&home)
}
fn settings_menu(o: &Options) -> Result<Cmd> {
    let options = [
        "settings-view",
        "settings-default",
        "settings-clear",
        "settings-high",
        "settings-normal",
        "settings-count",
        "cancel",
        "settings-alert-on",
        "settings-alert-off",
        "settings-port",
        "settings-history-on",
        "settings-history-off",
        "settings-idle",
    ]
    .map(t);
    let (field, model, value) = match choice(o, &options)? {
        0 => {
            return Ok(Cmd::Settings {
                action: Some(Setting::Get),
            });
        }
        1 => ("default-vault", "current".into(), None),
        2 => ("default-vault", "none".into(), None),
        3 => ("priority", line("choose-model")?, Some("high".into())),
        4 => ("priority", line("choose-model")?, Some("normal".into())),
        5 => (
            "copies",
            line("choose-model")?,
            Some(line("choose-copies")?),
        ),
        7 => ("source-alerts", "on".into(), None),
        8 => ("source-alerts", "off".into(), None),
        9 => ("port", line("choose-port")?, None),
        10 => ("history", "on".into(), None),
        11 => ("history", "off".into(), None),
        12 => ("idle-minutes", line("choose-idle")?, None),
        _ => return Err(Fault::Cancelled),
    };
    Ok(Cmd::Settings {
        action: Some(Setting::Set {
            field: field.into(),
            model,
            value,
        }),
    })
}
fn menu(o: &mut Options) -> Result<()> {
    let selected = o
        .vault
        .clone()
        .or_else(|| std::env::var_os("RELIQUARY_VAULT").map(PathBuf::from));
    if let Some(path) = &selected {
        dashboard(path.clone(), offline_mode(o.offline))?;
    }
    let options = [
        "save-local",
        "models",
        "check-local",
        "backup",
        "settings",
        "guide",
        "save-hub",
        "save-discover",
        "cancel",
        "menu-chat",
        "menu-ask",
        "menu-rescue",
        "menu-verify-backup",
    ]
    .map(t);
    let index = choice(o, &options)?;
    o.command = match index {
        9 => {
            o.dry_run = true;
            Some(Cmd::Open)
        }
        10 => Some(ask_menu(o)?),
        12 => Some(verify_menu(o, selected.as_deref().ok_or(Fault::Missing)?)?),
        _ => menu_command(o, index)?,
    };
    Ok(())
}
#[cfg(feature = "https")]
fn review_ask(preview: &Value) -> Result<()> {
    let target = preview
        .get("recipient")
        .and_then(Value::as_str)
        .ok_or(Fault::Invalid)?;
    emit(true, &text(preview))?;
    if line("ask-confirm")? != target {
        return Err(Fault::Cancelled);
    }
    Ok(())
}
fn ask_menu(o: &mut Options) -> Result<Cmd> {
    let choices = ["ask-local-preview", "ask-ollama", "ask-lmstudio", "cancel"].map(t);
    let provider = match choice_named(o, &choices, "ask-select")? {
        0 => None,
        1 => Some(("ollama", "127.0.0.1:11434")),
        2 => Some(("lmstudio", "127.0.0.1:1234")),
        _ => return Err(Fault::Cancelled),
    };
    let (local_model, permission) = if provider.is_some() {
        if !cfg!(feature = "https") {
            return Err(Fault::Unsupported);
        }
        if offline_mode(o.offline) {
            emit(true, &t("ask-offline"))?;
            o.dry_run = true;
        }
        let model = line("ask-model")?;
        if model.is_empty() {
            return Err(Fault::Cancelled);
        }
        let permissions = [
            "ask-question-only",
            "ask-allow",
            "ask-models-only",
            "ask-drives-only",
            "cancel",
        ]
        .map(t);
        let permission = choice_named(o, &permissions, "ask-choose-scope")?;
        if permission >= 4 {
            return Err(Fault::Cancelled);
        }
        (Some(model), permission)
    } else {
        o.dry_run = true;
        (None, 0)
    };
    let prompt = line("ask-prompt")?;
    if prompt.is_empty() {
        return Err(Fault::Cancelled);
    }
    Ok(Cmd::Ask {
        prompt,
        evaluation_from: None,
        verify_key: None,
        evaluation_sha256: None,
        runtime_key: None,
        engine_version: None,
        provider: provider.map(|(name, _)| name.into()),
        local_model,
        disclose_to: provider.map(|(_, target)| target.into()),
        allow_inventory: permission == 1,
        allow_models: permission == 2,
        allow_drives: permission == 3,
        cached_save_only: None,
        allow_log: false,
        add_from: None,
        copy_to: None,
        allow_job: None,
        cached_save: None,
    })
}
fn menu_required(prompt: &str) -> Result<String> {
    let value = line(prompt)?;
    if value.is_empty() {
        return Err(Fault::Cancelled);
    }
    Ok(value)
}
fn verify_menu(o: &Options, source: &std::path::Path) -> Result<Cmd> {
    // Registration supplies a choice only. verify_backups checks the selected
    // descriptor and reports offline, unconfirmed and shared storage separately.
    let mut choices = history(&home_path()?)?
        .drives
        .into_iter()
        .filter(|(_, drive)| std::path::Path::new(&drive.path) != source)
        .map(|(id, drive)| {
            let label = safe(drive.label.as_deref().unwrap_or_default());
            (
                format!(
                    "{}  {}",
                    label.chars().take(32).collect::<String>(),
                    safe(&id)
                ),
                id,
            )
        })
        .collect::<Vec<_>>();
    if choices.is_empty() {
        emit(true, &t("backup-no-peer"))?;
        return Err(Fault::Cancelled);
    }
    choices.sort();
    let model = menu_required("choose-model")?;
    let mut options = choices
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    if choices.len() > 1 {
        options.push(t("backup-several"));
    }
    options.push(t("cancel"));
    let index = choice_named(o, &options, "backup-pick")?;
    let verify_backup = if let Some((_, id)) = choices.get(index) {
        vec![id.clone()]
    } else if choices.len() > 1 && index == choices.len() {
        for (i, (label, _)) in choices.iter().enumerate() {
            emit(true, &format!("{} {label}", i + 1))?;
        }
        let answer = menu_required("backup-numbers")?;
        let mut ids = Vec::new();
        for token in answer.split(',').map(str::trim) {
            if !token.bytes().all(|c| c.is_ascii_digit()) {
                return Err(Fault::Invalid);
            }
            let (_, id) = token
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| choices.get(n))
                .ok_or(Fault::Invalid)?;
            if ids.contains(id) {
                return Err(Fault::Invalid);
            }
            ids.push(id.clone());
        }
        ids
    } else {
        return Err(Fault::Cancelled);
    };
    Ok(Cmd::List {
        model: Some(model),
        verify_backup,
    })
}
fn menu_command(o: &Options, index: usize) -> Result<Option<Cmd>> {
    Ok(match index {
        0 => Some(Cmd::Add {
            folder: Some(line("choose-path")?),
            name: None,
            source: Some("folder".into()),
            item: None,
            discover: false,
            for_model: None,
        }),
        1 => Some(Cmd::List {
            model: None,
            verify_backup: vec![],
        }),
        2 => Some(Cmd::Check {
            model: Some(line("choose-model")?),
            drill: false,
            test_chat: false,
            save_report: false,
            report_to: None,
            verify_key: None,
            engine_version: None,
            sources: false,
            no_repair: false,
            quick: false,
            from: vec![],
            restore_to: None,
        }),
        3 => Some(Cmd::Copy {
            drive: line("choose-path")?,
            model: Some(line("choose-model")?),
        }),
        4 => Some(settings_menu(o)?),
        5 => None,
        6 => Some(Cmd::Save(Box::new(SaveArgs {
            engine_version: None,
            verify_key: None,
            engine_from: None,
            engine_target: None,
            all_engines: false,
            resume_check: None,
            to: None,
            limit: None,
            between: None,
            sha256: None,
            alternative_for: None,
            folder: Some(line("choose-repo-name")?),
            plan: None,
            later: None,
            uses: None,
            broader: false,
            name: None,
            revision: "main".into(),
            variant: None,
            include: vec![],
            exclude: vec![],
            use_hf_token: false,
            allow_hf_token_file: false,
        }))),
        7 => Some(Cmd::Add {
            folder: None,
            name: None,
            source: None,
            item: None,
            discover: true,
            for_model: None,
        }),
        8 => return Err(Fault::Cancelled),
        11 => Some(Cmd::Check {
            model: Some(menu_required("choose-model")?),
            drill: false,
            test_chat: false,
            save_report: false,
            report_to: None,
            verify_key: None,
            engine_version: None,
            sources: false,
            no_repair: false,
            quick: false,
            from: vec![menu_required("rescue-choose-backup")?],
            restore_to: Some(menu_required("rescue-choose-spare")?),
        }),
        _ => return Err(Fault::Invalid),
    })
}
fn first_path() -> Result<PathBuf> {
    emit(true, &t("storage-heading"))?;
    let hints = storage_hints();
    for hint in &hints {
        if hint.recommended {
            emit(true, &t("storage-suggested"))?;
        }
        emit(
            true,
            &format!("{}  {:.2} GB", safe(&hint.mount), hint.free as f64 / 1e9),
        )?;
    }
    if !hints.iter().any(|hint| hint.recommended) {
        emit(true, &t("storage-tip"))?;
    }
    for key in ["storage-note", "storage-cancel"] {
        emit(true, &t(key))?;
    }
    let path = line("choose-path")?;
    if path.is_empty() {
        return Err(Fault::Cancelled);
    }
    Ok(path.into())
}
fn first_save(o: &Options) -> Result<Option<Cmd>> {
    let choices = ["storage-later", "save-local", "save-hub", "save-discover"].map(t);
    match choice_named(o, &choices, "storage-now") {
        Ok(0) | Err(Fault::Cancelled) => Ok(None),
        Ok(1) => menu_command(o, 0),
        Ok(2) => menu_command(o, 6),
        Ok(3) => menu_command(o, 7),
        _ => Err(Fault::Invalid),
    }
}
pub(super) fn load(path: &str) -> Result<Plan> {
    let mut bytes = Vec::new();
    if path != "-" {
        return Plan::read_path(std::path::Path::new(path));
    }
    io::stdin()
        .lock()
        .take((16 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Fault::Invalid)?;
    Plan::parse(&bytes)
}
#[cfg(feature = "https")]
fn conversion_consent(hash: &str, ask: impl FnOnce(&str) -> Result<String>) -> Result<String> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    let answer = ask("convert-type")?;
    if answer != hash {
        return Err(Fault::Cancelled);
    }
    Ok(answer)
}

#[cfg(feature = "mcp")]
fn confirm_decline(
    id: &str,
    request: &Value,
    prompt: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    if request.get("plan_id").and_then(Value::as_str) != Some(id) {
        return Err(Fault::Changed);
    }
    let summary = approval_summary(request).ok_or(Fault::Changed)?;
    let answer = prompt(&summary)?;
    if answer != id {
        return Err(Fault::Cancelled);
    }
    Ok(answer)
}

#[cfg(all(test, feature = "mcp"))]
#[test]
fn decline_requires_matching_summary_and_exact_owner_input() -> Result<()> {
    let id = "018eb903-d045-7602-a7d3-71b55244f779";
    let mut row = json!({"plan_id":id,"action":"add","effect":"costly","network":false,
                         "expires_at":12345,"private":"hidden"});
    let approved = confirm_decline(id, &row, |text| {
        assert!(text.contains(id) && text.contains("add") && text.contains("12345"));
        assert!(
            text.contains(&t("agent-request-costly")) && text.contains(&t("agent-request-local"))
        );
        assert!(!text.contains("hidden"));
        Ok(id.to_owned())
    })?;
    assert_eq!(approved, id);
    for wrong in ["", "yes", &format!(" {id}"), &format!("{id} ")] {
        assert_eq!(
            confirm_decline(id, &row, |_| Ok(wrong.into())),
            Err(Fault::Cancelled)
        );
    }
    assert_eq!(
        confirm_decline("other", &row, |_| panic!()),
        Err(Fault::Changed)
    );
    *row.get_mut("network").ok_or(Fault::Invalid)? = json!("false");
    assert_eq!(confirm_decline(id, &row, |_| panic!()), Err(Fault::Changed));
    Ok(())
}

fn ollama_item(
    cx: &Context,
    model: &str,
    folder: &std::path::Path,
    item: Option<String>,
    find_copy: bool,
) -> Result<Option<String>> {
    match (item, find_copy) {
        (Some(item), false) => Ok(Some(item)),
        (None, true) => cx.unique_ollama_receipt(model, folder),
        _ => Err(Fault::Invalid),
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
fn ollama_details(model: &str, tag: &str, digest: &str, context: u64, address: &str) -> Result<()> {
    for (label, value) in [
        ("ollama-import-model", model),
        ("ollama-memory-tag", tag),
        ("ollama-memory-manifest", digest),
        ("fit-context", &context.to_string()),
        ("ollama-memory-service", address),
    ] {
        emit(true, &format!("{}  {}", t(label), safe(value)))?;
    }
    Ok(())
}

#[cfg(any(
    test,
    all(target_os = "macos", target_arch = "aarch64", feature = "https")
))]
fn inventory_result(requested: u64, observed: Option<u32>) -> String {
    let Some(actual) = observed else {
        return t("ollama-inventory-absent");
    };
    let status = if u64::from(actual) == requested {
        "ollama-inventory-match"
    } else {
        "ollama-inventory-mismatch"
    };
    format!("{}  {actual}\n{}", t("ollama-inventory-context"), t(status))
}

fn terminal_provider_supported(command: &str, os: &str, arch: &str, https: bool) -> bool {
    https
        && matches!(
            (command, os, arch),
            (
                "ollama-memory" | "ollama-ask" | "lmstudio-ask" | "ollama-inventory",
                "macos",
                "aarch64"
            ) | ("lmstudio-ask", "linux", "x86_64" | "aarch64")
        )
}

#[cfg(any(
    test,
    all(
        feature = "https",
        any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )
    )
))]
fn live_question(prompt: Option<String>, read: impl FnOnce() -> Result<String>) -> Result<String> {
    let text = match prompt {
        Some(text) => text,
        None => {
            let text = read()?;
            if text.trim().is_empty() {
                return Err(Fault::Cancelled);
            }
            text
        }
    };
    if text.trim().is_empty() || clean_field(&text) != text {
        return Err(Fault::Invalid);
    }
    Ok(text)
}

impl ProviderQuestion {
    fn run(self, cx: &Context, ollama_item: Option<&str>, dry_run: bool) -> Result<(u8, Value)> {
        let Self {
            model,
            prompt,
            context,
            provider_folder,
            allow_models,
            allow_drives,
            allow_inventory,
        } = self;
        let (action, engine, preview) = if ollama_item.is_some() {
            ("ollama-ask", "ollama", "ollama-ask-preview")
        } else {
            ("lmstudio-ask", "lmstudio", "lmstudio-ask-preview")
        };
        let (scope, keyword, notice) = match (allow_models, allow_drives, allow_inventory) {
            (false, false, false) => ("question", "ASK", "provider-ask-question"),
            (true, false, false) => ("models", "MODELS", "provider-ask-models"),
            (false, true, false) => ("drives", "DRIVES", "provider-ask-drives"),
            (false, false, true) => ("inventory", "INVENTORY", "provider-ask-inventory"),
            _ => return Err(Fault::Invalid),
        };
        if dry_run {
            let review = cx.provider_review(
                &model,
                Some(context),
                engine,
                false,
                Some(&provider_folder),
                ollama_item,
            )?;
            return Ok((0, success(action, json!(review), &[t(preview), t(notice)])));
        }
        #[cfg(not(all(
            feature = "https",
            any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(
                    target_os = "linux",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                )
            )
        )))]
        {
            let _ = (scope, keyword, prompt);
            Err(Fault::Unsupported)
        }
        #[cfg(all(
            feature = "https",
            any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(
                    target_os = "linux",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                )
            )
        ))]
        {
            let prompt = live_question(prompt, private_question::read)?;
            let confirm = |address: &str, disclosure: &str, first: &[String]| {
                emit(true, &t(disclosure))?;
                emit(true, &t(notice))?;
                emit(
                    true,
                    &first_checks(first.iter().map(String::as_str), scope == "inventory"),
                )?;
                let expected = format!("{keyword} {address}");
                private_question::discard_pending()?;
                emit(true, &safe(&expected))?;
                let typed = exact_line("ollama-memory-type")?;
                if typed != expected {
                    return Err(Fault::Cancelled);
                }
                install_interrupt()?;
                Ok(typed)
            };
            let reply = match ollama_item {
                #[cfg(target_os = "linux")]
                Some(_) => return Err(Fault::Unsupported),
                #[cfg(target_os = "macos")]
                Some(item) => cx.ollama_ask(
                    &model,
                    context,
                    (&provider_folder, item),
                    &prompt,
                    scope,
                    |tag, digest, address, first| {
                        ollama_details(&model, tag, digest, context, address)?;
                        confirm(address, "ollama-ask-disclosure", first)
                    },
                )?,
                None => cx.lmstudio_ask(
                    &model,
                    context,
                    &provider_folder,
                    &prompt,
                    scope,
                    |publisher_key, address, first| {
                        for (label, value) in [
                            ("ollama-import-model", model.as_str()),
                            ("lmstudio-ask-key", publisher_key),
                            ("fit-context", &context.to_string()),
                            ("lmstudio-ask-address", address),
                        ] {
                            emit(true, &format!("{}  {}", t(label), safe(value)))?;
                        }
                        confirm(address, "lmstudio-ask-disclosure", first)
                    },
                )?,
            };
            Ok((0, success(action, reply, &[])))
        }
    }
}

fn unresolved_copy(action: &str) -> (u8, Value) {
    (
        4,
        json!({"schema":1,"action":action,"ok":false,"warnings":[],
        "error":{"code":"OLLAMA_COPY_UNRESOLVED","message":t("ollama-copy-unresolved"),
        "safe":t("safe"),"next":["rlq add FOLDER --discover --source ollama --for-model MODEL_ID"]}}),
    )
}

fn comparison_unavailable() -> (u8, Value) {
    (
        6,
        json!({"schema":1,"action":"compare","ok":false,"error":{"code":"COMPARISON_UNAVAILABLE","message":t("compare-preview"),"safe":t("safe"),"next":["rlq engines list"]},"warnings":[]}),
    )
}

pub(super) fn dispatch(mut o: Options, action: &mut &'static str) -> Result<(u8, Value)> {
    let interactive = !o.json && io::stdin().is_terminal() && io::stderr().is_terminal();
    // No stored approval may substitute for consent at the local terminal.
    let terminal_provider = match &o.command {
        Some(Cmd::Run {
            check_loaded: true,
            model,
            engine,
            context,
            provider_item,
            find_copy,
            ..
        }) => {
            *action = "run";
            match engine.as_deref() {
                Some("lmstudio") if provider_item.is_none() && !find_copy => None,
                Some("ollama")
                    if provider_item.is_some() != *find_copy
                        && provider_item
                            .as_ref()
                            .is_none_or(|item| !item.trim().is_empty())
                        && context.is_some_and(|n| n > 0 && u32::try_from(n).is_ok()) =>
                {
                    Some(("ollama-inventory", model, None))
                }
                _ => return Err(Fault::Invalid),
            }
        }
        Some(Cmd::OllamaMemory { model, .. }) => Some(("ollama-memory", model, None)),
        Some(Cmd::OllamaAsk { question, .. }) => {
            Some(("ollama-ask", &question.model, question.prompt.as_ref()))
        }
        Some(Cmd::LmstudioAsk(question)) => {
            Some(("lmstudio-ask", &question.model, question.prompt.as_ref()))
        }
        _ => None,
    };
    if let Some((name, model, prompt)) = terminal_provider {
        *action = if name == "ollama-inventory" {
            "run"
        } else {
            name
        };
        if prompt.is_some_and(|p| p.trim().is_empty() || clean_field(p) != p.as_str()) {
            return Err(Fault::Invalid);
        }
        if o.apply_plan.is_some()
            || o.yes
            || o.permanently
            || o.kit.is_some()
            || !canonical_id(model)
        {
            return Err(Fault::Invalid);
        }
        if o.dry_run {
            o.offline = true;
        } else {
            if offline_mode(o.offline) {
                return Err(Fault::Offline);
            }
            if !interactive || !io::stdout().is_terminal() {
                return Err(Fault::Restricted);
            }
            if !terminal_provider_supported(
                name,
                std::env::consts::OS,
                std::env::consts::ARCH,
                cfg!(feature = "https"),
            ) {
                return Err(Fault::Unsupported);
            }
        }
    }
    if matches!(o.command, Some(Cmd::Reports { .. })) {
        *action = "reports";
        return reports::run(o, interactive && io::stdout().is_terminal(), action);
    }
    // Reject saved plans and piped input before loading any approval.
    if matches!(
        o.command,
        Some(Cmd::Check {
            test_chat: true,
            ..
        })
    ) {
        *action = "check.drill";
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        return diagnostic::drill_chat(o, interactive && io::stdout().is_terminal());
        #[cfg(not(all(feature = "https", any(target_os = "macos", target_os = "linux"))))]
        return Err(Fault::Unsupported);
    }
    if let Some(Cmd::Check {
        save_report,
        report_to,
        ..
    }) = &o.command
        && (*save_report || report_to.is_some())
    {
        *action = "check.drill";
        return drill::export(o, interactive && io::stdout().is_terminal());
    }
    // Never consume a stored approval or read a prompt from a pipe for execution.
    if !o.dry_run
        && matches!(
            &o.command,
            Some(Cmd::Compare {
                runtime_key: Some(_),
                ..
            })
        )
    {
        *action = "compare";
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        return comparison::run(o, interactive);
        #[cfg(not(all(feature = "https", any(target_os = "macos", target_os = "linux"))))]
        return Ok(comparison_unavailable());
    }
    // Both reviews require a live terminal. Reject saved plans before reading stdin.
    if let Some(Cmd::Shrink {
        size_with_matrix,
        convert_with_matrix,
        ..
    }) = &o.command
        && (size_with_matrix.is_some() || convert_with_matrix.is_some())
    {
        *action = if convert_with_matrix.is_some() {
            "shrink.convert"
        } else {
            "shrink.sizing"
        };
        if !offline_mode(o.offline) || o.apply_plan.is_some() || o.yes || o.permanently {
            return Err(Fault::Invalid);
        }
        if !o.dry_run && (!interactive || !io::stdout().is_terminal()) {
            return Err(Fault::Restricted);
        }
    }
    // An explicit release selects interactive serving. It never accepts a
    // stored plan, including a plan supplied on the prompt input stream.
    if let Some(Cmd::Serve {
        engine_version,
        verify_key,
        compare,
        ..
    }) = &o.command
        && (engine_version.is_some() || verify_key.is_some() || compare.is_some())
    {
        *action = if compare.is_some() {
            "serve.pair-v1"
        } else {
            "serve.text-v1"
        };
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        return serving::run(o, interactive);
        #[cfg(not(all(feature = "https", any(target_os = "macos", target_os = "linux"))))]
        return Err(Fault::Unsupported);
    }
    // A chat approval is for one foreground session. Reject other sources
    // of authority before reading a saved plan, including one on stdin.
    if matches!(o.command, Some(Cmd::Run { chat: true, .. })) {
        *action = "run.chat";
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        return vault_chat::run(o, interactive);
        #[cfg(not(all(feature = "https", any(target_os = "macos", target_os = "linux"))))]
        return Err(Fault::Unsupported);
    }
    // A diagnostic review belongs to its live watcher. Never read a generic
    // plan or enter the ordinary run or provider paths for this operation.
    if matches!(
        o.command,
        Some(Cmd::Run {
            diagnostic: true,
            ..
        })
    ) {
        *action = "diagnostic.chat-v1";
        #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
        return diagnostic::run(o, interactive);
        #[cfg(not(all(feature = "https", any(target_os = "macos", target_os = "linux"))))]
        return Err(Fault::Unsupported);
    }
    if o.kit.is_some()
        && !matches!(
            o.command,
            Some(
                Cmd::Copy { .. }
                    | Cmd::Vault {
                        action: Drive::Create { .. } | Drive::AddKit
                    }
            )
        )
    {
        return Err(Fault::Invalid);
    }
    #[cfg(feature = "mcp")]
    if let Some(Cmd::Client { client, change }) = &o.command {
        *action = "mcp.change";
        if o.yes || o.permanently || o.apply_plan.is_some() {
            return Err(Fault::Invalid);
        }
        if !o.dry_run && (!interactive || !io::stdout().is_terminal()) {
            return Err(Fault::Restricted);
        }
        let vault = o.vault.ok_or(Fault::Invalid)?;
        let review =
            ClientChange::review(Context::new(home_path()?, vault, true)?, client, change)?;
        let plan = review.plan();
        if o.dry_run {
            return Ok((0, success(action, plan.clone(), &[])));
        }
        let hash = plan
            .get("plan_hash")
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)?
            .to_owned();
        let phrase = match change.as_str() {
            "enable" => format!("ENABLE {client} INVENTORY"),
            "disable" => format!("DISABLE {client} INVENTORY"),
            "disconnect" => format!("DISCONNECT {client}"),
            _ => return Err(Fault::Invalid),
        };
        emit(true, &client_change_text(plan))?;
        emit(true, &phrase)?;
        let answer = exact_line("client-change-type")?;
        if answer != phrase {
            return Err(Fault::Cancelled);
        }
        let receipt = review.approve(&hash, &answer)?;
        return Ok((0, success(action, receipt, &[])));
    }
    #[cfg(feature = "mcp")]
    if matches!(o.command, Some(Cmd::Usage)) {
        *action = "usage";
        if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.vault.is_some() {
            return Err(Fault::Invalid);
        }
        let data = Review::transfer_usage(home_path()?)?;
        return Ok((0, success(action, data, &[])));
    }
    #[cfg(feature = "mcp")]
    if let Some(cmd @ (Cmd::Jobs { .. } | Cmd::Approvals { .. })) = &o.command {
        *action = match cmd {
            Cmd::Approvals {
                estimate: Some(_), ..
            } => "approvals.estimate",
            Cmd::Approvals { .. } => "approvals",
            _ => "jobs",
        };
        if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.vault.is_some() {
            return Err(Fault::Invalid);
        }
        let data = match cmd {
            Cmd::Approvals {
                estimate: Some(id), ..
            } => Review::pending_estimate(home_path()?, id)?,
            Cmd::Approvals { offset, .. } => Review::list_approvals(home_path()?, *offset)?,
            Cmd::Jobs { offset } => Review::list_jobs(home_path()?, *offset)?,
            _ => return Err(Fault::Invalid),
        };
        return Ok((0, success(action, data, &[])));
    }
    #[cfg(feature = "mcp")]
    if let Some(Cmd::Job { plan_id, cancel }) = &o.command {
        *action = "job";
        if o.yes || o.permanently || o.dry_run || o.apply_plan.is_some() || o.vault.is_some() {
            return Err(Fault::Invalid);
        }
        let result = if *cancel {
            if !interactive {
                return Err(Fault::Invalid);
            }
            Review::cancel_job(home_path()?, plan_id, |caller, job| {
                emit(true, &t("agent-cancel"))?;
                emit(true, &safe(caller))?;
                emit(true, &format!("{}  {}", t("agent-plan-id"), safe(plan_id)))?;
                emit(true, &format!("{}  {}", t("agent-job-id"), safe(job)))?;
                line("agent-stop-type")
            })?
        } else {
            Review::inspect_job(home_path()?, plan_id)?
        };
        return Ok((0, success("job", result, &[])));
    }
    #[cfg(feature = "mcp")]
    if let Some(Cmd::Decline { plan_id }) = &o.command {
        *action = "decline";
        if !interactive
            || !io::stdout().is_terminal()
            || o.yes
            || o.permanently
            || o.dry_run
            || o.apply_plan.is_some()
            || o.vault.is_some()
        {
            return Err(Fault::Invalid);
        }
        let review = Review::review_decline(home_path()?, plan_id)?;
        let answer = confirm_decline(plan_id, &review.summary(), |summary| {
            emit(true, &t("agent-decline-review"))?;
            emit(true, summary)?;
            exact_line("agent-decline-type")
        })?;
        review.decline(&answer)?;
        return Ok((0, success("decline", json!(t("agent-declined")), &[])));
    }
    #[cfg(feature = "mcp")]
    if let Some(Cmd::Approve { plan_id }) = &o.command {
        *action = "approve";
        if !interactive
            || o.yes
            || o.permanently
            || o.dry_run
            || o.apply_plan.is_some()
            || o.vault.is_some()
        {
            return Err(Fault::Invalid);
        }
        let review = Review::load(home_path()?, plan_id, offline_mode(o.offline))?;
        let plan = review.plan();
        emit(true, &t("agent-human"))?;
        emit(true, &safe(&plan.caller))?;
        emit(true, &safe(review.vault().to_str().ok_or(Fault::Invalid)?))?;
        emit(true, &presentation::render(&json!(plan), o.details))?;
        emit(
            true,
            &t(match plan.input {
                Input::Hub { .. } => "agent-download",
                Input::Destroy { .. } => "permanent-risk",
                Input::Remove { .. } => "risk",
                Input::Copy { .. } => "independence",
                Input::Add { .. } => "unknown",
                _ => "agent-repair",
            }),
        )?;
        emit(true, &format!("{}  {}", t("agent-expiry"), plan.expires_at))?;
        emit(true, &format!("{}  {}", t("confirmation-id"), plan_id))?;
        let answer = line("agent-type")?;
        if &answer != plan_id {
            return Err(Fault::Cancelled);
        }
        let budget = review.budget()?;
        let confirmation = if let Some(quote) = &budget {
            emit(true, &format!("{}  {}", t("agent-limit"), quote.limit()))?;
            emit(
                true,
                &format!("{}  {}", t("agent-requested"), quote.requested()),
            )?;
            emit(true, &format!("{}  {}", t("agent-combined"), quote.total()))?;
            Some(line("agent-overage")?)
        } else {
            None
        };
        let target = if plan.permanent {
            emit(
                true,
                &format!("{}  {}", t("confirmation-id"), safe(plan.confirmation()?)),
            )?;
            Some(line("type-target")?)
        } else {
            None
        };
        review.approve(&answer, budget, confirmation.as_deref(), target)?;
        return Ok((0, success("approve", json!(t("agent-approved")), &[])));
    }
    let stored = o.apply_plan.as_deref().map(load).transpose()?;
    let stored_input = stored.as_ref().map(|p| &p.input);
    // Only an omitted command may infer scope from a plan. Both actions
    // compare the requested scope with the original before any approval.
    let history_scope = match (&o.command, stored_input) {
        (Some(Cmd::ClearHistory { chat }), _) => Some(chat.as_deref()),
        (None, Some(Input::ClearHistory)) => Some(None),
        (None, Some(Input::RemoveChat { chat, .. })) => Some(Some(chat.as_str())),
        (_, Some(Input::ClearHistory | Input::RemoveChat { .. })) => return Err(Fault::Changed),
        _ => None,
    };
    if let Some(chat) = history_scope {
        *action = "clear-history";
        if o.vault.is_some() || o.kit.is_some() {
            return Err(Fault::Invalid);
        }
        let home = home_path()?;
        let (p, risk, next) = if let Some(id) = chat {
            if !canonical_id(id) {
                return Err(Fault::Invalid);
            }
            (
                remove_chat_plan(&home, id, stored.as_ref())?,
                t("remove-chat-risk"),
                format!("rlq clear-history --chat {id} --dry-run"),
            )
        } else {
            (
                clear_history_plan(&home, stored.as_ref())?,
                t("clear-chats-risk"),
                "rlq clear-history --dry-run".to_owned(),
            )
        };
        if let Some(id) = o.confirm_id.as_deref()
            && id != p.confirmation()?
        {
            return Err(Fault::Invalid);
        }
        if o.dry_run {
            return Ok((0, success(action, json!(p), &[risk])));
        }
        let typed = if interactive {
            emit(true, &presentation::render(&json!(p), o.details))?;
            exact_line("type-target")?
        } else if o.yes && o.permanently {
            p.confirmation()?.to_owned()
        } else {
            return Ok((
                4,
                json!({"schema":1,"action":action,"ok":false,"error":{"code":"NEEDS_APPROVAL","message":t("permanent-approval"),"safe":risk,"plan":p,"next":[next]},"warnings":[]}),
            ));
        };
        if typed != p.confirmation()? {
            return Err(Fault::Cancelled);
        }
        let grant = Approval::permanent(&p, &typed)?;
        return Ok((0, success(action, clear_history(&home, &p, grant)?, &[])));
    }
    let mut first_use = false;
    let from_menu = o.command.is_none() && stored.is_none();
    if from_menu {
        if interactive && !o.yes && !o.dry_run {
            if o.vault.is_none() && std::env::var_os("RELIQUARY_VAULT").is_none() {
                let exe = std::env::current_exe().map_err(|_| Fault::Storage)?;
                let path = match select_vault(&home_path()?, &exe, false)? {
                    VaultChoice::Known(path) => Some(path),
                    VaultChoice::Ambiguous(ids) => Some(pick_vault(&o, &ids)?),
                    VaultChoice::None => {
                        let path = first_path()?;
                        if path.try_exists().map_err(|_| Fault::Storage)? {
                            Some(path)
                        } else {
                            first_use = true;
                            o.command = Some(Cmd::Vault {
                                action: Drive::Create {
                                    path: Some(path),
                                    name: None,
                                },
                            });
                            None
                        }
                    }
                };
                if let Some(path) = path {
                    o.vault = Some(path);
                    menu(&mut o)?;
                }
            } else {
                menu(&mut o)?;
            }
        }
        if o.command.is_none() {
            return Ok((0, success("help", json!(t("help")), &[])));
        }
    }
    #[cfg(feature = "https")]
    if matches!(
        &o.command,
        Some(Cmd::Pack {
            action: PackCommand::Save { .. }
        })
    ) || matches!(
        &o.command,
        Some(Cmd::Engines {
            action: EngineCmd::Fetch { .. }
        })
    ) || matches!(&o.command, Some(Cmd::Save(args)) if args.folder.as_ref().is_some_and(|f|!std::path::Path::new(f).is_absolute()))
        || matches!(&o.command, Some(Cmd::ImportOllama { .. }))
        || stored.as_ref().is_some_and(|p| p.network)
    {
        install_interrupt()?;
    }
    if let Some(result) = search_request(&o, stored.is_some(), action)? {
        return Ok(result);
    }
    let home = home_path()?;
    let explicit = match &o.command {
        Some(Cmd::Vault {
            action: Drive::Create { path, .. },
        }) => path.clone(),
        Some(Cmd::Vault {
            action: Drive::Register { path },
        }) => Some(path.clone()),
        _ => None,
    };
    if explicit.is_some() && o.vault.is_some() && explicit != o.vault {
        return Err(Fault::Invalid);
    }
    let mut vault = explicit
        .or_else(|| o.vault.clone())
        .or_else(|| std::env::var_os("RELIQUARY_VAULT").map(PathBuf::from));
    if let Some(Cmd::Add {
        folder,
        name,
        source,
        item: None,
        discover: true,
        for_model: None,
    }) = &o.command
        && (folder.is_none() || matches!(source.as_deref(), Some("ollama" | "hf_cache")))
    {
        *action = "add.discover";
        if o.yes || o.dry_run || stored.is_some() || name.is_some() {
            return Err(Fault::Invalid);
        }
        let discovery = discover_providers(
            &home,
            vault.as_deref(),
            source.as_deref(),
            folder.as_deref(),
        )?;
        return Ok((
            0,
            success(action, json!(discovery), &[t("unverified-candidates")]),
        ));
    }
    if vault.is_none()
        && let Some(
            Input::TrashVault { vault: id }
            | Input::RestoreVault { vault: id }
            | Input::PurgeVault { vault: id }
            | Input::Forget { vault: id }
            | Input::Organize {
                edit: Organization::LabelVault { vault: id, .. },
                ..
            },
        ) = stored.as_ref().map(|p| &p.input)
    {
        vault = Some(
            history(&home)?
                .drives
                .get(id)
                .ok_or(Fault::Missing)?
                .path
                .clone()
                .into(),
        );
    }
    if vault.is_none() {
        match &o.command {
            Some(Cmd::Vault {
                action: Drive::List,
            })
            | Some(Cmd::Log)
            | Some(Cmd::Settings {
                action: None | Some(Setting::Get),
            }) => {
                if o.yes || o.dry_run || stored.is_some() || o.permanently {
                    return Err(Fault::Invalid);
                }
                let (id, data) = match &o.command {
                    Some(Cmd::Log) => ("log", json!({"history":history(&home)?.history})),
                    Some(Cmd::Settings { .. }) => ("settings.get", settings(&home)?),
                    _ => ("vault.list", drive_history(&home, history(&home)?)?),
                };
                return Ok((0, success(id, data, &[])));
            }
            Some(Cmd::Vault {
                action:
                    Drive::Forget { id }
                    | Drive::Trash { id }
                    | Drive::Purge { id, .. }
                    | Drive::Restore { id }
                    | Drive::Rename { id, .. },
            }) => {
                let c = history(&home)?;
                vault = Some(PathBuf::from(&c.drives.get(id).ok_or(Fault::Missing)?.path));
            }
            Some(Cmd::Vault {
                action: Drive::Create { .. },
            }) => {}
            _ => {
                let exe = std::env::current_exe().map_err(|_| Fault::Storage)?;
                match select_vault(&home, &exe, matches!(o.command, Some(Cmd::List { .. })))? {
                    VaultChoice::Known(path) => vault = Some(path),
                    VaultChoice::Ambiguous(ids) if !interactive || stored.is_some() => {
                        return Ok((
                            4,
                            json!({"schema":1,"action":"vault.select","ok":false,"warnings":[],"error":{
                            "code":"VAULT_AMBIGUOUS","message":t("multiple-vaults"),"safe":t("safe"),"vault_ids":ids,"next":["rlq vault list"]}}),
                        ));
                    }
                    VaultChoice::Ambiguous(ids) => vault = Some(pick_vault(&o, &ids)?),
                    VaultChoice::None => {}
                }
            }
        }
    }
    if vault.is_none() && interactive && stored.is_none() {
        vault = Some(line("choose-path")?.into());
    }
    let vault = vault.ok_or(Fault::Invalid)?;
    let offline = matches!(
        &o.command,
        Some(
            Cmd::Check { drill: true, .. }
                | Cmd::Add {
                    for_model: Some(_),
                    ..
                }
        )
    ) || offline_mode(o.offline);
    let mut cx = Context::new(home, vault.clone(), offline)?;
    if let Some(path) = o.kit {
        cx.select_kit(path, o.kit_key.ok_or(Fault::Invalid)?)?;
    }
    macro_rules! look {
        ($id:literal,$data:expr) => {{
            *action = $id;
            if o.yes || o.dry_run || stored.is_some() {
                return Err(Fault::Invalid);
            }
            return Ok((0, success($id, $data, &[])));
        }};
    }
    let annotations = || Context::new(home_path()?, vault.clone(), true);
    let mut resume_check = None;
    let input = match o.command {
        Some(Cmd::ClearHistory { .. } | Cmd::VerifyPrograms { .. } | Cmd::Reports { .. }) => {
            return Err(Fault::Invalid);
        }
        Some(Cmd::Library {
            action: Library::Wish { repo, replacement },
        }) => Input::UpdateWish { repo, replacement },
        cmd @ Some(
            Cmd::Vault {
                action: Drive::Rename { .. },
            }
            | Cmd::Rename { .. }
            | Cmd::Library { .. },
        ) => {
            let profile = annotations()?;
            let current = profile.organizer()?;
            let revision = current
                .get("revision")
                .and_then(Value::as_str)
                .ok_or(Fault::Damage)?;
            let content = |model: &str| -> Result<String> {
                let models = profile.list()?;
                let id = select_model(&models, model)?;
                Ok(models
                    .into_iter()
                    .find(|m| m.id == id && m.confirmed)
                    .ok_or(Fault::Missing)?
                    .content_id)
            };
            *action = "library.edit";
            let edit = match cmd {
                Some(Cmd::Vault {
                    action: Drive::Rename { id, name },
                }) => Organization::LabelVault { vault: id, name },
                Some(Cmd::Rename { model, name }) => Organization::LabelModel {
                    content: content(&model)?,
                    name,
                },
                Some(Cmd::Library { action: choice }) => match choice {
                    Library::Wish { .. } => return Err(Fault::Invalid),
                    Library::List => look!("library.list", current),
                    Library::Create { name } => Organization::Create {
                        name,
                        content: None,
                    },
                    Library::Rename { name, new_name } => Organization::Rename { name, new_name },
                    Library::Delete { name } => Organization::Delete { name },
                    Library::Favorite { model } => Organization::Favorite {
                        content: content(&model)?,
                    },
                    Library::Membership { name, model } => Organization::Membership {
                        name,
                        content: content(&model)?,
                    },
                },
                _ => return Err(Fault::Invalid),
            };
            Input::Organize {
                revision: revision.into(),
                edit,
            }
        }
        #[cfg(feature = "mcp")]
        Some(Cmd::Mcp {
            install: Some(client),
            level,
            allow_inventory,
            ..
        }) => {
            *action = "mcp.install";
            if level != "look" {
                return Err(Fault::Restricted);
            }
            let client = Client::parse(&client)?;
            let registration = client.registration(allow_inventory);
            Input::InstallClient { registration }
        }
        #[cfg(feature = "mcp")]
        Some(
            Cmd::Mcp { .. }
            | Cmd::Client { .. }
            | Cmd::Usage
            | Cmd::Jobs { .. }
            | Cmd::Approvals { .. }
            | Cmd::Job { .. }
            | Cmd::Approve { .. }
            | Cmd::Decline { .. },
        ) => {
            return Err(Fault::Restricted);
        }
        Some(Cmd::Pack {
            action: PackCommand::Export { file },
        }) => Input::PackExport { to: file },
        Some(Cmd::Pack {
            action: PackCommand::Save { file, index },
        }) => pack_input(&file, index)?,
        Some(Cmd::Compare {
            file,
            models,
            repeat,
            blind,
            runtime_key,
            engine_version,
            #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
            judge,
        }) => {
            *action = "compare";
            #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
            if judge.is_some() {
                return Err(Fault::Invalid);
            }
            if stored.is_some() || o.yes && o.dry_run {
                return Err(Fault::Invalid);
            }
            let view = cx.comparison_preview(
                &file,
                &models,
                repeat,
                blind,
                runtime_key.as_deref().zip(engine_version.as_deref()),
            )?;
            if o.dry_run {
                return Ok((0, success("compare", view, &[])));
            }
            return Ok(comparison_unavailable());
        }
        Some(Cmd::Ask {
            prompt,
            evaluation_from,
            verify_key,
            evaluation_sha256,
            runtime_key,
            engine_version,
            provider,
            local_model,
            disclose_to,
            allow_inventory,
            allow_models,
            allow_drives,
            cached_save_only,
            allow_log,
            add_from,
            copy_to,
            allow_job,
            cached_save,
        }) => {
            *action = "ask";
            if stored.is_some() || o.yes {
                return Err(Fault::Invalid);
            }
            if (allow_models || allow_drives || cached_save_only.is_some())
                && !matches!(provider.as_deref(), Some("ollama" | "lmstudio"))
            {
                return Err(Fault::Invalid);
            }
            let mut view = ask_status(&prompt, provider.as_deref())?;
            if evaluation_from.is_some()
                && (!o.dry_run || provider.as_deref().unwrap_or("vault") != "vault")
            {
                return Err(Fault::Invalid);
            }
            if let (Some(model), Some(target)) = (local_model, disclose_to) {
                #[cfg(feature = "https")]
                {
                    let provider = provider.as_deref().ok_or(Fault::Invalid)?;
                    let consent = if o.dry_run {
                        AskConsent::Preview
                    } else if from_menu {
                        AskConsent::Review(&review_ask)
                    } else {
                        AskConsent::ExplicitTarget
                    };
                    let result = if let Some(plan_id) = cached_save_only {
                        cx.local_ask_cached(provider, &model, &target, &plan_id, &prompt, consent)?
                    } else if allow_models || allow_drives {
                        cx.local_ask_listing(
                            provider,
                            &model,
                            &target,
                            if allow_models { "models" } else { "drives" },
                            &prompt,
                            consent,
                        )?
                    } else {
                        cx.local_ask(
                            provider,
                            &model,
                            &target,
                            AskScope {
                                inventory: allow_inventory,
                                log: allow_log,
                                job: allow_job.as_deref(),
                                cached_save: cached_save.as_deref(),
                                source: add_from.as_deref(),
                                destination: copy_to.as_deref(),
                            },
                            &prompt,
                            consent,
                        )?
                    };
                    return Ok((0, success("ask", result, &[])));
                }
                #[cfg(not(feature = "https"))]
                {
                    let _ = (
                        model,
                        target,
                        allow_inventory,
                        allow_log,
                        add_from,
                        copy_to,
                        allow_job,
                        cached_save,
                    );
                    return Err(Fault::Unsupported);
                }
            }
            if let Some(external @ ("claude" | "codex")) = provider.as_deref() {
                #[cfg(feature = "https")]
                if o.dry_run {
                    view = cx.external_preview(
                        external,
                        &prompt,
                        AskScope {
                            inventory: allow_inventory,
                            log: allow_log,
                            job: allow_job.as_deref(),
                            cached_save: cached_save.as_deref(),
                            source: add_from.as_deref(),
                            destination: copy_to.as_deref(),
                        },
                    )?;
                }
                #[cfg(not(feature = "https"))]
                {
                    let _ = external;
                    if allow_inventory {
                        return Err(Fault::Unsupported);
                    }
                }
            } else if allow_inventory {
                return Err(Fault::Invalid);
            }
            if o.dry_run && provider.as_deref().unwrap_or("vault") == "vault" {
                let helper = if let Some(dir) = evaluation_from {
                    cx.reviewed_helper(
                        &dir,
                        verify_key.as_deref().ok_or(Fault::Invalid)?,
                        evaluation_sha256.as_deref().ok_or(Fault::Invalid)?,
                        runtime_key.as_deref().zip(engine_version.as_deref()),
                    )?
                } else {
                    cx.helper_preview()?
                };
                view.as_object_mut()
                    .ok_or(Fault::Invalid)?
                    .insert("helper".into(), helper);
            }
            if o.dry_run {
                return Ok((0, success("ask", view, &[])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"ask","ok":false,"error":{"code":"HELPER_UNAVAILABLE","message":t("ask-unavailable"),"safe":t("safe"),"next":["rlq engines list"]},"warnings":[]}),
            ));
        }
        Some(Cmd::Serve {
            model,
            client,
            port,
            context,
            ..
        }) => {
            *action = "serve";
            if stored.is_some() || o.yes && o.dry_run {
                return Err(Fault::Invalid);
            }
            let report = cx.serve_preview(&model, Client::parse(&client)?, port, context)?;
            if o.dry_run {
                return Ok((0, success("serve", report, &[])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"serve","ok":false,"error":{"code":"SERVING_UNAVAILABLE","message":t("serve-preview"),"inspection":report,"safe":t("safe"),"next":["rlq engines list"]},"warnings":[]}),
            ));
        }
        Some(Cmd::Shrink {
            model,
            on,
            context,
            check_output,
            check_imatrix,
            size_with_matrix,
            convert_with_matrix,
            manifest_sha256,
            model_sha256,
            imatrix_sha256,
            check_derived,
            convert_kit,
            quantizer,
            target,
            verify_key,
        }) => {
            if let Some(folder) = convert_with_matrix.as_ref().or(size_with_matrix.as_ref()) {
                let selection = SizingSelection {
                    model: &model,
                    folder,
                    on: on.as_deref(),
                    context,
                    kit: KitSelection {
                        release: quantizer.as_deref().ok_or(Fault::Invalid)?,
                        target: target.as_deref().ok_or(Fault::Invalid)?,
                        key: verify_key.as_deref().ok_or(Fault::Invalid)?,
                    },
                    manifest: manifest_sha256.as_deref().ok_or(Fault::Invalid)?,
                    model_sha256: model_sha256.as_deref().ok_or(Fault::Invalid)?,
                    imatrix_sha256: imatrix_sha256.as_deref().ok_or(Fault::Invalid)?,
                };
                if convert_with_matrix.is_some() {
                    let review = cx.review_conversion(selection)?;
                    let plan = review.plan();
                    let data = json!(plan);
                    if o.dry_run {
                        return Ok((0, success("shrink.convert", data, &[])));
                    }
                    emit(true, &conversion_text(&data))?;
                    if plan.status != "ready" || plan.sizing.status != "ready" {
                        return Err(Fault::Restricted);
                    }
                    #[cfg(not(feature = "https"))]
                    return Err(Fault::Unsupported);
                    #[cfg(feature = "https")]
                    {
                        let answer = conversion_consent(&plan.hash, exact_line)?;
                        install_interrupt()?;
                        let stop = transfer_cancellation();
                        let receipt = review.approve(&answer, &|| {
                            !stop.load(std::sync::atomic::Ordering::Acquire)
                        })?;
                        return Ok((0, success("shrink.convert", json!(receipt), &[])));
                    }
                }
                let review = cx.review_sizing(selection)?;
                let plan = review.plan();
                let data = json!(plan);
                if o.dry_run {
                    return Ok((0, success("shrink.sizing", data, &[])));
                }
                emit(true, &sizing_text(&data))?;
                if plan.status != "ready" {
                    return Err(Fault::Restricted);
                }
                #[cfg(not(feature = "https"))]
                return Err(Fault::Unsupported);
                #[cfg(feature = "https")]
                {
                    let answer = exact_line("sizing-type")?;
                    if answer.is_empty() || answer != plan.id {
                        return Err(Fault::Cancelled);
                    }
                    install_interrupt()?;
                    let stop = transfer_cancellation();
                    let receipt = review
                        .approve(&answer, || stop.load(std::sync::atomic::Ordering::Acquire))?;
                    return Ok((0, success("shrink.sizing", json!(receipt), &[])));
                }
            }
            *action = "shrink";
            if stored.is_some() || o.yes && o.dry_run {
                return Err(Fault::Invalid);
            }
            if let Some(folder) = check_imatrix {
                if !o.dry_run {
                    return Err(Fault::Invalid);
                }
                let expected = match (model_sha256.as_deref(), imatrix_sha256.as_deref()) {
                    (None, None) => None,
                    (Some(weights), Some(matrix)) => Some((weights, matrix)),
                    _ => return Err(Fault::Invalid),
                };
                let report = cx.shrink_matrix(&model, on.as_deref(), context, &folder, expected)?;
                return Ok((0, success("shrink", json!(report), &[])));
            }
            if (check_output.is_some() || check_derived.is_some()) && !o.dry_run {
                return Err(Fault::Invalid);
            }
            let kit = match (
                convert_kit.as_deref(),
                quantizer.as_deref(),
                target.as_deref(),
                verify_key.as_deref(),
            ) {
                (None, None, None, None) => None,
                (Some(release), None, Some(target), Some(key)) if o.dry_run => Some(
                    rlq_actions::ShrinkTool::Conversion(rlq_actions::KitSelection {
                        release,
                        target,
                        key,
                    }),
                ),
                (None, Some(release), Some(target), Some(key)) if o.dry_run => Some(
                    rlq_actions::ShrinkTool::Quantizer(rlq_actions::KitSelection {
                        release,
                        target,
                        key,
                    }),
                ),
                _ => return Err(Fault::Invalid),
            };
            let report = json!(
                cx.shrink_candidate(
                    &model,
                    on.as_deref(),
                    context,
                    check_output
                        .as_deref()
                        .map(rlq_actions::ShrinkCandidate::Folder)
                        .or_else(|| check_derived
                            .as_deref()
                            .map(rlq_actions::ShrinkCandidate::Derived)),
                    kit
                )?
            );
            if o.dry_run {
                return Ok((0, success("shrink", report, &[])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"shrink","ok":false,"error":{"code":"SHRINK_UNAVAILABLE","message":text(&report),"safe":t("safe"),"next":["rlq fit"]},"warnings":[]}),
            ));
        }
        Some(Cmd::Open) => {
            *action = "open";
            if stored.is_some() || o.yes {
                return Err(Fault::Invalid);
            }
            let report = json!(cx.fit(None, None, None)?);
            if o.dry_run {
                return Ok((0, success("open", report, &[t("open-unavailable")])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"open","ok":false,"error":{"code":"NO_VERIFIED_RUNTIME","message":t("open-unavailable"),"inspection":report,"safe":t("safe"),"next":["rlq engines list"]},"warnings":alerts(&cx)}),
            ));
        }
        Some(Cmd::OllamaAsk {
            question,
            provider_item,
            find_copy,
        }) => {
            let Some(item) = ollama_item(
                &cx,
                &question.model,
                &question.provider_folder,
                provider_item,
                find_copy,
            )?
            else {
                return Ok(unresolved_copy(action));
            };
            return question.run(&cx, Some(&item), o.dry_run);
        }
        Some(Cmd::LmstudioAsk(question)) => return question.run(&cx, None, o.dry_run),
        Some(Cmd::OllamaMemory {
            operation,
            model,
            provider_folder,
            provider_item,
            find_copy,
            context,
        }) => {
            let Some(provider_item) =
                ollama_item(&cx, &model, &provider_folder, provider_item, find_copy)?
            else {
                return Ok(unresolved_copy(action));
            };
            if o.dry_run {
                let review = cx.provider_review(
                    &model,
                    Some(context),
                    "ollama",
                    false,
                    Some(&provider_folder),
                    Some(&provider_item),
                )?;
                let note = if operation == "load" {
                    "ollama-memory-load-preview"
                } else {
                    "ollama-memory-unload-preview"
                };
                return Ok((0, success(action, json!(review), &[t(note)])));
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64", feature = "https")))]
            return Err(Fault::Unsupported);
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            {
                let result = cx.ollama_memory(
                    &model,
                    context,
                    (&provider_folder, &provider_item),
                    &operation,
                    |tag, digest, address| {
                        emit(
                            true,
                            &t(if operation == "load" {
                                "ollama-memory-load"
                            } else {
                                "ollama-memory-unload"
                            }),
                        )?;
                        ollama_details(&model, tag, digest, context, address)?;
                        emit(true, &t("ollama-memory-disclosure"))?;
                        let phrase = format!("{} {address}", operation.to_ascii_uppercase());
                        emit(true, &safe(&phrase))?;
                        if exact_line("ollama-memory-type")? != phrase {
                            return Err(Fault::Cancelled);
                        }
                        install_interrupt()
                    },
                )?;
                return Ok((0, success(action, result, &[])));
            }
        }
        Some(Cmd::ImportOllama {
            model,
            provider_folder,
            context,
        }) => {
            if o.yes && stored.is_none() {
                return Err(Fault::Invalid);
            }
            cx.select_ollama_at(&model, provider_folder, context)?
        }
        Some(Cmd::Run {
            model,
            chat: _,
            diagnostic: _,
            verify_key,
            engine_version,
            engine,
            context,
            no_history,
            browser,
            connected_drive,
            provider_folder,
            mut provider_item,
            find_copy,
            check_loaded,
        }) => {
            *action = "run";
            if browser
                && (engine.as_deref() != Some("ollama")
                    || !cfg!(all(
                        target_os = "macos",
                        target_arch = "aarch64",
                        feature = "https"
                    )))
            {
                return Err(Fault::Unsupported);
            }
            if stored.is_some() || (o.yes && o.dry_run) {
                return Err(Fault::Invalid);
            }
            if find_copy {
                if engine.as_deref() != Some("ollama")
                    || !canonical_id(&model)
                    || provider_item.is_some()
                    || o.yes
                    || o.permanently
                {
                    return Err(Fault::Invalid);
                }
                provider_item = cx.unique_ollama_receipt(
                    &model,
                    provider_folder.as_deref().ok_or(Fault::Invalid)?,
                )?;
                if provider_item.is_none() {
                    return Ok(unresolved_copy(action));
                }
            }
            if check_loaded && engine.as_deref() == Some("ollama") {
                let context = context.ok_or(Fault::Invalid)?;
                let folder = provider_folder.as_deref().ok_or(Fault::Invalid)?;
                let item = provider_item.as_deref().ok_or(Fault::Invalid)?;
                if o.dry_run {
                    let review = cx.provider_review(
                        &model,
                        Some(context),
                        "ollama",
                        false,
                        Some(folder),
                        Some(item),
                    )?;
                    return Ok((
                        0,
                        success("run", json!(review), &[t("ollama-inventory-preview")]),
                    ));
                }
                #[cfg(not(all(
                    target_os = "macos",
                    target_arch = "aarch64",
                    feature = "https"
                )))]
                return Err(Fault::Unsupported);
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                {
                    let observed = cx.ollama_inventory(
                        &model,
                        context,
                        (folder, item),
                        |tag, digest, address| {
                            emit(true, &t("ollama-inventory-review"))?;
                            ollama_details(&model, tag, digest, context, address)?;
                            let phrase = format!("CHECK {address}");
                            emit(true, &safe(&phrase))?;
                            if exact_line("ollama-memory-type")? != phrase {
                                return Err(Fault::Cancelled);
                            }
                            install_interrupt()
                        },
                    )?;
                    return Ok((
                        0,
                        success("run", json!(inventory_result(context, observed)), &[]),
                    ));
                }
            }
            if check_loaded {
                if engine.as_deref() != Some("lmstudio") {
                    return Err(Fault::Invalid);
                }
                if !o.dry_run {
                    #[cfg(not(feature = "https"))]
                    return Err(Fault::Unsupported);
                    #[cfg(feature = "https")]
                    {
                        if !interactive || !io::stdout().is_terminal() || o.yes {
                            return Err(Fault::Restricted);
                        }
                        let folder = provider_folder.as_deref().ok_or(Fault::Invalid)?;
                        let mut hint = None;
                        let mut review = cx
                            .lmstudio_loaded_review_with_hint(
                                &model,
                                context,
                                folder,
                                |id, address| {
                                    emit(true, &format!("{id}  {address}"))?;
                                    if exact_line("lmstudio-loaded-review")? != address {
                                        return Err(Fault::Cancelled);
                                    }
                                    Ok(())
                                },
                                |observed| hint = Some(observed),
                            )
                            .inspect_err(|e| {
                                if matches!(e, Fault::Unsupported) {
                                    let message = match hint {
                                        Some(tokens) => format!(
                                            "{} --context {tokens}",
                                            t("lmstudio-loaded-context")
                                        ),
                                        None => t("lmstudio-loaded-mismatch"),
                                    };
                                    let _ = emit(true, &message);
                                }
                            })?;
                        review.run.history = cx.chat_history_enabled(no_history)?;
                        return Ok((
                            0,
                            success("run", json!(review), &[t("lmstudio-loaded-result")]),
                        ));
                    }
                }
            }
            let mut report = match engine.as_deref() {
                Some(e @ ("ollama" | "lmstudio")) if verify_key.is_none() => {
                    json!(cx.provider_review(
                        &model,
                        context,
                        e,
                        connected_drive,
                        provider_folder.as_deref(),
                        provider_item.as_deref()
                    )?)
                }
                None | Some("llama.cpp")
                    if !connected_drive && provider_folder.is_none() && provider_item.is_none() =>
                {
                    if let Some(key) = verify_key {
                        json!(cx.review_stored_run(
                            &model,
                            context,
                            &key,
                            engine_version.as_deref()
                        )?)
                    } else {
                        json!(cx.run_check(&model, context)?)
                    }
                }
                _ => return Err(Fault::Invalid),
            };
            report.as_object_mut().ok_or(Fault::Invalid)?.insert(
                "history".into(),
                json!(cx.chat_history_enabled(no_history)?),
            );
            if o.dry_run {
                return Ok((0, success("run", report, &[])));
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            if interactive
                && io::stdout().is_terminal()
                && !o.yes
                && engine.as_deref() == Some("ollama")
                && engine_version.is_none()
                && let (Some(folder), Some(item)) = (provider_folder, provider_item)
                && report.pointer("/provider/weight_match") == Some(&Value::Bool(true))
            {
                let id = report
                    .get("model_id")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Invalid)?;
                let details = o.details;
                let save = cx.chat_saver(no_history, move |plan| {
                    emit(true, &presentation::render(&json!(plan), details))?;
                    if !confirmed(&line("ollama-save")?, true) {
                        return Err(Fault::Cancelled);
                    }
                    Ok(Approval::script(plan))
                })?;
                let history = save.is_some();
                fn show_link(link: &str) -> Result<()> {
                    emit(true, &t("chat-link"))?;
                    emit(true, link)
                }
                cx.ollama_chat(
                    id,
                    context,
                    (&folder, &item),
                    |tag, port| {
                        let address = format!("127.0.0.1:{port}");
                        emit(true, &format!("{id}  {tag}  {address}"))?;
                        emit(
                            true,
                            &t(if history {
                                "ollama-history"
                            } else {
                                "terminal-no-history"
                            }),
                        )?;
                        if line("ollama-chat-review")? != address {
                            return Err(Fault::Cancelled);
                        }
                        install_interrupt()
                    },
                    save,
                    if browser { Some(show_link) } else { None },
                )
                .inspect_err(|_| {
                    let _ = emit(true, &t("ollama-chat-end"));
                })?;
                return Ok((0, success("run", json!({"chat_closed":true}), &[])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"run","ok":false,"error":{"code":"RUN_UNAVAILABLE","message":text(&report),"inspection":report,"safe":t("safe"),"next":["rlq fit","rlq engines list"]},"warnings":[]}),
            ));
        }
        Some(Cmd::Fit {
            probe_nvidia: Some(sha256),
            nvidia_device: device,
            device_memory: placement,
            model,
            context,
            ..
        }) => Input::ProbeNvidia {
            sha256,
            device,
            placement,
            model,
            context,
        },
        Some(Cmd::Fit {
            device_memory: Some(_),
            device_stdin: None,
            ..
        }) => return Err(Fault::Invalid),
        Some(Cmd::Fit {
            clear_remembered: true,
            ..
        }) => Input::ClearFit,
        Some(Cmd::Fit { remember: true, .. }) => Input::RememberFit,
        Some(Cmd::Fit {
            model,
            on,
            device_stdin,
            device_memory,
            list_devices_stdin: _,
            probe_nvidia: _,
            nvidia_device: _,
            context,
            remember: false,
            clear_remembered: false,
        }) => look!(
            "fit",
            json!(if let Some(device) = device_stdin {
                if on.is_some() == device_memory.is_some() || io::stdin().is_terminal() {
                    return Err(Fault::DeviceListing);
                }
                cx.fit_listing(
                    model.as_deref(),
                    on.as_deref(),
                    context,
                    &device,
                    device_memory.as_deref(),
                    io::stdin().lock(),
                )?
            } else {
                cx.fit(model.as_deref(), on.as_deref(), context)?
            })
        ),
        Some(Cmd::Engines {
            action:
                EngineCmd::Remove {
                    version,
                    verify_key,
                    release_retention,
                },
        }) => cx.select_engine_removal(version, verify_key, release_retention)?,
        Some(Cmd::Engines {
            action:
                EngineCmd::ExportRecovery {
                    version,
                    verify_key,
                    to,
                },
        }) => cx.select_engine_export(version, verify_key, to)?,
        Some(Cmd::Engines {
            action:
                EngineCmd::Repair {
                    recovery_file,
                    recovery_sha256,
                    version,
                    verify_key,
                },
        }) => cx.select_engine_repair(version, verify_key, recovery_file, recovery_sha256)?,
        #[cfg(feature = "https")]
        Some(Cmd::Engines {
            action:
                EngineCmd::Fetch {
                    resume_from,
                    version,
                    from,
                    to,
                    verify_key,
                    target,
                    all,
                },
        }) => cx.select_engine_fetch(
            EngineRequest {
                version,
                key: verify_key,
                from: Some(from),
                target,
                all,
            },
            to,
            resume_from,
            stored.as_ref().map(|plan| &plan.input),
        )?,
        Some(Cmd::Engines {
            action:
                EngineCmd::Add {
                    version,
                    release,
                    from,
                    verify_key,
                    target,
                    all,
                },
        }) => match (version.as_str(), release) {
            ("convert-kit", Some(tag)) if !all => {
                cx.select_conversion(tag, target.ok_or(Fault::Invalid)?, from, verify_key)?
            }
            (_, None) => cx.select_engine_add(version, from, verify_key, target, all)?,
            _ => return Err(Fault::Invalid),
        },
        Some(Cmd::Engines {
            action:
                EngineCmd::Cache {
                    version,
                    target,
                    verify_key,
                },
        }) => cx.select_engine_cache(version, target, verify_key, false, false)?,
        Some(Cmd::Engines {
            action:
                EngineCmd::ClearCache {
                    finish_removal,
                    version,
                    target,
                    verify_key,
                },
        }) => cx.select_engine_cache(version, target, verify_key, true, finish_removal)?,
        Some(Cmd::Engines {
            action: EngineCmd::List { check, verify_key },
        }) => look!("engines.list", cx.engines(check, verify_key.as_deref())?),
        Some(Cmd::Recovery {
            action:
                Recovery::Adopt {
                    model,
                    evidence,
                    identity_sha256,
                },
        }) => cx.select_adoption(model, evidence, identity_sha256)?,
        Some(Cmd::Recovery {
            action:
                Recovery::Export {
                    model,
                    to,
                    with_index,
                },
        }) => Input::Export {
            model,
            to,
            index: with_index,
        },
        Some(Cmd::Recovery {
            action: Recovery::DiscardRepair { job },
        }) => Input::DiscardRepair { job },
        Some(Cmd::Recovery {
            action: Recovery::DiscardTails { model },
        }) => Input::DiscardTails { model },
        Some(Cmd::Recovery {
            action: Recovery::ExportTails { model, to },
        }) => Input::ExportTails { model, to },
        Some(Cmd::Recovery {
            action: Recovery::Verify { .. },
        }) => return Err(Fault::Invalid),
        None => {
            let p = stored.as_ref().ok_or(Fault::Invalid)?;
            let install = cfg!(feature = "mcp") && matches!(p.input, Input::InstallClient { .. });
            if !install
                && !matches!(
                    p.input,
                    Input::Create { .. }
                        | Input::Check { .. }
                        | Input::Remove { .. }
                        | Input::Destroy { .. }
                        | Input::DiscardRepair { .. }
                        | Input::FinishDeletion { .. }
                        | Input::EmptyTrash { .. }
                        | Input::Undo
                        | Input::DefaultVault { .. }
                        | Input::ChatHistory { .. }
                        | Input::GatewayPort { .. }
                        | Input::GatewayIdle { .. }
                        | Input::Priority { .. }
                        | Input::PackExport { .. }
                        | Input::Family { .. }
                        | Input::PackSave { .. }
                        | Input::SourceAlerts { .. }
                        | Input::ProbeNvidia { .. }
                        | Input::RememberFit
                        | Input::ClearFit
                        | Input::Organize { .. }
                        | Input::UpdateWish { .. }
                        | Input::TrashVault { .. }
                        | Input::RestoreVault { .. }
                        | Input::PurgeVault { .. }
                        | Input::Forget { .. }
                        | Input::RestoreTrash { .. }
                        | Input::Wish { .. }
                        | Input::Sources { .. }
                        | Input::CopyGoal { .. }
                )
            {
                return Err(Fault::Invalid);
            }
            p.input.clone()
        }
        Some(Cmd::Vault { action: drive }) => match drive {
            Drive::Create { name, .. } => Input::Create {
                name: name.unwrap_or(archive_name(vault.to_str().ok_or(Fault::Invalid)?)?),
            },
            Drive::AddKit => Input::AddKit,
            Drive::RemoveKit { id, verify_key } => {
                *action = "vault.remove-kit";
                cx.select_kit_removal(id, verify_key)?
            }
            Drive::Kits { verify_key, id } => look!(
                "vault.kits",
                cx.recovery_kits(id.as_deref(), verify_key.as_deref())?
            ),
            Drive::Register { .. } => Input::Register,
            Drive::Trash { id } => Input::TrashVault { vault: id },
            Drive::Restore { id } => Input::RestoreVault { vault: id },
            Drive::Purge { id } => Input::PurgeVault { vault: id },
            Drive::Rename { .. } => return Err(Fault::Invalid),
            Drive::Forget { id } => Input::Forget { vault: id },
            Drive::List => look!("vault.list", drive_history(&home_path()?, cx.catalogue()?)?),
        },
        Some(Cmd::List {
            model,
            verify_backup: ids,
        }) if !ids.is_empty() => {
            *action = "backup.verify";
            if o.yes || o.dry_run || stored.is_some() {
                return Err(Fault::Invalid);
            }
            let report = cx.verify_backups(model.as_deref(), &ids)?;
            if report.complete() {
                return Ok((0, success("backup.verify", json!(report), &[])));
            }
            return Ok((
                6,
                json!({"schema":1,"action":"backup.verify","ok":false,"error":{"code":"CHECK_INCOMPLETE","message":t("backup-incomplete"),"safe":t("safe"),"inspection":report,"next":["rlq vault list","rlq list"]},"warnings":[]}),
            ));
        }
        Some(Cmd::List {
            model,
            verify_backup: _,
        }) => {
            *action = "list";
            let c = cx.catalogue()?;
            let (mut models, mut evidence, signer) = match cx.inventory_with_signer() {
                Err(Fault::Missing) if !vault.try_exists().map_err(|_| Fault::Storage)? => {
                    let known = c
                        .drives
                        .values()
                        .find(|r| std::path::Path::new(&r.path) == vault)
                        .ok_or(Fault::Missing)?;
                    let selected = model
                        .as_deref()
                        .map(|s| select_model(&known.models, s))
                        .transpose()?;
                    let history = known
                        .models
                        .iter()
                        .filter(|m| selected.as_ref().is_none_or(|s| s == &m.id))
                        .collect::<Vec<_>>();
                    if model.is_some() && history.is_empty() {
                        return Err(Fault::Missing);
                    }
                    look!(
                        "list",
                        json!({"offline":true,"checks":historical_checks(&home_path()?,&c,Some((&vault,model.as_deref())))?,"models":history,"remembered":c.drives,"high":c.high,"protection":[]})
                    )
                }
                value => value?,
            };
            let model_selected = model.is_some();
            if let Some(sel) = model {
                let id = select_model(&models, &sel)?;
                models.retain(|m| m.id == id);
                if models.is_empty() {
                    return Err(Fault::Missing);
                }
            }
            if model_selected {
                evidence.retain(|id, _| models.iter().any(|m| m.id == *id));
            }
            let unconfirmed_fingerprint = models.iter().any(|m| !m.confirmed).then_some(signer);
            let protection = cx.protection(&models, &c)?;
            let order = protection
                .iter()
                .enumerate()
                .map(|(i, g)| (&g.content_id, i))
                .collect::<std::collections::BTreeMap<_, _>>();
            models.sort_by_key(|m| order.get(&m.content_id).copied());
            look!(
                "list",
                json!({"model_names":annotations()?.organizer().ok().and_then(|v|v.get("model_names").cloned()),"unconfirmed_fingerprint":unconfirmed_fingerprint,"journal":cx.journal_report()?,"unfinished":cx.unfinished()?,"evidence":evidence,"models":models,"remembered":c.drives,"high":c.high,"protection":protection,"offline":false})
            )
        }
        Some(Cmd::Check {
            model,
            drill,
            test_chat,
            save_report,
            report_to,
            verify_key,
            engine_version,
            sources,
            no_repair,
            quick,
            from,
            restore_to,
        }) => {
            if test_chat
                || save_report
                || report_to.is_some()
                || (!drill && (verify_key.is_some() || engine_version.is_some()))
                || (engine_version.is_some() && verify_key.is_none())
            {
                return Err(Fault::Invalid);
            }
            if sources {
                Input::Sources {
                    targets: cx.source_targets()?,
                }
            } else {
                if drill {
                    *action = "check.drill";
                    if stored.is_some() || o.yes || o.dry_run || o.permanently {
                        return Err(Fault::Invalid);
                    }
                    let report = match verify_key {
                        Some(key) => cx.drill_with_runtime(&key, engine_version.as_deref())?,
                        None => cx.drill()?,
                    };
                    return Ok(drill_result(report, "rlq engines list"));
                }
                *action = "check";
                if model.is_none() && no_repair {
                    if quick
                        || !from.is_empty()
                        || restore_to.is_some()
                        || o.yes
                        || o.permanently
                        || o.dry_run
                        || stored.is_some()
                    {
                        return Err(Fault::Invalid);
                    }
                    return Ok(inspection_report(cx.inspect_all()?));
                }
                let model = model.ok_or(Fault::Invalid)?;
                if quick {
                    if o.yes || o.dry_run || stored.is_some() {
                        return Err(Fault::Invalid);
                    }
                    let q = cx.quick(&model)?;
                    return Ok(quick_result(q));
                }
                if let Some(to) = restore_to {
                    if no_repair {
                        return Err(Fault::Invalid);
                    }
                    Input::Copy { model, to, from }
                } else {
                    if !from.is_empty() {
                        return Err(Fault::Invalid);
                    }
                    if no_repair {
                        if o.yes || o.dry_run || stored.is_some() {
                            return Err(Fault::Invalid);
                        }
                        let scan = cx.inspect(&model)?;
                        if let Some(fault) = scan.fault() {
                            return Ok(inspection_error(json!(scan), fault));
                        }
                        look!("check", json!(scan))
                    }
                    Input::Check { model }
                }
            }
        }
        Some(Cmd::Copy { drive, model: None }) => Input::CopyAll { to: drive },
        Some(Cmd::Copy {
            drive,
            model: Some(model),
        }) => Input::Copy {
            model,
            to: drive,
            from: vec![],
        },
        Some(Cmd::Save(mut args)) => {
            resume_check = args.resume_check.take();
            if resume_check.is_some()
                && (stored.is_some()
                    || args
                        .folder
                        .as_deref()
                        .is_none_or(|f| !f.contains('/') || std::path::Path::new(f).is_absolute()))
            {
                return Err(Fault::Changed);
            }
            let SaveArgs {
                engine_version,
                verify_key,
                engine_from,
                engine_target,
                all_engines,
                resume_check: _,
                limit,
                between,
                sha256,
                alternative_for,
                variant,
                use_hf_token,
                allow_hf_token_file,
                folder,
                plan,
                uses,
                broader,
                to,
                later,
                name,
                revision,
                include,
                exclude,
            } = *args;
            let engine = match (engine_version, verify_key) {
                (Some(version), Some(key))
                    if plan.is_some() && folder.is_none() && later.is_none() =>
                {
                    Some(EngineRequest {
                        version,
                        key,
                        from: engine_from,
                        target: engine_target,
                        all: all_engines,
                    })
                }
                (None, None)
                    if engine_from.is_none() && engine_target.is_none() && !all_engines =>
                {
                    None
                }
                _ => return Err(Fault::Invalid),
            };
            if let Some(repo) = later {
                if revision != "main" {
                    return Err(Fault::Invalid);
                }
                Input::Wish { repo }
            } else {
                if let Some(size) = plan {
                    if revision != "main" {
                        return Err(Fault::Invalid);
                    }
                    look!(
                        "save.plan",
                        json!(cx.space_plan_for(
                            &size,
                            &uses.ok_or(Fault::Invalid)?,
                            broader,
                            to.as_deref(),
                            engine
                        )?)
                    )
                }
                let folder = folder.ok_or(Fault::Invalid)?;
                if (limit.is_some() || between.is_some())
                    && (!folder.contains('/') || std::path::Path::new(&folder).is_absolute())
                {
                    return Err(Fault::Invalid);
                }
                if folder.contains("://") {
                    if use_hf_token
                        || allow_hf_token_file
                        || variant.is_some()
                        || !exclude.is_empty()
                    {
                        return Err(Fault::Invalid);
                    }
                    let alternative = match (alternative_for, include.as_slice()) {
                        (Some(repo), [path]) if sha256.is_some() => Some(Alternative {
                            repo,
                            revision,
                            path: path.clone(),
                        }),
                        (None, []) if revision == "main" => None,
                        _ => return Err(Fault::Invalid),
                    };
                    cx.web_input(folder, name, sha256, alternative, limit, between)?
                } else if sha256.is_some() || alternative_for.is_some() {
                    return Err(Fault::Invalid);
                } else if !std::path::Path::new(&folder).is_absolute() {
                    if offline {
                        return Err(Fault::Offline);
                    }
                    if !folder.contains('/') {
                        if use_hf_token
                            || allow_hf_token_file
                            || name.is_some()
                            || revision != "main"
                            || !include.is_empty()
                            || !exclude.is_empty()
                        {
                            return Err(Fault::Invalid);
                        }
                        Input::Family {
                            alias: folder.to_ascii_lowercase(),
                            variant: variant.ok_or(Fault::Invalid)?,
                        }
                    } else {
                        Input::Hub {
                            limit,
                            between,
                            expected: vec![],
                            variant,
                            use_hf_token,
                            cached_token: select_cached_token(allow_hf_token_file),
                            name: name.unwrap_or(archive_name(&folder)?),
                            repo: folder,
                            revision,
                            include,
                            exclude,
                        }
                    }
                } else {
                    if variant.is_some()
                        || use_hf_token
                        || revision != "main"
                        || !include.is_empty()
                        || !exclude.is_empty()
                    {
                        return Err(Fault::Invalid);
                    }
                    Input::Add {
                        name: name.unwrap_or(archive_name(&folder)?),
                        source: folder,
                        kind: "folder".into(),
                        item: None,
                    }
                }
            }
        }
        Some(Cmd::Add {
            folder,
            name,
            source,
            item,
            discover,
            for_model,
        }) => {
            if let Some(model) = for_model {
                *action = "add.discover";
                if !discover
                    || source.as_deref() != Some("ollama")
                    || name.is_some()
                    || item.is_some()
                    || o.yes
                    || o.dry_run
                    || stored.is_some()
                {
                    return Err(Fault::Invalid);
                }
                let data = cx.possible_ollama_copies(&model, folder.as_deref())?;
                return Ok((0, success(action, data, &[t("possible-ollama-copies")])));
            }
            let folder = folder.ok_or(Fault::Invalid)?;
            let source = source.unwrap_or_else(|| "folder".into());
            if source == "folder-chat" && item.is_some() {
                return Err(Fault::Invalid);
            }
            if discover {
                look!(
                    "add.discover",
                    json!({"files":cx.discover(&folder,&source,item.as_deref())?})
                )
            }
            Input::Add {
                name: name.unwrap_or(archive_name(&folder)?),
                source: folder,
                kind: source,
                item,
            }
        }
        Some(Cmd::Remove { model, now: true }) => Input::Destroy { model },
        Some(Cmd::Remove { model, now: false }) => Input::Remove { model },
        Some(Cmd::Trash { action, model }) if action == "restore" => Input::RestoreTrash {
            model: model.ok_or(Fault::Invalid)?,
        },
        Some(Cmd::Undo) => Input::Undo,
        Some(Cmd::Log) => look!("log", json!({"history":cx.catalogue()?.history})),
        Some(Cmd::Trash { action, model }) if action == "finish" => Input::FinishDeletion {
            model: model.ok_or(Fault::Invalid)?,
        },
        Some(Cmd::Trash { action, model }) if action == "empty" => Input::EmptyTrash { model },
        Some(Cmd::Trash { model: Some(_), .. }) => return Err(Fault::Invalid),
        Some(Cmd::Trash { .. }) => {
            let catalogue = cx.catalogue()?;
            let interrupted = catalogue
                .interrupted_deletions()
                .into_iter()
                .map(|(vault, model)| json!({"vault":vault,"model":model}))
                .collect::<Vec<_>>();
            look!(
                "trash.list",
                json!({"trash":catalogue.trash,"interrupted_deletions":interrupted})
            )
        }
        Some(Cmd::Settings {
            action:
                Some(Setting::Set {
                    field,
                    model,
                    value,
                }),
        }) => match (field.as_str(), value.as_deref()) {
            ("source-alerts", None) => Input::SourceAlerts {
                targets: match model.as_str() {
                    "on" => Some(cx.source_targets()?),
                    "off" => None,
                    _ => return Err(Fault::Invalid),
                },
            },
            ("default-vault", None) => cx.default_input(&model)?,
            ("history", None) => Input::ChatHistory {
                enabled: match model.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    "default" => None,
                    _ => return Err(Fault::Invalid),
                },
            },
            ("port", None) => Context::port_input(&model)?,
            ("idle-minutes", None) => Context::idle_input(&model)?,
            ("priority", Some(value @ ("high" | "normal"))) => Input::Priority {
                model,
                high: value == "high",
            },
            ("copies", Some("default")) => Input::CopyGoal {
                model,
                copies: None,
            },
            ("copies", Some(n)) => Input::CopyGoal {
                model,
                copies: Some(n.parse().map_err(|_| Fault::Invalid)?),
            },
            _ => return Err(Fault::Invalid),
        },
        Some(Cmd::Settings { .. }) => look!("settings.get", cx.settings()?),
    };
    *action = input.id();
    let p = match stored {
        Some(p) => p,
        None if resume_check.is_some() => cx.retry_plan(
            input.clone(),
            resume_check.as_deref().ok_or(Fault::Invalid)?,
        )?,
        None => match cx.plan(input.clone()) {
            Err(Fault::Invalid) if matches!(&input, Input::Add { kind, .. } if kind == "folder-chat") =>
            {
                let (code, mut value) = error(action, Fault::Invalid);
                let detail = value
                    .get_mut("error")
                    .and_then(Value::as_object_mut)
                    .ok_or(Fault::Invalid)?;
                detail.insert("message".into(), json!(t("folder-chat-rejected")));
                return Ok((code, value));
            }
            result => result?,
        },
    };
    if (matches!(input, Input::ImportOllama { .. })
        || matches!(p.input, Input::ImportOllama { .. }))
        && p.input != input
    {
        return Err(Fault::Changed);
    }
    if (matches!(input, Input::RemoveKit { .. }) || matches!(p.input, Input::RemoveKit { .. }))
        && (p.input != input || !p.permanent)
    {
        return Err(Fault::Changed);
    }
    if o.permanently && !p.permanent {
        return Err(Fault::Invalid);
    }
    let menu_rescue = from_menu && matches!(&input, Input::Copy {from, ..} if !from.is_empty());
    if menu_rescue && p.backup.as_ref().is_none_or(|b| b.mode != CopyMode::Create) {
        emit(true, &t("rescue-existing"))?;
        return Err(Fault::Cancelled);
    }
    let mut warnings = match &input {
        Input::RemoveKit { .. } => presentation::kit_removal_warnings(&p),
        Input::RemoveEngine {
            release_retention, ..
        } => {
            let mut warnings = vec![t("engine-remove-risk")];
            if *release_retention {
                warnings.push(t("engine-release-risk"));
            }
            warnings
        }
        Input::ExportEngineRecovery { .. } => vec![t("engine-export-risk")],
        Input::RepairEngine {
            recovery_sha256: Some(_),
            ..
        } => vec![t("engine-external-risk"), t("engine-repair-risk")],
        Input::RepairEngine { .. } => vec![t("engine-repair-risk")],
        Input::FetchEngine { .. } => vec![t("engine-fetch-risk")],
        Input::AddConversion { .. } => vec![t("conversion-risk")],
        Input::AddEngine {
            missing_digests,
            reuse_staged,
            ..
        } => {
            let mut warnings = vec![t("engine-add-risk")];
            if *reuse_staged {
                warnings.push(t("engine-reuse"));
            }
            if !missing_digests.is_empty() {
                warnings.push(t("engines-no-digest"));
            }
            warnings
        }
        Input::ImportOllama { .. } => vec![t("ollama-import-risk")],
        Input::CacheEngine {
            finish_removal: true,
            ..
        } => vec![t("engine-finish-risk")],
        Input::CacheEngine { clear: true, .. } => vec![t("engine-clear-risk")],
        Input::CacheEngine { .. } => vec![t("engine-cache-risk")],
        Input::InstallClient { registration } => vec![
            t("client-access"),
            t(if registration.inventory {
                "client-inventory"
            } else {
                "client-empty"
            }),
        ],
        Input::SourceAlerts { targets: Some(_) } => vec![t("sources-warning")],
        Input::Sources { .. } => vec![t("sources-warning")],
        Input::FinishDeletion { .. } if p.clears_deletion_hint() => vec![t("model-cleanup-absent")],
        Input::FinishDeletion { .. } | Input::Destroy { .. } | Input::EmptyTrash { .. } => {
            vec![t("permanent-risk")]
        }
        Input::Undo if matches!(p.inverse, Some(Inverse::Added { .. })) => vec![t("risk")],
        Input::PurgeVault { .. } if p.destination == "RELIQUARY_HOME/drives.json" => {
            vec![t("vault-removed")]
        }
        Input::TrashVault { .. } | Input::PurgeVault { .. } => vec![t(if p.permanent {
            "vault-risk"
        } else {
            "vault-move-risk"
        })],
        Input::Remove { .. } => vec![t("risk")],
        Input::CopyAll { .. } => {
            let mut warnings = vec![t("independence"), t("copy-all")];
            if p.batch.iter().any(|e| e.backup.generation_copy.is_some()) {
                warnings.push(t("copy-generation"));
            }
            if p.batch.iter().any(|e| e.backup.same_volume) {
                warnings.push(t("same-volume"));
            } else if p.batch.iter().any(|e| e.backup.shared_backing_detected) {
                warnings.push(t("shared-backing"));
            }
            warnings
        }
        Input::Copy { .. } => {
            let mut w = vec![t("independence")];
            if let Some(b) = &p.backup {
                if b.generation_copy.is_some() {
                    w.push(t("copy-generation"));
                }
                if b.same_volume {
                    w.push(t("same-volume"));
                } else if b.shared_backing_detected {
                    w.push(t("shared-backing"));
                }
                w.push(t(match b.mode {
                    CopyMode::Repair => "refresh-copy",
                    CopyMode::Reconcile => "reconcile-copy",
                    CopyMode::Verified => "verified-copy",
                    CopyMode::Create => "new-copy",
                }));
            }
            w
        }
        Input::Web {
            alternative: Some(_),
            ..
        } => vec![t("alternative-risk")],
        Input::Web { sha256, .. } => vec![t(if sha256.is_some() {
            "web-reference"
        } else {
            "web-unknown"
        })],
        Input::Hub {
            cached_token: true, ..
        } => vec![t("remote"), t("cached-token")],
        Input::Hub {
            use_hf_token: true, ..
        } => vec![t("remote"), t("token")],
        Input::Family { .. } | Input::PackSave { .. } => vec![t("remote"), t("pack-partial")],
        Input::Hub { .. } => vec![t("remote")],
        Input::Adopt { .. } => vec![t("adoption-risk")],
        Input::DiscardRepair { .. } => vec![t("repair-discard-risk")],
        Input::DiscardTails { .. } => vec![t("tail-discard-risk")],
        Input::ExportTails { .. } => vec![t("tail-risk")],
        Input::Export { .. } => vec![
            t("evidence-custody"),
            t(match p.evidence_storage {
                Some(EvidenceStorage::SameVolume) => "evidence-same-volume",
                Some(EvidenceStorage::SharedBacking) => "shared-backing",
                _ => "independence",
            }),
        ],
        Input::Add { kind, .. } if kind == "folder-chat" => {
            vec![t("unknown"), t("folder-chat-unverified")]
        }
        Input::Add { .. } => vec![t("unknown")],
        _ => vec![],
    };
    if matches!(
        input,
        Input::AddKit | Input::Create { .. } | Input::Copy { .. } | Input::CopyAll { .. }
    ) {
        warnings.push(t(if p.kit.is_some() {
            "kit-trust"
        } else {
            "kit-offer"
        }));
    }
    if matches!(input, Input::RepairEngine { .. }) && p.engine_damage.iter().any(|d| !d.repairable)
    {
        return Ok((
            6,
            json!({"schema":1,"action":action,"ok":false,"error":{"code":"DAMAGED","message":t("engine-repair-blocked"),"safe":t("safe"),"inspection":p.engine_damage,"next":["rlq engines list"]},"warnings":warnings}),
        ));
    }
    if o.dry_run {
        return Ok((0, success(action, json!(p), &warnings)));
    }
    let approved = if p.permanent && interactive {
        emit(true, &presentation::render(&json!(p), o.details))?;
        let typed = if matches!(input, Input::RemoveKit { .. }) {
            exact_line("type-target")?
        } else {
            line("type-target")?
        };
        if typed.is_empty() || typed != p.confirmation()? {
            return Err(Fault::Cancelled);
        }
        true
    } else if p.permanent {
        o.yes
            && o.permanently
            && (!matches!(p.input, Input::PurgeVault { .. } | Input::RemoveKit { .. })
                || o.confirm_id.as_deref() == Some(p.confirmation()?))
    } else if o.yes {
        true
    } else if interactive {
        for w in &warnings {
            emit(true, w)?;
        }
        emit(true, &presentation::render(&json!(p), o.details))?;
        let active = matches!(
            input,
            Input::TrashVault { .. }
                | Input::Forget { .. }
                | Input::Remove { .. }
                | Input::Organize { .. }
                | Input::UpdateWish { .. }
        ) || menu_rescue
            || p.execution
            || p.disclosure
            || p.trust_change
            || p.permanent;
        let response = line(if active {
            "confirm-sensitive"
        } else {
            "confirm"
        })?;
        if !confirmed(&response, active) {
            return Err(Fault::Cancelled);
        }
        true
    } else {
        false
    };
    if !approved {
        let message = if matches!(p.input, Input::RemoveKit { .. }) {
            "kit-remove-approval"
        } else if p.permanent {
            "permanent-approval"
        } else {
            "approval"
        };
        return Ok((
            4,
            json!({"schema":1,"action":action,"ok":false,"error":{"code":"NEEDS_APPROVAL","message":t(message),"safe":t(if p.clears_deletion_hint(){"model-cleanup-absent"}else if p.permanent{"permanent-risk"}else{"approval"}),"plan":p,"next":["reliquary --help"]},"warnings":warnings}),
        ));
    }
    let grant = if p.permanent {
        Approval::permanent(&p, p.confirmation()?)?
    } else {
        Approval::script(&p)
    };
    let mut started = false;
    let mut sealed = Vec::new();
    let result = match cx.apply(&input, &p, grant, |event| {
        if event.phase == "entry-sealed"
            && let Some(item) = p.pack_items.get(sealed.len())
        {
            sealed.push(item.source_url.clone());
        }
        started = true;
        if o.json {
            let _ = emit(true, &json!(event).to_string());
        }
    }) {
        Err(fault @ (Fault::Paused | Fault::Cancelled | Fault::InsufficientSpace))
            if started && matches!(input, Input::Hub { .. } | Input::Web { .. }) =>
        {
            return Ok(resume::stopped(&cx, &p, fault));
        }
        Err(fault) if started && matches!(input, Input::ImportOllama { .. }) => {
            let (code, mut value) = error(action, fault);
            let detail = value
                .get_mut("error")
                .and_then(Value::as_object_mut)
                .ok_or(Fault::Invalid)?;
            detail.insert("safe".into(), json!(t("ollama-import-partial")));
            detail.insert(
                "ollama_tag".into(),
                json!(format!("reliquary/{}", p.plan_id)),
            );
            return Ok((code, value));
        }
        Err(fault) if !sealed.is_empty() => {
            let (code, mut value) = error(action, fault);
            let map = value.as_object_mut().ok_or(Fault::Invalid)?;
            let incomplete = sealed.len() < p.pack_items.len();
            map.insert("incomplete".into(), json!(incomplete));
            map.insert("sealed".into(), json!(sealed));
            map.insert(
                "warnings".into(),
                json!([
                    t(if incomplete {
                        "family-incomplete"
                    } else {
                        "family-record"
                    }),
                    t("evidence-offer")
                ]),
            );
            return Ok((code, value));
        }
        other => other?,
    };
    if first_use {
        emit(true, &t("storage-created"))?;
        let local_home = home_path()?;
        let created = connected_vaults(&local_home, std::slice::from_ref(&result.vault_id))?
            .pop()
            .ok_or(Fault::Changed)?;
        let mut next = Options {
            plain: o.plain,
            details: o.details,
            offline: o.offline,
            vault: Some(vault),
            ..Options::default()
        };
        if let Some(cmd) = first_save(&next)? {
            if next.vault.as_ref() != Some(&created.confirm(&local_home)?) {
                return Err(Fault::Changed);
            }
            next.command = Some(cmd);
            return dispatch(next, action);
        }
    }
    if matches!(
        input,
        Input::Add { .. }
            | Input::Web { .. }
            | Input::Hub { .. }
            | Input::Family { .. }
            | Input::PackSave { .. }
    ) {
        warnings.push(t("evidence-offer"));
        warnings.push(format!(
            "{}  {}\n{}",
            t("vault-id"),
            safe(&result.vault_id),
            t("engine-save-offer")
        ));
    }
    Ok((0, success(action, json!(result), &warnings)))
}

fn confirmed(input: &str, active: bool) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "yes" | "y")
        || (!active && input.trim().is_empty())
}

// Only the CLI owns process signals. A stalled OS operation must not turn
// the cooperative first interrupt into an unbounded wait.
#[cfg(feature = "https")]
fn install_interrupt() -> Result<()> {
    use signal_hook::{consts::SIGINT, flag, iterator::Signals};
    use std::time::Duration;
    let cancelled = transfer_cancellation();
    flag::register_conditional_shutdown(SIGINT, 130, cancelled.clone())
        .map_err(|_| Fault::Storage)?;
    flag::register(SIGINT, cancelled).map_err(|_| Fault::Storage)?;
    let mut signals = Signals::new([SIGINT]).map_err(|_| Fault::Storage)?;
    std::thread::Builder::new()
        .spawn(move || {
            if signals.forever().next().is_some() {
                std::thread::sleep(Duration::from_millis(1500));
                signal_hook::low_level::exit(130);
            }
        })
        .map_err(|_| Fault::Storage)?;
    Ok(())
}

#[cfg(test)]
mod confirmation {
    #[test]
    fn live_provider_support_is_specific_to_the_command_and_host() {
        for (os, arch, lm, ollama) in [
            ("macos", "aarch64", true, true),
            ("macos", "x86_64", false, false),
            ("linux", "aarch64", true, false),
            ("linux", "x86_64", true, false),
            ("linux", "x86", false, false),
            ("linux", "riscv64", false, false),
            ("freebsd", "x86_64", false, false),
        ] {
            for (command, supported) in [
                ("lmstudio-ask", lm),
                ("ollama-ask", ollama),
                ("ollama-memory", ollama),
                ("ollama-inventory", ollama),
                ("unknown", false),
            ] {
                assert_eq!(
                    super::terminal_provider_supported(command, os, arch, true),
                    supported
                );
                assert!(!super::terminal_provider_supported(
                    command, os, arch, false
                ));
            }
        }
    }

    #[test]
    fn hidden_question_is_one_clean_line_or_cancellation() -> super::Result<()> {
        use super::{Fault, live_question};
        let sentinel = "one line".to_owned();
        assert_eq!(
            live_question(Some(sentinel.clone()), || Err(Fault::Restricted))?,
            sentinel
        );
        assert_eq!(live_question(None, || Ok(sentinel.clone()))?, sentinel);
        for empty in ["", "   "] {
            assert_eq!(
                live_question(None, || Ok(empty.into())),
                Err(Fault::Cancelled)
            );
        }
        for bad in [
            "two\nlines".to_owned(),
            "a\u{202e}b".to_owned(),
            "a".repeat(2001),
        ] {
            assert_eq!(live_question(None, || Ok(bad)), Err(Fault::Invalid));
        }
        assert_eq!(
            live_question(None, || Ok("日".repeat(2000)))?
                .chars()
                .count(),
            2000
        );
        Ok(())
    }

    #[test]
    fn provider_ask_requires_a_live_owner_before_opening_the_vault() -> super::Result<()> {
        use super::{Fault, Options, Parser, dispatch};
        let model = "0193a000-1111-7000-8000-1111ccdd1234";
        for command in ["ollama-ask", "lmstudio-ask"] {
            let parse = |model: &str, prompt: Option<&str>, flags: &[&str]| {
                Options::try_parse_from(
                    ["rlq"]
                        .into_iter()
                        .chain(flags.iter().copied())
                        .chain([command, model])
                        .chain(prompt)
                        .chain(["--context", "512", "--provider-folder", "folder"])
                        .chain((command == "ollama-ask").then_some("--find-copy")),
                )
                .map_err(|_| Fault::Invalid)
            };
            for prompt in [None, Some("question")] {
                parse(model, prompt, &["--offline", "--json", "--dry-run"])?;
                for (flags, expected) in [
                    (&["--yes"][..], Fault::Invalid),
                    (&["--apply-plan", "-", "--yes"][..], Fault::Invalid),
                    (&["--permanently"][..], Fault::Invalid),
                    (&["--json"][..], Fault::Restricted),
                    (&["--offline"][..], Fault::Offline),
                ] {
                    let mut action = "";
                    assert_eq!(
                        dispatch(parse(model, prompt, flags)?, &mut action),
                        Err(expected)
                    );
                    assert_eq!(action, command);
                }
            }
            let too_long = "a".repeat(2001);
            for (id, prompt) in [
                ("sample", "question"),
                (model, " "),
                (model, "q\nother"),
                (model, "q\u{202e}x"),
                (model, too_long.as_str()),
            ] {
                let mut action = "";
                assert_eq!(
                    dispatch(parse(id, Some(prompt), &["--dry-run"])?, &mut action),
                    Err(Fault::Invalid)
                );
                assert_eq!(action, command);
            }
        }
        Ok(())
    }

    #[test]
    fn ollama_inventory_refuses_unbound_or_unattended_checks_before_vault_access()
    -> super::Result<()> {
        use super::{Fault, Options, Parser, dispatch};
        let id = "0193a000-1111-7000-8000-1111ccdd1234";
        let parse = |engine, model, selector: &[&str], flags: &[&str]| {
            Options::try_parse_from(
                ["rlq"]
                    .into_iter()
                    .chain(flags.iter().copied())
                    .chain([
                        "run",
                        model,
                        "--engine",
                        engine,
                        "--provider-folder",
                        "store",
                        "--check-loaded",
                    ])
                    .chain(selector.iter().copied()),
            )
            .map_err(|_| Fault::Invalid)
        };
        let reject = |options, failure| {
            let mut action = "";
            assert_eq!(dispatch(options, &mut action), Err(failure));
            assert_eq!(action, "run");
        };
        let dry = ["--offline", "--json", "--dry-run"];
        reject(
            parse("ollama", id, &["--context", "512"], &dry)?,
            Fault::Invalid,
        );
        for choice in [&["--find-copy"][..], &["--provider-item", "item"][..]] {
            reject(parse("ollama", id, choice, &dry)?, Fault::Invalid);
            for bad in ["0", "4294967296"] {
                let args = [choice, &["--context", bad]].concat();
                reject(parse("ollama", id, &args, &dry)?, Fault::Invalid);
            }
            let args = [choice, &["--context", "512"]].concat();
            reject(parse("lmstudio", id, &args, &dry)?, Fault::Invalid);
            reject(parse("ollama", "sample", &args, &dry)?, Fault::Invalid);
            for flags in [
                &["--yes"][..],
                &["--apply-plan", "-", "--yes"][..],
                &["--permanently"][..],
            ] {
                reject(parse("ollama", id, &args, flags)?, Fault::Invalid);
            }
            reject(parse("ollama", id, &args, &["--offline"])?, Fault::Offline);
            let live = parse("ollama", id, &args, &["--json"])?;
            reject(
                live,
                if super::offline_mode(false) {
                    Fault::Offline
                } else {
                    Fault::Restricted
                },
            );
        }
        Ok(())
    }

    #[test]
    fn ollama_inventory_distinguishes_context_and_absence() {
        use super::inventory_result;
        let matching = inventory_result(512, Some(512));
        assert!(matching.contains("Reported context  512") && matching.contains("matches"));
        let mismatch = inventory_result(512, Some(4096));
        assert!(mismatch.contains("Reported context  4096") && mismatch.contains("fresh review"));
        let absent = inventory_result(512, None);
        assert!(absent.contains("not loaded") && !absent.contains("Reported context"));
    }

    #[test]
    fn ollama_memory_requires_an_exact_target_and_rejects_scripts_before_vault_access()
    -> super::Result<()> {
        use super::{Fault, Options, Parser, dispatch};
        let args = [
            "ollama-memory",
            "load",
            "0193a000-1111-7000-8000-1111ccdd1234",
            "--provider-folder",
            "folder",
            "--provider-item",
            "item",
            "--context",
            "512",
        ];
        let parse = |flags: &[&str]| {
            Options::try_parse_from(["rlq"].into_iter().chain(flags.iter().copied()).chain(args))
        };
        assert!(parse(&["--offline", "--json", "--dry-run"]).is_ok());
        for (flags, expected) in [
            (&["--yes"][..], Fault::Invalid),
            (&["--apply-plan", "-", "--yes"][..], Fault::Invalid),
            (&["--permanently"][..], Fault::Invalid),
            (&["--offline"][..], Fault::Offline),
        ] {
            let mut action = "";
            assert_eq!(
                dispatch(parse(flags).map_err(|_| Fault::Invalid)?, &mut action),
                Err(expected)
            );
            assert_eq!(action, "ollama-memory");
        }
        for invalid in ["Load", "restart", "chat"] {
            assert!(
                Options::try_parse_from(
                    ["rlq", "ollama-memory", invalid]
                        .into_iter()
                        .chain(args.iter().skip(2).copied())
                )
                .is_err()
            );
        }
        for missing in ["--provider-folder", "--provider-item", "--context"] {
            let mut options = vec!["rlq"];
            let mut fields = args.into_iter();
            while let Some(field) = fields.next() {
                if field == missing {
                    fields.next();
                } else {
                    options.push(field);
                }
            }
            assert!(Options::try_parse_from(options).is_err());
        }
        Ok(())
    }

    #[test]
    fn conversion_stops_scripts_before_opening_saved_plans_or_the_vault() -> super::Result<()> {
        use super::{Fault, Options, Parser, dispatch};
        for (flags, expected) in [
            (&["--json"][..], Fault::Restricted),
            (&["--yes"][..], Fault::Invalid),
            (&["--apply-plan", "-", "--yes"][..], Fault::Invalid),
            (&["--permanently"][..], Fault::Invalid),
        ] {
            let options = Options::try_parse_from(
                ["rlq", "--offline"]
                    .into_iter()
                    .chain(flags.iter().copied())
                    .chain([
                        "shrink",
                        "model",
                        "--convert-with-matrix",
                        "folder",
                        "--verify-key",
                        "key",
                        "--quantizer",
                        "v1.2.3",
                        "--target",
                        "macos-arm64-metal",
                        "--manifest-sha256",
                        "manifest",
                        "--model-sha256",
                        "model",
                        "--imatrix-sha256",
                        "matrix",
                    ]),
            )
            .map_err(|_| Fault::Invalid)?;
            let mut action = "";
            assert_eq!(dispatch(options, &mut action), Err(expected));
            assert_eq!(action, "shrink.convert");
        }
        Ok(())
    }

    #[cfg(feature = "https")]
    #[test]
    fn conversion_approval_binds_the_full_displayed_hash() {
        use super::{Fault, conversion_consent};
        let hash = "ab".repeat(32);
        for answer in [
            String::new(),
            "yes".into(),
            "ab".repeat(31),
            "cd".repeat(32),
            hash.to_uppercase(),
            format!(" {hash}"),
            format!("{hash} "),
        ] {
            assert_eq!(
                conversion_consent(&hash, |_| Ok(answer)),
                Err(Fault::Cancelled)
            );
        }
        for bad in ["", &"x".repeat(64), &"A".repeat(64)] {
            assert_eq!(
                conversion_consent(bad, |_| panic!("invalid plan prompted")),
                Err(Fault::Invalid)
            );
        }
        assert_eq!(
            conversion_consent(&hash, |prompt| {
                assert_eq!(prompt, "convert-type");
                Ok(hash.clone())
            }),
            Ok(hash.clone())
        );
    }

    #[test]
    fn recovery_kit_removal_needs_an_explicit_key_and_lists_unfinished_ids() {
        use super::{Options, Parser, json, text};
        let id = "ab".repeat(32);
        assert!(Options::try_parse_from(["rlq", "vault", "remove-kit", &id]).is_err());
        assert!(
            Options::try_parse_from([
                "rlq",
                "vault",
                "remove-kit",
                &id,
                "--verify-key",
                "key",
                "--dry-run",
            ])
            .is_ok()
        );
        let report = text(&json!({"recovery_kits": [], "pending_kit_removals": [&id]}));
        assert!(report.contains("remove-kit") && report.contains(&id));
    }

    #[test]
    fn disclosure_requires_a_positive_choice() {
        for value in ["", " ", "n", "no", "maybe"] {
            assert!(!super::confirmed(value, true));
        }
        assert!(super::confirmed("Yes", true));
        assert!(super::confirmed("", false));
    }
}
