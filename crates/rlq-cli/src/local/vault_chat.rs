//! One live, offline chat approval. No prompt or approval comes from argv.
use super::*;

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

struct Selection<'a> {
    vault: &'a str,
    model: &'a Model,
    version: &'a str,
    context: u32,
    history: bool,
    browser: bool,
}

impl Selection<'_> {
    fn display(&self, plan: &Value) -> Result<String> {
        let field = |key: &str| plan.get(key).and_then(Value::as_str).ok_or(Fault::Invalid);
        if field("model_id")? != self.model.id
            || field("vault_id")? != self.vault
            || field("content")? != self.model.content_id
            || field("version")? != self.version
            || plan.get("context").and_then(Value::as_u64) != Some(u64::from(self.context))
            || plan.get("history").and_then(Value::as_bool) != Some(self.history)
            || plan.get("browser").and_then(Value::as_bool) != Some(self.browser)
        {
            return Err(Fault::Changed);
        }
        let workspace = plan
            .get("workspace_bytes")
            .and_then(Value::as_u64)
            .ok_or(Fault::Invalid)?;
        let expires = plan
            .get("expires_at")
            .and_then(Value::as_u64)
            .ok_or(Fault::Invalid)?;
        if workspace == 0
            || expires == 0
            || field("target")?.trim().is_empty()
            || !["approval", "content", "manifest", "signer"]
                .into_iter()
                .all(|k| field(k).is_ok_and(digest))
        {
            return Err(Fault::Invalid);
        }
        let mut lines = vec![
            t("vault-chat-review"),
            t(if self.browser {
                "vault-chat-browser"
            } else {
                "vault-chat-terminal"
            }),
        ];
        for (label, value) in [
            ("vault-id", self.vault),
            ("model-name", &self.model.name),
            ("vault-chat-id", &self.model.id),
            ("backup-content", &self.model.content_id),
            ("engine-release", self.version),
            ("engine-target", field("target")?),
            ("engine-signer", field("signer")?),
            ("diagnostic-runtime", field("manifest")?),
            ("fit-context", &self.context.to_string()),
            ("diagnostic-workspace", &workspace.to_string()),
            ("agent-expiry", &expires.to_string()),
        ] {
            lines.push(format!("{}  {}", t(label), safe(value)));
        }
        lines.push(t("vault-chat-limits"));
        lines.push(t(if self.history {
            "vault-chat-history"
        } else {
            "terminal-no-history"
        }));
        lines.push(format!("{}  {}", t("diagnostic-hash"), field("approval")?));
        Ok(lines.join("\n"))
    }
}

fn consent(hash: &str, ask: impl FnOnce(&str) -> Result<String>) -> Result<()> {
    if !digest(hash) {
        return Err(Fault::Invalid);
    }
    if ask("vault-chat-type")? != hash {
        return Err(Fault::Cancelled);
    }
    Ok(())
}

fn show_link(link: &str) -> Result<()> {
    emit(true, &t("chat-link"))?;
    emit(true, link)
}

