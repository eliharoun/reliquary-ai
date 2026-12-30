//! An optional terminal-only save decision for a completed offline inspection.
use super::*;
use std::path::Path;

pub(super) fn export(o: Options, terminal: bool) -> Result<(u8, Value)> {
    let Some(Cmd::Check {
        drill: true,
        test_chat: false,
        save_report,
        report_to,
        verify_key,
        engine_version,
        ..
    }) = o.command
    else {
        return Err(Fault::Invalid);
    };
    let vault = o.vault.ok_or(Fault::Invalid)?;
    if save_report == report_to.is_some()
        || o.json
        || o.yes
        || o.permanently
        || o.dry_run
        || o.apply_plan.is_some()
        || o.kit.is_some()
    {
        return Err(Fault::Invalid);
    }
    if !terminal {
        return Err(Fault::Restricted);
    }
    let cx = Context::new(home_path()?, vault.clone(), true)?;
    let review = cx.drill_export(
        verify_key.as_deref(),
        engine_version.as_deref(),
        report_to.clone(),
    )?;
    save(review, &vault, report_to.as_deref())
}

pub(super) fn save(
    review: DrillExport,
    vault: &Path,
    external: Option<&Path>,
) -> Result<(u8, Value)> {
    let (summary, hash) = proposal(
        review.preview(),
        review.report().outcomes.len(),
        vault,
        external,
    )?;
    emit(true, &summary)?;
    let answer = exact_line("drill-export-type")?;
    if answer != hash {
        return Err(Fault::Cancelled);
    }
    let report = review.approve(&answer)?;
    emit(true, &t("drill-export-saved"))?;
    Ok(drill_result(report, "rlq engines list"))
}

fn proposal<'a>(
    preview: &'a Value,
    count: usize,
    vault: &Path,
    external: Option<&Path>,
) -> Result<(String, &'a str)> {
    let field = |name: &str| {
        preview
            .get(name)
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)
    };
    let id = field("id")?;
    let drive = field("vault_id")?;
    let folder = field("folder")?;
    let hash = field("hash")?;
    let bytes = preview
        .get("bytes")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or(Fault::Invalid)?;
    if !canonical_id(id)
        || !canonical_id(drive)
        || id == drive
        || folder != format!("drill-{id}")
        || preview.get("external").and_then(Value::as_bool) != Some(external.is_some())
        || hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    let path = external.unwrap_or(vault).join(folder);
    let destination = safe_json(&json!(path.to_str().ok_or(Fault::Invalid)?));
    let lines = [
        t("drill-export-title"),
        format!("{}  {drive}", t("vault-id")),
        format!("{}  {id}", t("agent-plan-id")),
        format!("{}  {destination}", t("destination")),
        format!("{}  {count}", t("drill-export-count")),
        format!("{}  {bytes}", t("drill-export-bytes")),
        t("drill-export-privacy"),
        t("drill-export-scope"),
        format!("{}  {hash}", t("drill-export-hash")),
    ];
    Ok((lines.join("\n"), hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drill_exports_require_one_destination_and_a_terminal() -> Result<()> {
        for args in [
            vec!["check", "sample", "--save-report"],
            vec!["check", "--no-repair", "--report-to", "/tmp"],
            vec!["check", "--drill", "--save-report", "--report-to", "/tmp"],
            vec!["check", "--drill", "--save-report", "--quick"],
        ] {
            assert!(Options::try_parse_from(std::iter::once("rlq").chain(args)).is_err());
        }
        for flag in ["--yes", "--permanently", "--dry-run", "--json"] {
            let options = Options::try_parse_from([
                "rlq",
                "--vault",
                "/vault",
                "check",
                "--drill",
                "--save-report",
                flag,
            ])
            .map_err(|_| Fault::Invalid)?;
            assert!(matches!(export(options, true), Err(Fault::Invalid)));
        }
        let options = Options::try_parse_from([
            "rlq",
            "--vault",
            "/vault",
            "check",
            "--drill",
            "--report-to",
            "/tmp",
        ])
        .map_err(|_| Fault::Invalid)?;
        assert!(matches!(export(options, false), Err(Fault::Restricted)));
        Ok(())
    }

    #[test]
    fn review_shows_exact_path_and_refuses_mismatched_scope() -> Result<()> {
        let id = "019246fc-8dd0-7a40-8c0e-b878580cd080";
        let drive = "019246fc-8dd0-7a40-8c0e-b878580cd081";
        let vault = Path::new("/vault");
        let destination = Path::new("/output\n\u{202e}archive");
        let mut plan = json!({"id":id,"vault_id":drive,"folder":format!("drill-{id}"),
            "hash":"b".repeat(64),"bytes":2345,"external":true});
        let (summary, hash) = proposal(&plan, 3, vault, Some(destination))?;
        assert!(!summary.contains(&t("drill-incomplete")));
        assert!(summary.contains(&t("drill-export-scope")));
        assert!(summary.contains(&format!(r#""/output\n\u202earchive/drill-{id}""#)));
        assert!(summary.contains(drive) && summary.contains("2345") && summary.ends_with(hash));
        assert!(proposal(&plan, 3, vault, None).is_err());
        *plan.get_mut("external").ok_or(Fault::Invalid)? = json!(false);
        assert!(
            proposal(&plan, 3, vault, None)?
                .0
                .contains(&format!("/vault/drill-{id}"))
        );
        *plan.get_mut("folder").ok_or(Fault::Invalid)? = json!("../escape");
        assert!(proposal(&plan, 3, vault, None).is_err());
        Ok(())
    }
}
