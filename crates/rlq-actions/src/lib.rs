#![forbid(unsafe_code)]
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use rlq_engine::supervision::import_probe_exit;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use rlq_engine::supervision::network_probe_exit;
#[cfg(target_os = "macos")]
pub use rlq_engine::supervision::quantizer_probe_exit;
mod locale;
pub use locale::{history_date, model_count, translate};
pub enum Message {
    Start,
    Help,
    Invalid,
    Version,
}
pub fn english(message: Message) -> Option<String> {
    locale::fixed_english(match message {
        Message::Start => "start",
        Message::Help => "help",
        Message::Invalid => "invalid",
        Message::Version => "version",
    })
}
mod ask;
pub use ask::*;
mod contract;
pub use contract::*;
#[cfg(unix)]
mod local;
#[cfg(unix)]
pub use local::*;

pub fn archive_name(path: &str) -> Result<String> {
    Ok(rlq_vault::paths::slug(
        std::path::Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Fault::Invalid)?,
    ))
}
pub fn default_home() -> Result<std::path::PathBuf> {
    Ok(directories::BaseDirs::new()
        .ok_or(Fault::Invalid)?
        .config_dir()
        .join("reliquary-ai"))
}

#[cfg(any(unix, feature = "https"))]
mod catalogue;
#[cfg(feature = "https")]
mod licences;
#[cfg(feature = "https")]
mod remote;

/// A public lookup has no local storage or credential requirements.
pub fn search_public(term: &str, offline: bool) -> Result<Search> {
    #[cfg(feature = "https")]
    {
        crate::remote::search(term, offline)
    }
    #[cfg(not(feature = "https"))]
    {
        let _ = (term, offline);
        Err(Fault::Offline)
    }
}

#[cfg(feature = "https")]
pub fn transfer_cancellation() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    rlq_source::hub::cancellation()
}

/// Bind one credential source to an approval. Never fall back on invalid input.
pub fn select_cached_token(allowed: bool) -> bool {
    allowed && std::env::var_os("HF_TOKEN").is_none()
}

pub fn display_time(seconds: i64) -> Option<String> {
    jiff::Timestamp::from_second(seconds)
        .ok()
        .map(|stamp| stamp.to_string())
}

/// Fixed route map for the private chat transport. No file lookup.
pub fn chat_asset(route: &str) -> Option<(&'static str, String)> {
    match route {
        "/chat.js" => Some((
            "text/javascript; charset=utf-8",
            include_str!("../chat/chat.js").into(),
        )),
        "/chat.css" => Some((
            "text/css; charset=utf-8",
            include_str!("../chat/chat.css").into(),
        )),
        "/" => {
            let mut page = include_str!("../chat/index.html").to_owned();
            for key in [
                "chat-title",
                "chat-close",
                "ollama-chat-closed",
                "chat-input",
                "chat-invalid-prompt",
                "chat-send",
                "chat-clear",
                "chat-failure",
                "chat-limit",
                "chat-save-limit",
                "chat-save-risk",
                "chat-request-save",
                "chat-review-save",
                "terminal-saved",
                "chat-save-uncertain",
            ] {
                let escaped = translate(key)?
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                page = page.replace(&format!("{{{{{key}}}}}"), &escaped);
            }
            Some(("text/html; charset=utf-8", page))
        }
        _ => None,
    }
}
#[test]
fn f24_fixed_assets() {
    assert!(
        chat_asset("/").is_some_and(|(_, html)| !html.contains("{{") && !html.contains("https:"))
    );
    assert!(chat_asset("/../chat.js").is_none());
}

/// Bind only the embedded assets. The owner must privately deliver the
/// one-time link and supply an independently authorized inference backend.
#[cfg(feature = "https")]
pub async fn browser_chat(model: &str) -> std::io::Result<rlq_engine::chat::http::Browser> {
    rlq_engine::chat::http::Browser::bind(model, chat_asset).await
}
pub mod brain;
mod terminal_chat;
pub use terminal_chat::{SaveTranscript, terminal_chat};

#[cfg(windows)]
pub fn verify_programs(
    root: std::path::PathBuf,
    evidence: std::path::PathBuf,
    signer: &str,
) -> Result<rlq_vault::kit::programs::Observation> {
    rlq_vault::kit::programs::verify(&root, &evidence, signer).map_err(media_error)
}