pub(super) fn run(o: Options, interactive: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Run {
        model,
        chat: true,
        diagnostic: false,
        verify_key: Some(key),
        engine_version: Some(version),
        context: Some(tokens),
        engine,
        provider_folder: None,
        provider_item: None,
        find_copy: false,
        connected_drive: false,
        check_loaded: false,
        no_history,
        browser,
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    if !offline_mode(o.offline)
        || o.yes
        || o.dry_run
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
    if !interactive || o.json || !io::stdout().is_terminal() {
        return Err(Fault::Restricted);
    }
    let home = home_path()?;
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let selected = diagnostic::registered(&cx, &home, &vault)?;
    let models = cx.list()?;
    let id = select_model(&models, &model)?;
    let model = models.iter().find(|m| m.id == id).ok_or(Fault::Missing)?;
    let save = cx.chat_saver(no_history, move |plan| {
        emit(true, &presentation::render(&json!(plan), o.details))?;
        emit(true, &t("chat-save-risk"))?;
        if !confirmed(&line("ollama-save")?, true) {
            return Err(Fault::Cancelled);
        }
        Ok(Approval::script(plan))
    })?;
    let scope = Selection {
        vault: &selected.id,
        model,
        version: &version,
        context,
        browser,
        history: save.is_some(),
    };
    cx.vault_chat(
        &id,
        context,
        &version,
        &key,
        |plan| {
            let review = scope.display(plan)?;
            emit(
                true,
                &format!(
                    "{}  {}",
                    t("destination"),
                    safe(vault.to_str().ok_or(Fault::Invalid)?)
                ),
            )?;
            emit(true, &review)?;
            consent(
                plan.get("approval")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Invalid)?,
                exact_line,
            )?;
            if selected.confirm(&home)? != vault {
                return Err(Fault::Changed);
            }
            Ok(())
        },
        save,
        if browser { Some(show_link) } else { None },
    )?;
    Ok((0, success("run.chat", json!({"chat_closed":true}), &[])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_covers_the_exact_local_session() -> Result<()> {
        let model = Model {
            id: "model-id".into(),
            name: "demo\ninjected".into(),
            content_id: "a".repeat(64),
            location: "private-path".into(),
            total_bytes: 1,
            confirmed: true,
        };
        let mut scope = Selection {
            vault: "vault-id",
            model: &model,
            version: "v1.2.3",
            context: 512,
            history: false,
            browser: true,
        };
        let hash = "c".repeat(64);
        let plan = json!({"model_id":model.id,"vault_id":scope.vault,"content":model.content_id,
            "version":scope.version,"context":512,"history":false,"browser":true,"target":"sample-target",
            "signer":"d".repeat(64),"manifest":"b".repeat(64),"workspace_bytes":123456,
            "expires_at":123456789,"approval":hash});
        let shown = scope.display(&plan)?;
        for value in [
            "model-id",
            "vault-id",
            "sample-target",
            "v1.2.3",
            "512",
            "123456789",
            &hash,
            &"a".repeat(64),
            &"b".repeat(64),
            &"d".repeat(64),
            &t("vault-chat-browser"),
            &t("terminal-no-history"),
        ] {
            assert!(!value.is_empty() && shown.contains(value));
        }
        assert!(!shown.contains("private-path") && !shown.contains("\ninjected"));
        for field in [
            "model_id",
            "vault_id",
            "content",
            "version",
            "context",
            "history",
            "browser",
            "target",
            "signer",
            "manifest",
            "workspace_bytes",
            "expires_at",
            "approval",
        ] {
            let mut altered = plan.clone();
            altered.as_object_mut().ok_or(Fault::Invalid)?.remove(field);
            assert!(scope.display(&altered).is_err());
        }
        scope.browser = false;
        assert_eq!(scope.display(&plan), Err(Fault::Changed));
        for wrong in [
            String::new(),
            "yes".into(),
            hash.to_uppercase(),
            format!(" {hash}"),
            format!("{hash} "),
        ] {
            assert_eq!(consent(&hash, |_| Ok(wrong)), Err(Fault::Cancelled));
        }
        assert_eq!(consent("invalid", |_| panic!()), Err(Fault::Invalid));
        consent(&hash, |_| Ok(hash.clone()))
    }

    #[test]
    fn reject_automation_before_consulting_storage() -> Result<()> {
        let args = [
            "run",
            "sample",
            "--chat",
            "--verify-key",
            "key",
            "--engine-version",
            "v1.2.3",
            "--context",
            "512",
        ];
        for extra in [vec![], vec!["--browser", "--no-history"]] {
            for (flags, expected) in [
                (vec!["--json"], Fault::Restricted),
                (vec!["--yes"], Fault::Invalid),
                (vec!["--apply-plan", "-", "--yes"], Fault::Invalid),
                (vec!["--permanently"], Fault::Invalid),
                (vec!["--dry-run"], Fault::Invalid),
                (vec!["--kit", "/unused", "--kit-key", "key"], Fault::Invalid),
            ] {
                let argv = ["rlq", "--offline", "--vault", "/unused"]
                    .into_iter()
                    .chain(flags)
                    .chain(args)
                    .chain(extra.iter().copied());
                let options = Options::try_parse_from(argv).map_err(|_| Fault::Invalid)?;
                let mut action = "";
                assert_eq!(dispatch(options, &mut action), Err(expected));
                assert_eq!(action, "run.chat");
            }
        }
        assert!(Options::try_parse_from(["rlq", "run", "sample", "--browser"]).is_err());
        assert!(
            Options::try_parse_from([
                "rlq",
                "run",
                "sample",
                "--browser",
                "--engine",
                "ollama",
                "--provider-folder",
                "/test",
                "--provider-item",
                "item"
            ])
            .is_ok()
        );
        for bad in ["--diagnostic", "--check-loaded", "--connected-drive"] {
            assert!(Options::try_parse_from(["rlq"].into_iter().chain(args).chain([bad])).is_err());
        }
        Ok(())
    }
}
