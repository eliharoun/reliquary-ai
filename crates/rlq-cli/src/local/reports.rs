//! Comparison reports belong to the local owner, independent of a mounted vault.
//! Only a live terminal may receive a path or make a one-use decision.
use super::*;
use std::path::Path;

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn location(path: &Path) -> Result<String> {
    if !path.is_absolute() {
        return Err(Fault::Invalid);
    }
    let quoted = safe_json(&json!(path.to_str().ok_or(Fault::Invalid)?));
    Ok(format!("{}  {quoted}", t("reports-location")))
}

fn summary(row: &Value) -> Result<String> {
    let id = row
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| digest(s))
        .ok_or(Fault::Invalid)?;
    let bytes = row
        .get("bytes")
        .and_then(Value::as_u64)
        .filter(|n| (1..=67_108_864).contains(n))
        .ok_or(Fault::Invalid)?;
    let status = match row.get("state").and_then(Value::as_str) {
        Some("saved") => "reports-saved",
        Some("trashed") => "reports-trashed",
        Some("purging") => "reports-purging",
        _ => return Err(Fault::Invalid),
    };
    Ok(format!(
        "{}  {id}\n{}  ·  {}  {bytes}",
        t("reports-id"),
        t(status),
        t("reports-amount")
    ))
}

fn listing(page: &Value) -> Result<String> {
    let reports = page
        .get("reports")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    let mut lines = reports.iter().map(summary).collect::<Result<Vec<_>>>()?;
    if !reports.is_empty() {
        lines.push(t("reports-locate"));
    }
    if let Some(n) = page
        .get("unavailable")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        lines.push(format!("{}  {n}", t("reports-hidden")));
    }
    if let Some(offset) = page.get("next_offset").and_then(Value::as_u64) {
        lines.push(format!(
            "{}  rlq reports --offset {offset}",
            t("agent-jobs-next")
        ));
    }
    if lines.is_empty() {
        lines.push(t("reports-empty"));
    }
    Ok(lines.join("\n"))
}

fn confirm<'a>(
    preview: &'a Value,
    path: &Path,
    id: &str,
    verb: &str,
    ask: impl FnOnce(&str) -> Result<String>,
) -> Result<(&'a str, String)> {
    if preview.get("id").and_then(Value::as_str) != Some(id)
        || preview.get("action").and_then(Value::as_str) != Some(verb)
    {
        return Err(Fault::Changed);
    }
    let title = match (verb, preview.get("state").and_then(Value::as_str)) {
        ("trash", Some("saved")) => "reports-trash-review",
        ("restore", Some("trashed")) => "reports-restore-review",
        ("purge", Some("trashed")) => "reports-purge-review",
        ("purge", Some("purging")) => "reports-finish-review",
        _ => return Err(Fault::Changed),
    };
    let hash = preview
        .get("hash")
        .and_then(Value::as_str)
        .filter(|s| digest(s))
        .ok_or(Fault::Invalid)?;
    let phrase = format!("{} {id}", verb.to_ascii_uppercase());
    let review = [
        t(title),
        summary(preview)?,
        location(path)?,
        format!("{}  {hash}", t("reports-hash")),
        format!("{}  {phrase}", t("reports-confirm")),
    ]
    .join("\n");
    let answer = ask(&review)?;
    if answer != phrase {
        return Err(Fault::Cancelled);
    }
    Ok((hash, answer))
}