#[cfg(any(unix, windows))]
fn media_error(error: rlq_vault::fsx::Failure) -> Fault {
    error
        .storage_issue()
        .map_or(Fault::UnknownIdentity, Fault::StorageIssue)
}

#[cfg(any(unix, windows))]
#[test]
fn unreadable_media_is_distinct_from_unconfirmed_evidence() {
    use rlq_vault::fsx::Failure;
    use std::io::ErrorKind;
    for kind in [
        ErrorKind::InvalidData,
        ErrorKind::InvalidInput,
        ErrorKind::NotFound,
    ] {
        assert_eq!(media_error(Failure::io(kind)), Fault::UnknownIdentity);
    }
    // EIO on supported Unix targets and ERROR_IO_DEVICE on Windows.
    let code = if cfg!(windows) { 1117 } else { 5 };
    let failure = std::io::Error::from_raw_os_error(code);
    let error = media_error(failure.into());
    assert_eq!(error, Fault::StorageIssue(StorageIssue::DeviceIo));
    assert_eq!(error.status(), (6, "CHECK_INCOMPLETE"));
    assert_eq!(
        media_error(Failure::io(ErrorKind::PermissionDenied)),
        Fault::StorageIssue(StorageIssue::Permission)
    );
}

#[cfg(any(unix, windows))]
fn evidence_error(e: rlq_vault::fsx::Failure) -> Fault {
    if e.0 == std::io::ErrorKind::InvalidData {
        Fault::Damage
    } else {
        e.into()
    }
}

#[cfg(any(unix, windows))]
fn export_path(folder: &str) -> Result<&std::path::Path> {
    let path = std::path::Path::new(folder);
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(Fault::Invalid);
    }
    Ok(path)
}
#[cfg(any(unix, windows))]
pub fn verify_evidence(folder: &str) -> Result<serde_json::Value> {
    verify_evidence_against(folder, None)
}

/// Compare the exact exported identity bytes without establishing local trust.
#[cfg(any(unix, windows))]
pub fn verify_evidence_against(folder: &str, expected: Option<&str>) -> Result<serde_json::Value> {
    if let Some(hash) = expected {
        validate_identity_digest(hash)?;
    }
    let (pin, identity_sha256) =
        rlq_vault::verify_export(export_path(folder)?).map_err(evidence_error)?;
    if expected.is_some_and(|hash| hash != identity_sha256) {
        return Err(Fault::Altered);
    }
    let mut report = serde_json::json!({"pin":pin,"identity_sha256":identity_sha256,"signature_valid":true,"identity_confirmed":false});
    if expected.is_some() {
        report
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("reference_matches".into(), true.into());
    }
    Ok(report)
}

