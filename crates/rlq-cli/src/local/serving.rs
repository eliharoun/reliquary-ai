//! Single or paired local client turns. The CLI never accepts the prompt or
//! approval through arguments, a plan file, piped input or JSON.
use super::*;

const ACTION: &str = "serve.text-v1";

const PAIR: &str = "serve.pair-v1";

fn consent(
    hash: &str,
    pair: bool,
    mut ask: impl FnMut(&str) -> Result<String>,
) -> Result<(String, String)> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    let answer = ask(if pair {
        "serve-pair-type"
    } else {
        "serve-type"
    })?;
    if answer != hash {
        return Err(Fault::Cancelled);
    }
    let prompt = ask("serve-prompt")?;
    if prompt.trim().is_empty() {
        return Err(Fault::Cancelled);
    }
    // exact_line reserves the last byte of the 4096-byte buffer for LF.
    if prompt.len() > 4095 || prompt.chars().any(is_display_control) {
        return Err(Fault::Invalid);
    }
    Ok((answer, prompt))
}

pub(super) fn run(o: Options, interactive: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Serve {
        model,
        compare,
        client,
        port,
        context: Some(tokens),
        engine_version: Some(version),
        verify_key: Some(verification_key),
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    if !offline_mode(o.offline)
        || o.yes
        || o.permanently
        || o.apply_plan.is_some()
        || o.kit.is_some()
        || port == Some(0)
    {
        return Err(Fault::Invalid);
    }
    let vault = o.vault.ok_or(Fault::Invalid)?;
    let selection = ServingSelection {
        client: Client::parse(&client)?,
        port,
        context: u32::try_from(tokens)
            .ok()
            .filter(|n| *n > 0)
            .ok_or(Fault::Invalid)?,
        version,
        verification_key,
    };
    if !o.dry_run && (!interactive || o.json || !io::stdout().is_terminal()) {
        return Err(Fault::Restricted);
    }
    let home = home_path()?;
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let selected = diagnostic::registered(&cx, &home, &vault)?;
    let approve = |plan: &Value| -> Result<(String, String)> {
        emit(
            true,
            &format!(
                "{}  {}",
                t("destination"),
                safe(vault.to_str().ok_or(Fault::Invalid)?)
            ),
        )?;
        emit(true, &presentation::render(plan, o.details))?;
        let hash = plan
            .get("plan_hash")
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)?;
        let (answer, prompt) = consent(hash, compare.is_some(), exact_line)?;
        if selected.confirm(&home)? != vault {
            return Err(Fault::Changed);
        }
        install_interrupt()?;
        Ok((answer, prompt))
    };
    if let Some(second) = &compare {
        let review = cx.review_serving_pair(&selected.id, &model, second, selection)?;
        if o.dry_run {
            return Ok((0, success(PAIR, review.plan().clone(), &[])));
        }
        let (answer, prompt) = approve(review.plan())?;
        let stop = transfer_cancellation();
        let live = || !stop.load(std::sync::atomic::Ordering::Acquire);
        let replies = review.approve_prompt(&answer, true, &live, &prompt)?;
        return Ok((
            0,
            success(
                PAIR,
                json!({"action":PAIR,"models":[model,second],"replies":replies}),
                &[],
            ),
        ));
    }
    let review = cx.review_serving(&selected.id, &model, selection)?;
    if o.dry_run {
        return Ok((0, success(ACTION, review.plan().clone(), &[])));
    }
    let (answer, prompt) = approve(review.plan())?;
    let stop = transfer_cancellation();
    let live = || !stop.load(std::sync::atomic::Ordering::Acquire);
    let reply = review.approve_prompt(&answer, true, &live, &prompt)?;
    Ok((
        0,
        success(ACTION, json!({"action":ACTION,"reply":reply}), &[]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_approval_before_a_single_bounded_prompt() -> Result<()> {
        let hash = "a".repeat(64);
        for value in [
            String::new(),
            "yes".into(),
            hash.to_uppercase(),
            format!("{hash} "),
        ] {
            assert_eq!(
                consent(&hash, false, |name| {
                    assert_eq!(name, "serve-type");
                    Ok(value.clone())
                }),
                Err(Fault::Cancelled)
            );
        }
        assert_eq!(consent("bad", false, |_| panic!()), Err(Fault::Invalid));
        let read = |prompt: &str| {
            consent(&hash, false, |name| match name {
                "serve-type" => Ok(hash.clone()),
                "serve-prompt" => Ok(prompt.to_owned()),
                _ => Err(Fault::Invalid),
            })
        };
        assert_eq!(read(" "), Err(Fault::Cancelled));
        for value in [
            "first\nsecond",
            "escape\u{1b}",
            "hidden\u{202e}",
            &"é".repeat(2048),
        ] {
            assert_eq!(read(value), Err(Fault::Invalid));
        }
        let prompt = "x".repeat(4095);
        assert_eq!(read(&prompt)?, (hash.clone(), prompt));
        Ok(())
    }

    #[test]
    fn serving_rejects_automation_before_opening_storage() -> Result<()> {
        let args = [
            "serve",
            "model",
            "--for",
            "codex",
            "--context",
            "512",
            "--verify-key",
            "key",
            "--engine-version",
            "v1.2.3",
        ];
        for (flags, expected) in [
            (&["--json"][..], Fault::Restricted),
            (&["--yes"][..], Fault::Invalid),
            (&["--apply-plan", "-", "--yes"][..], Fault::Invalid),
            (&["--permanently"][..], Fault::Invalid),
        ] {
            let mut argv = vec!["rlq", "--offline", "--vault", "/unused"];
            argv.extend(flags);
            argv.extend(args);
            let options =
                Options::try_parse_from(argv.iter().copied().chain(["--compare", "second"]))
                    .map_err(|_| Fault::Invalid)?;
            let mut action = "";
            assert_eq!(dispatch(options, &mut action), Err(expected.clone()));
            assert_eq!(action, PAIR);
            let options = Options::try_parse_from(argv).map_err(|_| Fault::Invalid)?;
            let mut action = "";
            assert_eq!(dispatch(options, &mut action), Err(expected));
            assert_eq!(action, ACTION);
        }
        Ok(())
    }

    #[test]
    fn serving_opts_in_only_with_the_complete_selection() -> Result<()> {
        for client in ["codex", "claude-code"] {
            let root = [
                "rlq",
                "--offline",
                "--vault",
                "/unused",
                "serve",
                "model",
                "--for",
                client,
            ];
            let flags = [
                "--context",
                "512",
                "--engine-version",
                "v1.2.3",
                "--verify-key",
                "key",
            ];
            let mut preview = root.to_vec();
            preview.extend(["--context", "512", "--dry-run"]);
            assert!(matches!(
                Options::try_parse_from(preview).map(|o| o.command),
                Ok(Some(Cmd::Serve {
                    engine_version: None,
                    verify_key: None,
                    ..
                }))
            ));
            for omitted in ["--context", "--engine-version", "--verify-key"] {
                let incomplete = flags
                    .chunks_exact(2)
                    .filter(|pair| pair.first() != Some(&omitted))
                    .flatten()
                    .copied();
                assert!(Options::try_parse_from(root.into_iter().chain(incomplete)).is_err());
            }
            let comparison = root.into_iter().chain(["--compare", "second"]);
            assert!(Options::try_parse_from(comparison.clone().chain(["--dry-run"])).is_err());
            let parsed =
                Options::try_parse_from(comparison.chain(flags).chain(["--dry-run", "--json"]))
                    .map_err(|_| Fault::Invalid)?;
            assert!(parsed.dry_run && parsed.json);
            assert!(
                matches!(parsed.command, Some(Cmd::Serve { compare: Some(second), .. }) if second == "second")
            );
            let args = root.into_iter().chain(flags);
            let options = Options::try_parse_from(args.clone().chain(["--json", "--dry-run"]))
                .map_err(|_| Fault::Invalid)?;
            assert!(options.json && options.dry_run);
            assert!(Options::try_parse_from(args.clone().chain(["--prompt", "private"])).is_err());
            assert!(Options::try_parse_from(args.clone().chain(["private"])).is_err());
            let options = Options::try_parse_from(args.clone()).map_err(|_| Fault::Invalid)?;
            assert_eq!(run(options, false), Err(Fault::Restricted));
            let options =
                Options::try_parse_from(args.chain(["--port", "0"])).map_err(|_| Fault::Invalid)?;
            assert_eq!(run(options, false), Err(Fault::Invalid));
        }
        Ok(())
    }

    #[test]
    fn comparison_shows_both_targets_and_accepts_only_joint_hash() -> Result<()> {
        let joint = "a".repeat(64);
        let first = "b".repeat(64);
        let second = "c".repeat(64);
        let plan = json!({"action":PAIR,"version":1,"turns":2,"plan_hash":joint,"targets":[
            {"action":ACTION,"plan_hash":first,"model_id":"model-a","content_id":"content-one"},
            {"action":ACTION,"plan_hash":second,"model_id":"model-b","content_id":"content-two"}
        ]});
        for details in [true, false] {
            let preview = presentation::render(&plan, details);
            assert!(preview.contains(&t("serve-pair-review")));
            assert!(preview.contains("content-one") && preview.contains("content-two"));
            assert!(
                preview.contains("model-a") && preview.find("model-a") < preview.find("model-b")
            );
            assert!(!preview.contains(&first) && !preview.contains(&second));
            assert_eq!(preview.matches(&joint).count(), 1);
        }
        for hash in [first, second, joint.to_uppercase(), format!("{joint} ")] {
            assert_eq!(
                consent(&joint, true, |name| {
                    assert_eq!(name, "serve-pair-type");
                    Ok(hash.clone())
                }),
                Err(Fault::Cancelled)
            );
        }
        let mut requested = vec![];
        let answer = consent(&joint, true, |name| {
            requested.push(name.to_owned());
            Ok(if name == "serve-pair-type" {
                joint.clone()
            } else {
                "once".into()
            })
        })?;
        assert_eq!(answer, (joint, "once".into()));
        assert_eq!(requested, ["serve-pair-type", "serve-prompt"]);
        let replies = json!({"action":PAIR,"models":["model-a","model-b"],"replies":["first answer\n\u{1b}","second answer\u{202e}"]});
        let text = presentation::render(&replies, true);
        let mut rest = text.as_str();
        for needle in [
            "model-a",
            "first answer\n  \\u001b",
            "model-b",
            "second answer\\u202e",
        ] {
            rest = rest.split_once(needle).ok_or(Fault::Invalid)?.1;
        }
        assert_eq!(text.matches(&t("serve-reply")).count(), 2);
        Ok(())
    }

    #[test]
    fn serving_review_exposes_routing_and_quotes_untrusted_reply_once() -> Result<()> {
        let hash = "a".repeat(64);
        for client in [Client::Codex, Client::ClaudeCode] {
            let plan = json!({
                "action":ACTION, "plan_hash":hash, "vault_id":"test-drive", "model_id":"model-id",
                "inputs":{"context":512}, "runtime":{"version":"v1.10.0"},
                "client_image":{"sha256":"fixture-digest", "version":"test-version"},
                "routing":client.routing("demo",9123,512)?, "port":9123,"address":"127.0.0.1",
                "timeout_seconds":120
            });
            let preview = presentation::render(&plan, false);
            for value in [
                hash.as_str(),
                "9123",
                "127.0.0.1",
                "v1.10.0",
                "512",
                "test-drive",
                "model-id",
                "fixture-digest",
                "test-version",
                "120",
            ] {
                assert!(preview.contains(value));
            }
            assert!(preview.contains(if client == Client::Codex {
                "RELIQUARY_API_KEY"
            } else {
                "ANTHROPIC_AUTH_TOKEN"
            }));
            for key in [
                "serve-review",
                "serve-effects",
                "serve-short",
                "serve-arguments",
                "serve-environment",
            ] {
                let label = t(key);
                assert!(!label.is_empty() && preview.contains(&label));
            }
        }
        let reply = json!({"action":ACTION, "reply":"line one\n\u{1b}[2J\u{202e}line two"});
        let text = presentation::render(&reply, true);
        assert!(text.starts_with(&t("serve-reply")));
        assert!(text.ends_with("\n  line one\n  \\u001b[2J\\u202eline two"));
        assert_eq!(text.matches("line one").count(), 1);
        Ok(())
    }
}