pub(super) fn run(o: Options, terminal: bool, action: &mut &'static str) -> Result<(u8, Value)> {
    let Some(Cmd::Reports { offset, change }) = o.command else {
        return Err(Fault::Invalid);
    };
    if o.vault.is_some()
        || o.kit.is_some()
        || o.yes
        || o.confirm_id.is_some()
        || o.apply_plan.is_some()
        || o.dry_run
        || o.permanently != matches!(change, Some(ReportCommand::Purge { .. }))
    {
        return Err(Fault::Invalid);
    }
    let Some(change) = change else {
        let page = ReportChange::list(home_path()?, offset.unwrap_or_default())?;
        let data = if o.json { page } else { json!(listing(&page)?) };
        return Ok((0, success("reports", data, &[])));
    };
    let (name, verb, id) = match change {
        ReportCommand::Locate { id } => ("reports.locate", "locate", id),
        ReportCommand::Trash { id } => ("reports.trash", "trash", id),
        ReportCommand::Restore { id } => ("reports.restore", "restore", id),
        ReportCommand::Purge { id } => ("reports.purge", "purge", id),
    };
    *action = name;
    if !digest(&id) || offset.is_some() || o.json {
        return Err(Fault::Invalid);
    }
    if !terminal {
        return Err(Fault::Restricted);
    }
    let home = home_path()?;
    if verb == "locate" {
        let path = ReportChange::locate(home, &id)?;
        return Ok((0, success(name, json!(location(&path)?), &[])));
    }
    let review = ReportChange::review(home, &id, verb)?;
    let (hash, answer) = confirm(review.preview(), review.path(), &id, verb, |message| {
        emit(true, message)?;
        exact_line("reports-type")
    })?;
    let hash = hash.to_owned();
    let receipt = review.approve(&hash, &answer)?;
    if receipt != json!({"id":id,"action":verb,"done":true}) {
        return Err(Fault::Changed);
    }
    let done = match verb {
        "trash" => "reports-trash-done",
        "restore" => "reports-restore-done",
        "purge" => "reports-purge-done",
        _ => return Err(Fault::Invalid),
    };
    Ok((0, success(name, json!(format!("{}  {id}", t(done))), &[])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_require_exact_interactive_confirmation() -> Result<()> {
        let id = "a".repeat(64);
        let hash = "b".repeat(64);
        let path = Path::new("/tmp/report\n\u{202e}private");
        for (action, state) in [
            ("trash", "saved"),
            ("restore", "trashed"),
            ("purge", "trashed"),
            ("purge", "purging"),
        ] {
            let preview = json!({"id":id,"action":action,"state":state,"bytes":1234,"hash":hash});
            let expected = format!("{} {id}", action.to_ascii_uppercase());
            let (shown, answer) = confirm(&preview, path, &id, action, |review| {
                assert!(review.contains(r#""/tmp/report\n\u202eprivate""#));
                assert!(
                    review.contains(&hash)
                        && review.contains("1234")
                        && review.ends_with(&expected)
                );
                Ok(expected.clone())
            })?;
            assert_eq!(shown, hash);
            assert_eq!(answer, expected);
            for wrong in [
                "".to_string(),
                id.clone(),
                hash.clone(),
                expected.to_ascii_lowercase(),
                format!("{expected} "),
            ] {
                assert!(matches!(
                    confirm(&preview, path, &id, action, |_| Ok(wrong)),
                    Err(Fault::Cancelled)
                ));
            }
        }
        let preview = json!({"id":id,"action":"purge","state":"saved","bytes":1234,"hash":hash});
        assert!(matches!(
            confirm(&preview, path, &id, "purge", |_| unreachable!()),
            Err(Fault::Changed)
        ));
        Ok(())
    }

    #[test]
    fn reports_refuse_mixed_flags_without_touching_owner_data() -> Result<()> {
        let id = "a".repeat(64);
        for args in [
            vec!["reports", "--permanently"],
            vec!["reports", "--vault", "/vault"],
            vec!["reports", "purge", &id],
            vec!["reports", "trash", &id, "--permanently"],
            vec!["reports", "restore", &id, "--yes"],
            vec!["reports", "--offset", "0", "locate", &id],
            vec!["reports", "locate", &id, "--json"],
            vec!["reports", "trash", "ABC"],
            vec![
                "reports",
                "purge",
                &id,
                "--permanently",
                "--confirm-id",
                &id,
            ],
        ] {
            let options = Options::try_parse_from(std::iter::once("rlq").chain(args))
                .map_err(|_| Fault::Invalid)?;
            let mut action = "reports";
            assert!(matches!(
                run(options, false, &mut action),
                Err(Fault::Invalid)
            ));
        }
        for verb in ["locate", "trash", "restore", "purge"] {
            let mut args = vec!["rlq", "reports", verb, &id];
            if verb == "purge" {
                args.push("--permanently");
            }
            let options = Options::try_parse_from(args).map_err(|_| Fault::Invalid)?;
            let mut action = "reports";
            assert!(matches!(
                run(options, false, &mut action),
                Err(Fault::Restricted)
            ));
        }
        Ok(())
    }

    #[test]
    fn report_list_keeps_paths_and_payloads_private() -> Result<()> {
        let page = json!({"reports":[{"id":"d".repeat(64),"state":"saved","bytes":3,
            "path":"/private-sentinel","prompt":"prompt-sentinel"}],"offset":0,"unavailable":2,"next_offset":16});
        let rendered = listing(&page)?;
        assert!(rendered.contains("rlq reports --offset 16"));
        assert!(!rendered.contains("sentinel"));
        Ok(())
    }
}