#[cfg(any(unix, windows))]
fn validate_identity_digest(identity_sha256: &str) -> Result<()> {
    if identity_sha256.len() != 64
        || !identity_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

/// Advisory allocation only. No profile, model inspection or destination access.
#[cfg(any(unix, windows))]
pub fn estimate_recovery(
    folder: &str,
    expected: &str,
    allocation_unit: &str,
) -> Result<serde_json::Value> {
    validate_identity_digest(expected)?;
    let unit = allocation_unit.parse::<u64>().map_err(|_| Fault::Invalid)?;
    if unit == 0 || unit.to_string() != allocation_unit {
        return Err(Fault::Invalid);
    }
    let estimate =
        rlq_vault::estimate_restore(export_path(folder)?, expected, unit).map_err(|e| {
            if e.capacity_limit() {
                Fault::Invalid
            } else {
                evidence_error(e)
            }
        })?;
    Ok(serde_json::json!({
        "reference_matches": true,
        "allocation_unit": estimate.unit(),
        "payload_bytes": estimate.payload_bytes(),
        "peak_bytes": estimate.peak_bytes(),
        "reserve_bytes": estimate.required_bytes() - estimate.peak_bytes(),
        "required_bytes": estimate.required_bytes(),
        "advisory_only": true,
        "destination_checked": false,
        "recoverability_checked": false
    }))
}

#[cfg(any(unix, windows))]
pub fn independent_check(
    model: &str,
    evidence: &str,
    expected: Option<&str>,
) -> Result<serde_json::Value> {
    let model = export_path(model)?;
    let evidence = export_path(evidence)?;
    if model.starts_with(evidence) || evidence.starts_with(model) {
        return Err(Fault::Invalid);
    }
    #[cfg(unix)]
    local::separate(model, evidence)?;
    if let Some(hash) = expected {
        validate_identity_digest(hash)?;
    }
    let (c, external, identity_sha256) =
        rlq_vault::verify_model(model, evidence, expected).map_err(evidence_error)?;
    independent_report(&c, external, &identity_sha256)
}

/// Measure the remaining shortage across copies. Donor coverage cannot
/// change the integrity or trust result for the primary model.
#[cfg(any(unix, windows))]
pub fn independent_check_with_donors(
    model: &str,
    evidence: &str,
    expected: &str,
    donors: &[String],
) -> Result<serde_json::Value> {
    independent_group(model, evidence, expected, donors, false, None)
}

/// Verify indexed data blocks, reconstructing missing blocks in memory only.
#[cfg(any(unix, windows))]
pub fn independent_recovery_test(
    model: &str,
    evidence: &str,
    expected: &str,
    donors: &[String],
) -> Result<serde_json::Value> {
    independent_group(model, evidence, expected, donors, true, None)
}

/// Resolve one model UUID in a connected vault without a local profile.
#[cfg(any(unix, windows))]
pub fn independent_vault_check(
    vault: &str,
    model: &str,
    evidence: &str,
    expected: &str,
    donors: &[String],
    trial: bool,
) -> Result<serde_json::Value> {
    independent_vault_group(vault, model, evidence, expected, donors, &[], trial)
}

/// Verify one signed model with explicit sealed folders and/or vault roots.
#[cfg(any(unix, windows))]
pub fn independent_vault_group(
    vault: &str,
    model: &str,
    evidence: &str,
    expected: &str,
    donors: &[String],
    donor_vaults: &[String],
    trial: bool,
) -> Result<serde_json::Value> {
    rlq_vault::records::id(model).map_err(|_| Fault::Invalid)?;
    independent_group(
        model,
        evidence,
        expected,
        donors,
        trial,
        Some((vault, donor_vaults)),
    )
}

#[cfg(any(unix, windows))]
fn independent_group(
    model: &str,
    evidence: &str,
    expected: &str,
    donors: &[String],
    trial: bool,
    vault: Option<(&str, &[String])>,
) -> Result<serde_json::Value> {
    let (primary, peers) = vault.unwrap_or((model, &[]));
    let count = donors.len().saturating_add(peers.len());
    if count > 32 || (vault.is_none() && !trial && donors.is_empty()) {
        return Err(Fault::Invalid);
    }
    validate_identity_digest(expected)?;
    let root = export_path(primary)?;
    let evidence = export_path(evidence)?;
    let mut paths = vec![root];
    for path in
        std::iter::once(Ok(evidence)).chain(donors.iter().chain(peers).map(|d| export_path(d)))
    {
        let path = path?;
        if paths
            .iter()
            .any(|p| p.starts_with(path) || path.starts_with(p))
        {
            return Err(Fault::Invalid);
        }
        paths.push(path);
    }
    let (donors, peers) = paths
        .get(2..)
        .and_then(|paths| paths.split_at_checked(donors.len()))
        .ok_or(Fault::Invalid)?;
    let (check, external, windows, reconstructed) = if trial || vault.is_some() {
        let result = if vault.is_some() {
            let drive = rlq_vault::inventory_unconfirmed(root).map_err(evidence_error)?;
            if !drive
                .records()
                .iter()
                .any(|entry| entry.pin.model.to_string() == model)
            {
                return Err(Fault::Missing);
            }
            let vaults = peers
                .iter()
                .map(|path| rlq_vault::inventory_unconfirmed(path).map_err(evidence_error))
                .collect::<Result<Vec<_>>>()?;
            drive.verify_evidence_with_vaults(model, evidence, expected, donors, &vaults, trial)
        } else {
            rlq_vault::test_recovery(root, evidence, expected, donors)
        }
        .map_err(evidence_error)?;
        (
            result.check,
            result.external,
            result.shortages,
            result.reconstructed_blocks,
        )
    } else {
        let (check, external, windows) =
            rlq_vault::verify_with_donors(root, evidence, expected, donors)
                .map_err(evidence_error)?;
        (check, external, windows, None)
    };
    let missing = windows.iter().try_fold(0u64, |sum, row| {
        sum.checked_add(row.blocks).ok_or(Fault::Invalid)
    })?;
    let mut report = independent_report(&check, external, expected)?;
    let fields = report.as_object_mut().ok_or(Fault::Invalid)?;
    if count != 0 {
        fields.insert(
            "donor_coverage".into(),
            serde_json::json!({"donors":count,"missing_blocks":missing,"deficit_windows":windows}),
        );
    }
    if trial {
        fields.insert(
            "recovery_test".into(),
            serde_json::json!({
                "blocks_verified": reconstructed.is_some(),
                "reconstructed_blocks": reconstructed
            }),
        );
    }
    Ok(report)
}

#[cfg(any(unix, windows))]
fn independent_report(
    c: &rlq_vault::Check,
    external: bool,
    identity_sha256: &str,
) -> Result<serde_json::Value> {
    let mut report = standalone_report(c, external);
    let fields = report.as_object_mut().ok_or(Fault::Invalid)?;
    fields.insert("identity_sha256".into(), identity_sha256.into());
    fields.insert("intact".into(), c.intact().into());
    Ok(report)
}

#[cfg(any(unix, windows))]
pub fn inspect_unconfirmed_model(model: &str) -> Result<serde_json::Value> {
    let c = rlq_vault::inspect_model(export_path(model)?).map_err(|e| {
        if e.0 == std::io::ErrorKind::Unsupported && e.2.is_none() {
            Fault::Unsupported
        } else {
            evidence_error(e)
        }
    })?;
    let mut report = standalone_report(&c, false);
    let fields = report.as_object_mut().ok_or(Fault::Invalid)?;
    fields.insert("identity_confirmed".into(), false.into());
    fields.insert("intact".into(), false.into());
    fields.insert("integrity_matches".into(), c.integrity_matches().into());
    Ok(report)
}

#[cfg(any(unix, windows))]
fn standalone_report(c: &rlq_vault::Check, external: bool) -> serde_json::Value {
    let indexed = external || c.report.index_valid.contains(&true);
    serde_json::json!({
        "pin":c.pin,
        "altered":c.replicas.contains(&rlq_vault::inspect::Replica::Altered),
        "index_valid":c.report.index_valid,"external_index":external,
        "seal_issues":seal_issues(c, indexed),
        "affected_files":affected_files(c),
        "omitted_files":c.report.omitted_files,
        "unexpected_files":c.report.extra,
        "differing_files":c.report.differing_files,
        "damaged_blocks":indexed.then_some(c.report.damaged_blocks),
        "repair_blocks_damaged":indexed.then_some(c.report.damaged_recovery),
        "deficit_windows":indexed.then_some(&c.report.deficit_windows),
        "deficit":indexed.then_some(c.report.deficit)
    })
}

/// A UUID selector must never fall back to an unrelated display name,
/// even after removal of the original model. Only suggest canonical IDs.
pub fn select_model(models: &[Model], selector: &str) -> Result<String> {
    let by_id = rlq_vault::records::id(selector).is_ok();
    let mut ids = Vec::new();
    for m in models {
        if (by_id && m.id == selector) || (!by_id && m.name == selector) {
            rlq_vault::records::id(&m.id).map_err(|_| Fault::Damage)?;
            ids.push(m.id.clone());
        }
    }
    ids.sort();
    if ids.windows(2).any(|pair| pair.first() == pair.last()) {
        return Err(Fault::Damage);
    }
    match ids.len() {
        0 => Err(Fault::Missing),
        1 => ids.pop().ok_or(Fault::Missing),
        _ => Err(Fault::ModelAmbiguous(ids)),
    }
}

impl From<&rlq_vault::records::FileSummary> for FileEvidence {
    fn from(summary: &rlq_vault::records::FileSummary) -> Self {
        Self {
            files: summary.files,
            matched: summary.matched,
            purpose: summary.purpose.clone(),
            missing: summary.missing,
            incomplete_chat: summary.incomplete_chat,
        }
    }
}

/// Read only signed metadata on a connected drive, without any local trust.
#[cfg(any(unix, windows))]
pub fn portable_list(path: &std::path::Path, selector: Option<&str>) -> Result<serde_json::Value> {
    let (drive, mut models) = connected(path)?;
    if drive.records().iter().any(|r| r.altered) {
        return Err(Fault::Altered);
    }
    let signer = drive.signer();
    let selected = selector
        .map(|query| select_model(&models, query))
        .transpose()?;
    let evidence = drive
        .records()
        .iter()
        .map(|record| (record.pin.model.to_string(), &record.summary))
        .filter(|(id, _)| selected.as_ref().is_none_or(|wanted| wanted == id))
        .map(|(id, summary)| (id, FileEvidence::from(summary)))
        .collect::<std::collections::BTreeMap<_, _>>();
    if let Some(id) = selected {
        models.retain(|m| m.id == id);
    }
    let staging = drive.staging_report().map_err(evidence_error)?;
    let journal = JournalReport::from(drive.journal_health().map_err(evidence_error)?);
    Ok(
        serde_json::json!({"models":models, "journal":journal, "staging":staging, "unconfirmed_fingerprint":signer, "offline":false,
        "metadata_only":true, "evidence":evidence, "protection":[]}),
    )
}

#[cfg(any(unix, windows))]
mod portable_engines;
#[cfg(any(unix, windows))]
pub use portable_engines::{portable_open, portable_verified_engines};

/// List recognized runtime folders without reading payloads or granting trust.
#[cfg(any(unix, windows))]
pub fn portable_engines(path: &std::path::Path) -> Result<serde_json::Value> {
    use rlq_engine::release::{EXTRA, STANDARD, stable_tag};
    use serde_json::json;

    let path = export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let folders = rlq_vault::engine_folders(path, stable_tag, |name| {
        STANDARD.iter().chain(EXTRA).any(|(id, _)| *id == name)
    })
    .map_err(evidence_error)?;
    let versions = folders
        .into_iter()
        .map(|(version, (directories, source_present))| {
            json!({
                "version": version, "directories": directories,
                "source_present": source_present, "verified": false
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "engine_versions": versions, "checked_online": false, "metadata_only": true, "execution": false
    }))
}

#[cfg(any(unix, windows))]
mod fit;
#[cfg(any(unix, windows))]
mod kits;
#[cfg(any(unix, windows))]
pub use fit::{SuppliedDevice, portable_fit};
#[cfg(any(unix, windows))]
pub use kits::portable_kits;

#[cfg(any(unix, windows))]
fn unconfirmed_model(m: &rlq_vault::ListedRecord) -> Model {
    Model {
        id: m.pin.model.to_string(),
        name: m.slug.clone(),
        location: m.location.clone(),
        content_id: m.pin.content.clone(),
        total_bytes: m.bytes,
        confirmed: false,
    }
}

#[cfg(any(unix, windows))]
fn connected(path: &std::path::Path) -> Result<(rlq_vault::Connected, Vec<Model>)> {
    export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let drive = rlq_vault::inventory_unconfirmed(path).map_err(evidence_error)?;
    let models = drive.records().iter().map(unconfirmed_model).collect();
    Ok((drive, models))
}

#[cfg(any(unix, windows))]
fn selected_record(
    path: &std::path::Path,
    selector: &str,
) -> Result<(rlq_vault::Connected, Model)> {
    let (drive, models) = connected(path)?;
    let id = select_model(&models, selector)?;
    let model = models
        .into_iter()
        .find(|m| m.id == id)
        .ok_or(Fault::Missing)?;
    Ok((drive, model))
}

#[cfg(any(unix, windows))]
impl RunCheck {
    fn failed(model_id: String) -> Self {
        Self {
            inputs: None,
            drive_read: None,
            measurement: None,
            runtime: None,
            model_id,
            status: RunStatus::FailedVerification,
            execution: false,
            history: false,
        }
    }
}

/// Render each relevant instruction once, in priority order. Only bundled
/// text can reach the report, even if an outcome has an unknown status.
pub fn drill_next_steps(outcomes: &[serde_json::Value]) -> String {
    let mut lines = include_str!("../../../locales/en/drill-next.txt").lines();
    let title = lines.next().unwrap_or_default();
    let mut steps = String::new();
    for (key, instruction) in lines.filter_map(|line| line.split_once('=')) {
        if outcomes
            .iter()
            .any(|row| row.get("status").and_then(serde_json::Value::as_str) == Some(key))
        {
            if steps.is_empty() {
                steps.push_str(title);
            }
            steps.push_str("\n- ");
            steps.push_str(instruction);
        }
    }
    steps
}

#[test]
fn drill_steps_cover_each_status_once_without_copying_unknown_text() {
    use RunStatus::*;
    use serde_json::json;
    let mut rows = vec![
        json!({"status":"unknown\n/private/path"}),
        json!({"status":null}),
    ];
    assert!(drill_next_steps(&rows).is_empty());
    for status in [
        FailedVerification,
        IdentityUnconfirmed,
        ArchiveOnly,
        Incomplete,
        TooLarge,
        Unsupported,
        MissingRuntime,
        RuntimeChecksPending,
        RuntimeVerificationFailed,
        ChatFailed,
    ] {
        let row = json!({"status":status,"model_id":"/private/path"});
        let one = drill_next_steps(std::slice::from_ref(&row));
        assert_eq!(one.lines().count(), 2);
        assert_eq!(drill_next_steps(&[row.clone(), row.clone()]), one);
        rows.push(row);
    }
    let all = drill_next_steps(&rows);
    assert_eq!(
        all.lines().collect::<std::collections::BTreeSet<_>>().len(),
        11
    );
    assert!(!all.contains("/private/path"));
    rows.reverse();
    assert_eq!(drill_next_steps(&rows), all);
}

#[cfg(any(unix, windows))]
impl Drill {
    fn offline_report(
        mut outcomes: Vec<RunCheck>,
        before: std::result::Result<Vec<String>, rlq_vault::fsx::Failure>,
        after: std::result::Result<Vec<String>, rlq_vault::fsx::Failure>,
    ) -> Self {
        let recovery_kit = match (before, after) {
            (Ok(a), Ok(b)) if a == b && a.is_empty() => RecoveryKitStatus::Missing,
            (Ok(a), Ok(b)) if a == b => RecoveryKitStatus::Unverified,
            _ => RecoveryKitStatus::Unreadable,
        };
        outcomes.sort_by(|a, b| a.model_id.cmp(&b.model_id));
        let isolation = rlq_engine::isolation::Evidence::untested(true);
        let protection = isolation.protection();
        Self {
            recovery_kit,
            offline: isolation.application_offline,
            isolation_verified: protection == rlq_engine::isolation::Protection::Enforced,
            isolation,
            protection,
            capability_passes: 0,
            outcomes,
        }
    }
}

/// Read all signed model contents without consulting a profile or starting a runtime.
#[cfg(any(unix, windows))]
pub fn portable_drill(path: &std::path::Path) -> Result<Drill> {
    export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let drive = rlq_vault::inventory_unconfirmed(path).map_err(evidence_error)?;
    let before = drive.recovery_ids();
    let matches = drive.visit_checks(|_, _| {}).map_err(evidence_error)?;
    let outcomes = drive
        .records()
        .iter()
        .map(|entry| {
            let mut row = RunCheck::failed(entry.pin.model.to_string());
            if matches.contains(&row.model_id) {
                row.status = RunStatus::IdentityUnconfirmed;
            }
            row
        })
        .collect();
    let after = drive.recovery_ids();
    drive.verify().map_err(evidence_error)?;
    Ok(Drill::offline_report(outcomes, before, after))
}

#[cfg(any(unix, windows))]
pub fn portable_quick(path: &std::path::Path, selector: &str) -> Result<QuickInspection> {
    let (drive, model) = selected_record(path, selector)?;
    let complete = drive.quick_complete(&model.id).map_err(evidence_error)?;
    Ok(QuickInspection {
        status: if complete {
            Health::Unconfirmed
        } else {
            Health::Changed
        },
        model,
        quick: true,
        complete,
        incomplete_scan: false,
        unchanged: None,
        last_full: None,
    })
}

/// Inspect every live model without consulting local trust or writing history.
/// A failed read or inventory recheck invalidates the entire report.
#[cfg(any(unix, windows))]
pub fn portable_inspect_all(path: &std::path::Path) -> Result<InspectionReport> {
    export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let drive = rlq_vault::inventory_unconfirmed(path).map_err(evidence_error)?;
    let mut checks = Vec::new();
    checks
        .try_reserve_exact(drive.records().len())
        .map_err(|_| Fault::Storage)?;
    drive
        .visit_stable_checks(|entry, check| {
            checks.push(inspection(unconfirmed_model(entry), &check));
        })
        .map_err(evidence_error)?;
    InspectionReport::new(checks)
}

#[cfg(any(unix, windows))]
pub fn portable_inspect(path: &std::path::Path, selector: &str) -> Result<Inspection> {
    let (drive, model) = selected_record(path, selector)?;
    let check = drive.inspect(&model.id).map_err(evidence_error)?;
    Ok(inspection(model, &check))
}

#[cfg(any(unix, windows))]
fn seal_issues(c: &rlq_vault::Check, indexed: bool) -> Vec<SealIssue> {
    use rlq_vault::inspect::{RECOVERY, Replica};
    let mut issues = Vec::new();
    for (path, state) in [
        "model.json",
        "model.json.sig",
        "repair/model.json.copy",
        "repair/model.json.sig.copy",
    ]
    .into_iter()
    .zip(c.replicas)
    {
        let status = match state {
            Replica::Valid => continue,
            Replica::Absent => SealStatus::Missing,
            Replica::Altered => SealStatus::Altered,
        };
        issues.push(SealIssue { path, status });
    }
    let r = &c.report;
    let [primary, backup] = r.index_valid;
    for (path, valid) in [
        ("SHA256SUMS", r.sums_match),
        ("repair/index.bin", primary),
        ("repair/index.copy.bin", backup),
    ] {
        if !valid {
            issues.push(SealIssue {
                path,
                status: SealStatus::Failed,
            });
        }
    }
    if r.recovery_length_changed || r.damaged_recovery > 0 {
        issues.push(SealIssue {
            path: RECOVERY,
            status: SealStatus::Failed,
        });
    } else if !indexed {
        issues.push(SealIssue {
            path: RECOVERY,
            status: SealStatus::Unverified,
        });
    }
    issues
}

#[cfg(any(unix, windows))]
fn affected_files(c: &rlq_vault::Check) -> Vec<AffectedFile> {
    c.report
        .affected_files
        .iter()
        .map(|f| AffectedFile {
            path: f.path.clone(),
            expected_bytes: f.expected_bytes,
            actual_bytes: f.actual_bytes,
            reason: match f.actual_bytes {
                None => FileReason::Missing,
                Some(n) if n < f.expected_bytes => FileReason::Short,
                Some(n) if n > f.expected_bytes => FileReason::Long,
                Some(_) => FileReason::Changed,
            },
        })
        .collect()
}

#[cfg(any(unix, windows))]
fn check_repair_inputs(c: &rlq_vault::Check) -> Result<()> {
    if c.replicas.contains(&rlq_vault::inspect::Replica::Altered) {
        return Err(Fault::Damage);
    }
    if !c.report.identity_confirmed {
        return Err(Fault::UnknownIdentity);
    }
    if c.report.long_files != 0 {
        return Err(Fault::LongFiles);
    }
    if c.report.deficit != 0
        || c.report.extra
        || (!c.report.index_valid.contains(&true)
            && (c.report.differing_files > 0 || c.report.lengths_changed > 0))
    {
        return Err(Fault::Damage);
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn inspection(model: Model, c: &rlq_vault::Check) -> Inspection {
    let indexed = c.report.index_valid.contains(&true);
    Inspection {
        seal_issues: seal_issues(c, indexed),
        index_valid: c.report.index_valid,
        repair_candidate: cfg!(unix) && !c.intact() && check_repair_inputs(c).is_ok(),
        affected_files: affected_files(c),
        omitted_files: c.report.omitted_files,
        unexpected_files: c.report.extra,
        vault_id: c.pin.vault.to_string(),
        fingerprint: c.pin.fingerprint.clone(),
        record_sha256: c.pin.record.clone(),
        integrity_matches: c.integrity_matches(),
        model,
        intact: c.intact(),
        damaged_blocks: indexed.then_some(c.report.damaged_blocks),
        missing_blocks: indexed.then_some(c.report.deficit),
        long_files: c.report.long_files,
        altered: c.replicas.contains(&rlq_vault::inspect::Replica::Altered),
        lengths_changed: c.report.lengths_changed,
        repair_blocks_damaged: indexed.then_some(c.report.damaged_recovery),
    }
}
