use super::*;

pub(super) fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.2} MB", bytes as f64 / 1e6)
    } else {
        format!("{} B", bytes)
    }
}
fn field(rows: &mut Vec<String>, label: &str, value: &str) {
    rows.push(format!("{}  {}", t(label), safe(value)));
}
fn licence(rows: &mut Vec<String>, label: Option<&str>, review: Option<&LicenceReview>) {
    if let Some(label) = label {
        field(rows, "licence-id", label);
    }
    if let Some(review) = review
        && let Some(link) = &review.reference
    {
        rows.push(safe(&review.summary));
        field(rows, "licence-reference", link);
        rows.push(t("licence-check"));
    } else {
        rows.push(t("unknown-licence"));
    }
}

fn omissions(rows: &mut Vec<String>, excluded: &[(String, u64, String)]) {
    field(rows, "omitted-files", &excluded.len().to_string());
    let mut groups = std::collections::BTreeMap::new();
    for (_, bytes, reason) in excluded {
        let key = match reason.as_str() {
            "excluded" => "omit-excluded",
            "unselected" => "omit-unselected",
            "redundant" => "omit-redundant",
            "other_variant_or_optional" => "omit-other",
            _ => "omit-unknown",
        };
        let (count, total) = groups.entry(key).or_insert((0usize, 0u128));
        *count += 1;
        *total += u128::from(*bytes);
    }
    for (key, (count, total)) in groups {
        let bytes = u64::try_from(total)
            .map(size)
            .unwrap_or_else(|_| format!("{total} B"));
        field(rows, key, &format!("{count}  {bytes}"));
    }
}
fn goal(rows: &mut Vec<String>, model: &str, count: Option<u32>) {
    field(rows, "model-name", model);
    if let Some(n) = count {
        field(rows, "copy-goal", &n.to_string());
    } else {
        rows.push(t("clear-goal"));
    }
    rows.push(t("goal-risk"));
}
fn show_default(rows: &mut Vec<String>, value: &Option<String>) {
    if let Some(id) = value {
        field(rows, "vault-id", id)
    } else {
        rows.push(t("clear-default"))
    }
}
pub(super) fn engine_removal_warnings(p: &Plan, release: bool) -> Vec<String> {
    let mut warnings = vec![t("engine-remove-risk")];
    if !p.dependent_kits.is_empty() {
        warnings.push(t("engine-kit-risk"));
        for target in &p.dependent_kits {
            field(&mut warnings, "engine-kit-dependent", target);
        }
    }
    if release {
        warnings.push(t("engine-release-risk"));
    }
    warnings
}
pub(super) fn kit_removal_warnings(p: &Plan) -> Vec<String> {
    let mut warnings = vec![t("kit-remove-risk")];
    if let Some(removal) = &p.kit_removal {
        if removal.staged {
            warnings.push(t("kit-remove-cleanup"));
        }
        if removal.last {
            warnings.push(t("kit-remove-last"));
        }
    }
    warnings
}
fn summary(p: &Plan) -> String {
    let mut rows = vec![match &p.inverse {
        Some(Inverse::DefaultVault { .. }) => t("undo-default"),
        Some(Inverse::ChatHistory { .. }) => t("undo-chat-history"),
        Some(Inverse::GatewayPort { .. }) => t("undo-port"),
        Some(Inverse::GatewayIdle { .. }) => t("undo-idle"),
        Some(Inverse::Added { .. }) => t("undo-added"),
        Some(Inverse::CopyGoal { .. }) => t("undo-goal"),
        Some(Inverse::Priority { .. }) => t("undo-priority"),
        None if matches!(&p.input, Input::Add { kind, .. } if kind == "folder-chat") => {
            t("plan-add-chat")
        }
        None if matches!(&p.input, Input::Copy {from, ..} if !from.is_empty())
            && p.backup
                .as_ref()
                .is_some_and(|b| b.mode == CopyMode::Create) =>
        {
            t("rescue-new")
        }
        None => t(&format!("plan-{}", p.input.id().replace('.', "-"))),
    }];
    field(&mut rows, "destination", &p.destination);
    match &p.input {
        Input::RemoveKit { id, signer } => {
            if let Some(vault) = &p.vault_id {
                field(&mut rows, "vault-id", vault);
            }
            field(&mut rows, "kit-remove-signer", signer);
            field(&mut rows, "selected-files", &p.files.len().to_string());
            for file in &p.files {
                field(&mut rows, "kit-remove-file", &file.path);
                field(&mut rows, "kit-remove-bytes", &file.size.to_string());
                field(&mut rows, "repair-stream-hash", &file.sha256);
            }
            rows.extend(kit_removal_warnings(p));
            field(&mut rows, "confirmation-id", id);
        }
        Input::DiscardRepair { job } => {
            rows.push(t("repair-discard-risk"));
            field(&mut rows, "confirmation-id", job);
            field(&mut rows, "selected-files", &p.files.len().to_string());
            for file in &p.files {
                field(&mut rows, "repair-stream-file", &file.path);
                field(&mut rows, "delete-size", &size(file.size));
                field(&mut rows, "repair-stream-hash", &file.sha256);
            }
        }
        Input::FinishDeletion { model } if p.clears_deletion_hint() => {
            rows.push(t("model-cleanup-absent"));
            field(&mut rows, "confirmation-id", model);
        }
        Input::FinishDeletion { model } => {
            rows.push(t("model-cleanup"));
            field(&mut rows, "delete-id", model);
            field(&mut rows, "selected-files", &p.files.len().to_string());
            if let Some(bytes) = p.files.iter().try_fold(0u64, |n, f| n.checked_add(f.size)) {
                field(&mut rows, "delete-size", &size(bytes));
            }
            rows.push(t("permanent-risk"));
            field(&mut rows, "confirmation-id", model);
        }
        Input::RemoveEngine {
            version,
            signer,
            release_retention,
        } => {
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-signer", signer);
            field(&mut rows, "selected-files", &p.files.len().to_string());
            if let Some(bytes) = p.files.iter().try_fold(0u64, |n, f| n.checked_add(f.size)) {
                field(&mut rows, "engine-remove-size", &size(bytes));
            }
            if p.destination
                .starts_with("VAULT/.reliquary/staging/remove-engine-")
            {
                rows.push(t("engine-cleanup"));
            }
            rows.extend(engine_removal_warnings(p, *release_retention));
            field(&mut rows, "confirmation-id", version);
        }
        Input::ExportEngineRecovery {
            version, signer, ..
        } => {
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-signer", signer);
            if let [file] = p.files.as_slice() {
                field(&mut rows, "engine-record-hash", &file.sha256);
            }
        }
        Input::RepairEngine {
            version,
            signer,
            recovery_sha256,
        } => {
            if let Some(hash) = recovery_sha256 {
                field(&mut rows, "engine-record-hash", hash);
            }
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-signer", signer);
            for item in &p.engine_damage {
                field(&mut rows, "engine-target", &item.target);
                if item.intact {
                    rows.push(t("engine-intact"));
                } else {
                    field(&mut rows, "engine-blocks", &item.damaged_blocks.to_string());
                    field(
                        &mut rows,
                        "engine-parity",
                        &item.damaged_recovery.to_string(),
                    );
                    if !item.sums_match
                        || item.valid_indexes != [true, true]
                        || item.recovery_length_changed
                    {
                        rows.push(t("engine-metadata"));
                    }
                }
            }
        }
        Input::FetchEngine {
            resume_from,
            reused_archives,
            version,
            signer,
            commit,
            missing_digests,
            ..
        } => {
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-commit", commit);
            field(&mut rows, "engine-signer", signer);
            field(&mut rows, "download-size", &size(p.download_bytes));
            field(
                &mut rows,
                "engine-fetch-stage",
                &format!(".fetch-{}.partial", p.plan_id),
            );
            if let Some(name) = resume_from {
                field(&mut rows, "engine-fetch-prior", name);
                for file in reused_archives {
                    field(&mut rows, "engine-fetch-copy", file);
                }
            }
            field(
                &mut rows,
                "engine-fetch-origin",
                "github.com / codeload.github.com / release-assets.githubusercontent.com",
            );
            for item in &p.files {
                field(&mut rows, "engine-archive", &item.path);
                field(&mut rows, "engine-fetch-sha", &item.sha256);
            }
            for name in missing_digests {
                field(&mut rows, "engine-fetch-missing", name);
            }
        }
        Input::AddConversion {
            version,
            target,
            signer,
        } => {
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-target", target);
            field(&mut rows, "engine-signer", signer);
            for item in &p.files {
                field(&mut rows, "engine-archive", &item.path);
            }
        }
        Input::AddEngine {
            version,
            signer,
            commit,
            missing_digests,
            reuse_staged,
            staging,
            ..
        } => {
            if let Some(id) = &p.vault_id {
                field(&mut rows, "vault-id", id);
            }
            field(&mut rows, "engine-copy-bytes", &p.copy_bytes.to_string());
            field(&mut rows, "engine-peak-bytes", &p.peak_bytes.to_string());
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-commit", commit);
            if *reuse_staged {
                field(&mut rows, "engine-reuse", staging);
            }
            field(&mut rows, "engine-signer", signer);
            for item in &p.files {
                field(&mut rows, "engine-archive", &item.path);
            }
            for name in missing_digests {
                field(&mut rows, "engine-missing", name);
            }
        }
        Input::ImportOllama {
            model,
            version,
            context,
            ..
        } => {
            field(&mut rows, "ollama-import-model", model);
            if let Some(tokens) = context {
                field(&mut rows, "fit-context", &tokens.to_string());
            }
            field(&mut rows, "provider-tested-cli", version);
            rows.push(t("ollama-import-risk"));
        }
        Input::CacheEngine {
            version,
            target,
            signer,
            initialize,
            clear,
            finish_removal,
        } => {
            field(&mut rows, "engine-release", version);
            field(&mut rows, "engine-target", target);
            field(&mut rows, "engine-signer", signer);
            field(&mut rows, "selected-files", &p.files.len().to_string());
            if *initialize {
                rows.push(t("engine-cache-home"));
            }
            if *clear {
                rows.push(t(if *finish_removal {
                    "engine-finish-risk"
                } else {
                    "engine-clear-risk"
                }));
                if let Ok(id) = p.confirmation() {
                    field(&mut rows, "confirmation-id", id);
                }
            } else if p.copy_bytes == 0 {
                rows.push(t("cache-match"));
            }
        }
        Input::SaveChat => rows.push(t("chat-save-risk")),
        Input::ClearHistory | Input::RemoveChat { .. } => {
            if p.input == Input::ClearHistory {
                rows.push(t("clear-chats-risk"));
                rows.push(t("chat-select-hint"));
            } else {
                rows.push(t("remove-chat-risk"));
            }
            field(&mut rows, "selected-files", &p.files.len().to_string());
            for file in &p.files {
                let Some(name) = file.path.strip_prefix("chat-") else {
                    continue;
                };
                let (id, label) = if let Some(id) = name.strip_suffix(".json") {
                    (id, "chat-complete-id")
                } else if let Some(id) = name.strip_suffix(".partial") {
                    (id, "chat-partial-id")
                } else {
                    continue;
                };
                field(&mut rows, label, &format!("{id}  {} B", file.size));
            }
            let total = p.files.iter().fold(0u64, |n, f| n.saturating_add(f.size));
            field(&mut rows, "chat-total-size", &size(total));
            if let Ok(id) = p.confirmation() {
                field(&mut rows, "confirmation-id", id)
            }
        }
        Input::SaveComparison { blind, ranking } => {
            rows.push(t(if *blind {
                "compare-hidden"
            } else {
                "compare-identified"
            }));
            if !ranking.is_empty() {
                rows.push(text(&json!(ranking)))
            }
        }
        Input::InstallClient { registration } => {
            rows.push(text(&json!(registration)));
            if let Some(id) = &p.vault_id {
                field(&mut rows, "vault-id", id)
            }
            if let Some(v) = &registration.tested_version {
                field(&mut rows, "client-version", v)
            }
        }
        Input::Add {
            name,
            source,
            item,
            kind,
        } => {
            if kind == "folder" {
                rows.push(t("archive-only"));
            }
            field(&mut rows, "source", source);
            if let Some(item) = item {
                field(&mut rows, "model-name", item)
            }
            field(&mut rows, "saved-as", name);
        }
        Input::Web {
            between,
            limit,
            file,
            name,
            sha256,
            alternative,
            ..
        } => {
            if let Some(n) = limit {
                field(&mut rows, "rate-limit", n)
            }
            if let Some(n) = between {
                field(&mut rows, "rate-window", n)
            }
            if let Some(original) = alternative {
                field(&mut rows, "source", &original.repo);
                field(&mut rows, "revision", &original.revision);
                field(&mut rows, "source", &original.path);
                rows.push(t("alternative-risk"));
            }
            field(&mut rows, "source", file);
            field(&mut rows, "saved-as", name);
            field(&mut rows, "download-size", &size(p.download_bytes));
            if let Some(bytes) = p.web_retry_bytes {
                field(&mut rows, "retry-budget", &size(bytes));
            }
            if let Some(hash) = sha256 {
                field(&mut rows, "reference", hash);
            }
        }
        Input::Hub {
            repo,
            name,
            limit,
            between,
            ..
        } => {
            if let Some(n) = limit {
                field(&mut rows, "rate-limit", n)
            }
            if let Some(n) = between {
                field(&mut rows, "rate-window", n)
            }
            field(&mut rows, "source", repo);
            field(&mut rows, "saved-as", name);
        }
        Input::CopyGoal { model, copies } => goal(&mut rows, model, *copies),
        Input::Priority { model, high } => {
            field(&mut rows, "model-name", model);
            rows.push(t(if *high {
                "high-priority"
            } else {
                "normal-priority"
            }));
        }
        Input::CopyAll { .. } => {
            if let Some(item) = p.batch.first() {
                field(&mut rows, "source-id", &item.backup.source_vault);
            }
            for item in &p.batch {
                field(&mut rows, "model-name", &item.model.name);
                field(&mut rows, "copy-id", &item.model.id);
                rows.push(t(match item.backup.mode {
                    CopyMode::Create => "new-copy",
                    CopyMode::Repair => "refresh-copy",
                    CopyMode::Reconcile => "reconcile-copy",
                    CopyMode::Verified => "verified-copy",
                }));
                field(&mut rows, "copy-size", &size(item.copy_bytes));
            }
        }
        Input::Copy { model, from, .. } | Input::Restore { model, from, .. } => {
            field(&mut rows, "model-name", model);
            if let Some(backup) = &p.backup {
                field(&mut rows, "source-id", &backup.source_vault);
            }
            for source in from {
                field(&mut rows, "rescue-backup-path", source)
            }
            if let Input::Restore {
                evidence,
                identity_sha256,
                ..
            } = &p.input
            {
                if let Some(hash) = identity_sha256 {
                    field(&mut rows, "identity-sha256", hash);
                }
                field(&mut rows, "engine-signer", &p.private_context);
                field(&mut rows, "evidence", evidence);
            }
        }
        Input::Adopt {
            model,
            evidence,
            identity_sha256,
            ..
        } => {
            field(&mut rows, "copy-id", model);
            field(&mut rows, "evidence", evidence);
            field(&mut rows, "identity-sha256", identity_sha256);
            if let Some(vault) = &p.vault_id {
                field(&mut rows, "vault-id", vault);
            }
            if let Some(a) = &p.adoption {
                field(&mut rows, "source-id", &a.source_vault);
                field(&mut rows, "engine-signer", &a.fingerprint);
                field(&mut rows, "record-sha256", &a.record);
                field(&mut rows, "history-content", &a.content_id);
            }
        }
        Input::ExportTails { model, .. } | Input::DiscardTails { model } => {
            if p.permanent {
                rows.push(t("tail-discard-risk"));
                field(&mut rows, "confirmation-id", model);
            } else {
                field(&mut rows, "model-name", model);
            }
            for item in &p.files {
                field(&mut rows, "tail-source", &item.path);
                field(
                    &mut rows,
                    if p.permanent {
                        "delete-size"
                    } else {
                        "tail-size"
                    },
                    &size(item.size),
                );
                field(&mut rows, "tail-digest", &item.sha256);
            }
        }
        Input::Export { model, index, .. } => {
            field(&mut rows, "model-name", model);
            if *index {
                rows.push(t("include-index"));
            }
        }
        Input::Destroy { .. } | Input::EmptyTrash { .. } => {
            rows.push(t("permanent-risk"));
            for target in &p.deletions {
                field(&mut rows, "model-name", &target.model.name);
                field(&mut rows, "delete-id", &target.model.id);
                if p.deletions.len() > 1 && !p.removal_history.is_empty() {
                    field(&mut rows, "history-content", &target.model.content_id);
                }
                field(&mut rows, "delete-size", &size(target.bytes));
                field(
                    &mut rows,
                    "historical-count",
                    &target.remembered_vaults.len().to_string(),
                );
                if target.status != Health::Recent {
                    rows.push(t("deletion-stale"));
                }
                if let Some(when) = target.last_full {
                    field(&mut rows, "last-check-unix", &when.to_string());
                }
            }
            if let Ok(id) = p.confirmation() {
                field(&mut rows, "confirmation-id", id);
            }
        }
        Input::Remove { model } | Input::Check { model } => field(&mut rows, "model-name", model),
        Input::Create { name } => field(&mut rows, "saved-as", name),
        Input::TrashVault { vault }
        | Input::RestoreVault { vault }
        | Input::PurgeVault { vault } => {
            field(&mut rows, "vault-id", vault);
            field(
                &mut rows,
                "selected-files",
                &p.vault_contents.len().to_string(),
            );
            if p.permanent {
                rows.push(t(if p.destination == "RELIQUARY_HOME/drives.json" {
                    "vault-removed"
                } else {
                    "vault-risk"
                }));
                field(&mut rows, "confirmation-id", vault);
            }
            for path in p.vault_contents.keys() {
                field(&mut rows, "repair-stream-file", path);
            }
        }
        Input::RestoreTrash { model } => field(&mut rows, "model-name", model),
        Input::Forget { vault } => field(&mut rows, "vault-id", vault),
        Input::Organize { edit, .. } => rows.push(safe_json(&json!(edit))),
        Input::UpdateWish { repo, replacement } => {
            field(&mut rows, "wish-remove", repo);
            if let Some(new) = replacement {
                field(&mut rows, "wish-local", new);
            }
        }
        Input::Wish { repo } => field(&mut rows, "wish-local", repo),
        Input::SourceAlerts { targets: None } => rows.push(t("alerts-off")),
        Input::Sources { targets }
        | Input::SourceAlerts {
            targets: Some(targets),
        } => {
            if matches!(p.input, Input::SourceAlerts { .. }) {
                rows.push(t("alerts-on"));
            }
            for target in targets {
                field(
                    &mut rows,
                    "sources-query",
                    &format!(
                        "{} {}",
                        target.repo,
                        target.pin.as_deref().unwrap_or("main")
                    ),
                )
            }
        }
        Input::Family { alias, variant } => {
            field(&mut rows, "model-name", alias);
            field(&mut rows, "selected-variant", variant);
            field(&mut rows, "download-size", &size(p.download_bytes));
            rows.push(t("pack-partial"));
        }
        Input::PackSave { .. } => {
            rows.push(t("pack-partial"));
            field(&mut rows, "pack-total", &size(p.download_bytes));
        }
        Input::PackExport { to } => field(&mut rows, "pack-export", to),
        Input::ChatHistory { enabled } => rows.push(history_preference(*enabled)),
        Input::GatewayIdle { minutes } => show_idle(&mut rows, *minutes),
        Input::GatewayPort { port } => field(
            &mut rows,
            "gateway-port",
            &port.unwrap_or(DEFAULT_PORT).to_string(),
        ),
        Input::DefaultVault { vault } => show_default(&mut rows, vault),
        Input::ProbeNvidia {
            sha256,
            device,
            placement,
            model,
            context,
        } => {
            rows.push(t("fit-probe-review"));
            field(&mut rows, "fit-probe-pin", sha256);
            if let (Some(id), Some(kind)) = (device, placement) {
                field(&mut rows, "fit-probe-device", &format!("{id} {kind}"));
            }
            if let Some(name) = model {
                field(&mut rows, "model-name", name)
            }
            if let Some(tokens) = context {
                field(&mut rows, "fit-context", &tokens.to_string())
            }
        }
        Input::RememberFit => rows.push(t("fit-local")),
        Input::ClearFit => rows.push(t("fit-clear-local")),
        Input::AddKit | Input::Register => {}
        Input::Undo => match &p.inverse {
            Some(Inverse::ChatHistory { previous, .. }) => rows.push(history_preference(*previous)),
            Some(Inverse::GatewayIdle { previous, .. }) => show_idle(&mut rows, *previous),
            Some(Inverse::GatewayPort { previous, .. }) => field(
                &mut rows,
                "gateway-port",
                &previous.unwrap_or(DEFAULT_PORT).to_string(),
            ),
            Some(Inverse::DefaultVault { previous, .. }) => show_default(&mut rows, previous),
            Some(Inverse::Added { model, .. }) => {
                field(&mut rows, "model-name", model);
                rows.push(t("risk"));
            }
            Some(Inverse::CopyGoal {
                model, previous, ..
            }) => goal(&mut rows, model, *previous),
            Some(Inverse::Priority {
                model, previous, ..
            }) => {
                field(&mut rows, "model-name", model);
                rows.push(t(if previous == &Some(true) {
                    "high-priority"
                } else {
                    "normal-priority"
                }));
            }
            None => {}
        },
    }
    for (index, remote) in p.remote.iter().chain(&p.pack_items).enumerate() {
        if let Input::PackSave { pack } = &p.input
            && let Some(item) = pack.models.get(index)
        {
            field(&mut rows, "source", &item.repo);
        }
        field(&mut rows, "pinned-revision", &remote.revision);
        field(&mut rows, "selected-variant", &remote.variant);
        field(&mut rows, "uploader", &remote.uploader);
        if let Some(maker) = &remote.creator {
            field(&mut rows, "family-maker", maker);
        } else {
            rows.push(t("unknown-maker"))
        }
        if remote.creator.as_ref() != Some(&remote.uploader) {
            rows.push(t("family-unofficial"))
        }
        field(&mut rows, "source", &remote.source_url);
        licence(
            &mut rows,
            remote.licence.as_deref(),
            Some(&remote.licence_review),
        );
        field(&mut rows, "download-size", &size(remote.download_bytes()));
        if let Some(existing) = &remote.reuse {
            field(&mut rows, "reused-seal", &size(remote.bytes));
            field(&mut rows, "model-name", &existing.model_id);
        }
        field(
            &mut rows,
            "retry-budget",
            &size(remote.retry_allowance_bytes),
        );
        field(
            &mut rows,
            "repair-size",
            &size(remote.recovery_bytes.saturating_add(remote.index_bytes)),
        );
        field(&mut rows, "protected-size", &size(remote.protected_bytes));
        if !remote.missing.is_empty() {
            field(&mut rows, "absent-files", &remote.missing.join(", "));
        }
        field(
            &mut rows,
            "selected-files",
            &remote.selected.len().to_string(),
        );
        for f in remote.selected.iter().take(8) {
            rows.push(format!("  {}  {}", safe(&f.path), size(f.size)))
        }
        omissions(&mut rows, &remote.excluded);
        rows.push(t("archive-only"));
    }
    if matches!(p.input, Input::AddEngine { .. }) {
        field(&mut rows, "selected-files", &p.files.len().to_string());
    } else if p.remote.is_none() && p.pack_items.is_empty() && p.copy_bytes > 0 {
        field(&mut rows, "copy-size", &size(p.copy_bytes));
        if !p.files.is_empty() {
            field(&mut rows, "selected-files", &p.files.len().to_string());
        }
    }
    if let Some(b) = &p.backup {
        field(&mut rows, "source-id", &b.source_vault);
        if b.mode == CopyMode::Repair {
            field(&mut rows, "bad-blocks", &b.damaged_blocks.to_string());
        }
    }
    if let Some(r) = &p.removal {
        field(
            &mut rows,
            "historical-count",
            &r.remembered_vaults.len().to_string(),
        );
        field(
            &mut rows,
            "independent-count",
            &r.independent_backups_confirmed.to_string(),
        );
    }
    if !p.removal_history.is_empty() {
        rows.push(t("removal-history"));
        for item in &p.removal_history {
            if p.deletions.len() > 1 {
                field(&mut rows, "history-content", &item.content_id);
            }
            field(&mut rows, "history-vault", &item.vault_id);
            field(&mut rows, "copy-id", &item.model_id);
            for (key, seconds) in [
                ("last-seen", Some(item.last_seen)),
                ("history-full", item.last_full),
                ("history-fault", item.last_fault),
            ] {
                if let Some(date) = seconds
                    .and_then(display_time)
                    .and_then(|date| history_date(&date))
                {
                    field(&mut rows, key, &date);
                }
            }
            if item.same_volume_history {
                rows.push(t("removal-same-volume"));
            }
            if item.incomplete_scan {
                rows.push(t("history-incomplete"));
            }
            if let Ok(Value::String(status)) = serde_json::to_value(&item.status) {
                rows.push(history_label(&status));
            }
        }
    }
    if let Some(kit) = &p.kit {
        field(&mut rows, "kit-identifier", &kit.id);
        field(&mut rows, "kit-source", &kit.source);
        field(&mut rows, "kit-key", &kit.key);
        field(&mut rows, "kit-bytes", &size(kit.bytes));
        field(&mut rows, "kit-targets", &kit.targets.join(", "));
        if !kit.missing.is_empty() {
            field(&mut rows, "kit-missing", &kit.missing.join(", "));
        }
        if kit.present {
            rows.push(t("kit-present"));
        }
    }
    if !matches!(p.input, Input::AddEngine { .. }) {
        field(&mut rows, "peak-size", &size(p.peak_bytes));
    }
    field(
        &mut rows,
        "remaining-size",
        &size(p.free_bytes.saturating_sub(p.peak_bytes)),
    );
    if p.disclosure && matches!(p.input, Input::Hub { .. }) {
        rows.push(t(
            if matches!(
                p.input,
                Input::Hub {
                    cached_token: true,
                    ..
                }
            ) {
                "cached-token"
            } else {
                "token"
            },
        ));
    }
    rows.push(t("plan-details"));
    rows.join("\n")
}
fn runtime_review(data: &Value, serving: bool, paired: bool) -> String {
    let mut rows = vec![];
    let fields: &[(&str, &str)] =
        if let Some(passed) = data.get("chat_passed").and_then(Value::as_bool) {
            rows.push(t("diagnostic-saved"));
            rows.push(t(if passed {
                "diagnostic-pass"
            } else {
                "diagnostic-fail"
            }));
            &[
                ("diagnostic-tokens", "/visible_tokens"),
                ("diagnostic-rate", "/measured_millitokens_per_second"),
            ]
        } else {
            if serving {
                if !paired {
                    rows.push(t("serve-review"));
                    rows.push(t("serve-effects"));
                }
                if data.pointer("/routing/context_warning") == Some(&Value::Bool(true)) {
                    rows.push(t("serve-short"));
                }
                for (key, path) in [
                    ("ask-client", "/routing/client"),
                    ("client-version", "/client_image/version"),
                    ("serve-team", "/client_image/team"),
                    ("serve-identifier", "/client_image/identifier"),
                    ("serve-digest", "/client_image/sha256"),
                    ("serve-image-size", "/client_image/bytes"),
                    ("serve-address", "/address"),
                    ("gateway-port", "/port"),
                    ("serve-timeout", "/timeout_seconds"),
                    ("model-name", "/model"),
                    ("serve-credential", "/routing/credential_variable"),
                ] {
                    if let Some(value) = data.pointer(path) {
                        match value {
                            Value::String(s) => field(&mut rows, key, s),
                            Value::Number(n) => field(&mut rows, key, &n.to_string()),
                            _ => (),
                        }
                    }
                }
                for (key, path) in [
                    ("serve-arguments", "/routing/arguments"),
                    ("serve-environment", "/routing/child_environment"),
                ] {
                    if let Some(value) = data.pointer(path) {
                        rows.push(t(key));
                        rows.push(safe_json(value));
                    }
                }
            } else {
                rows.push(t("diagnostic-review"));
                rows.push(t("diagnostic-effects"));
            }
            &[
                ("backup-content", "/content_id"),
                ("fit-context", "/inputs/context"),
                ("run-weight-count", "/inputs/weight_files"),
                ("run-weight-size", "/inputs/weight_bytes"),
                ("run-input-digest", "/inputs/inputs_sha256"),
                ("run-template-digest", "/inputs/template_sha256"),
                ("engine-release", "/runtime/version"),
                ("engine-target", "/runtime/target"),
                ("engine-commit", "/runtime/commit"),
                ("engine-signer", "/runtime/signer"),
                ("diagnostic-source", "/runtime/source_manifest_sha256"),
                ("diagnostic-runtime", "/runtime/manifest_sha256"),
                ("run-server-hash", "/runtime/server_sha256"),
                ("diagnostic-isolation", "/isolation"),
                ("diagnostic-state", "/state_budget_bytes"),
                ("diagnostic-profile", "/profile_budget_bytes"),
                ("diagnostic-workspace", "/workspace_budget_bytes"),
                ("diagnostic-reserve", "/reserve_bytes"),
                ("agent-expiry", "/expires_at"),
            ]
        };
    for &(key, path) in [
        ("vault-id", "/vault_id"),
        ("copy-id", "/model_id"),
        ("agent-plan-id", "/plan_id"),
    ]
    .iter()
    .chain(fields)
    .chain(
        [("diagnostic-hash", "/plan_hash")]
            .iter()
            .filter(|_| !paired),
    ) {
        if let Some(value) = data.pointer(path) {
            match value {
                Value::String(s) => field(&mut rows, key, s),
                Value::Number(n) => field(&mut rows, key, &n.to_string()),
                _ => (),
            }
        }
    }
    rows.join("\n")
}

fn client_reply(reply: &str) -> String {
    let mut result = t("serve-reply");
    for line in reply.split('\n') {
        result.push_str("\n  ");
        result.push_str(&safe(line));
    }
    result
}

fn pair_text(data: &Value) -> String {
    let mut rows = vec![];
    let labels = ["serve-first", "serve-second"];
    if let (Some(models), Some(replies)) = (
        data.get("models").and_then(Value::as_array),
        data.get("replies").and_then(Value::as_array),
    ) {
        for ((model, reply), label) in models.iter().zip(replies).zip(labels) {
            if let (Some(id), Some(text)) = (model.as_str(), reply.as_str()) {
                field(&mut rows, label, id);
                rows.push(client_reply(text));
            }
        }
    } else if let Some(targets) = data.get("targets").and_then(Value::as_array) {
        rows.push(t("serve-pair-review"));
        rows.push(t("serve-effects"));
        for (target, label) in targets.iter().zip(labels) {
            rows.push(t(label));
            rows.push(runtime_review(target, true, true));
        }
        if let Some(hash) = data.get("plan_hash").and_then(Value::as_str) {
            field(&mut rows, "serve-pair-hash", hash);
        }
    }
    rows.join("\n")
}

// Validate the complete ordered receipt before offering any command.
fn fitting_ids<'a>(data: &'a Value, names: &[Value]) -> Option<Vec<&'a str>> {
    let operation = data.get("operation_id")?.as_str()?;
    let vault = data.get("vault_id")?.as_str()?;
    let models = data.get("fitting_models")?.as_array()?;
    if !canonical_id(operation)
        || !canonical_id(vault)
        || operation == vault
        || data.get("model_id").is_some_and(|v| !v.is_null())
        || names.is_empty()
        || models.len() != names.len()
    {
        return None;
    }
    let mut previous = "";
    let mut ids = Vec::new();
    for (name, model) in names.iter().zip(models) {
        let name = name.as_str()?;
        let id = model.get("model_id")?.as_str()?;
        let digest = model.get("content_id")?.as_str()?;
        if model.as_object()?.len() != 3
            || model.get("name")?.as_str()? != name
            || name.trim().is_empty()
            || name.chars().any(is_display_control)
            || !canonical_id(id)
            || id <= previous
            || id == vault
            || id == operation
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return None;
        }
        ids.push(id);
        previous = id;
    }
    Some(ids)
}

pub(super) fn render(data: &Value, details: bool) -> String {
    if lmstudio_report(data) {
        // Only render validated fields, even when details are requested.
        return text(data);
    }
    if data.get("action").and_then(Value::as_str) == Some("serve.pair-v1") {
        // Never append nested single-turn hashes or repeat untrusted answers in details.
        return pair_text(data);
    }
    let mut out = if data.get("action").and_then(Value::as_str) == Some("serve.text-v1") {
        if let Some(reply) = data.get("reply").and_then(Value::as_str) {
            return client_reply(reply);
        }
        runtime_review(data, true, false)
    } else if data.get("action").and_then(Value::as_str) == Some("diagnostic.chat-v1")
        || (data.get("plan_hash").is_some() && data.get("chat_passed").is_some())
    {
        runtime_review(data, false, false)
    } else if data.get("default_vault").is_some() {
        settings_text(data)
    } else if data.get("plan_hash").is_some() {
        match serde_json::from_value::<Plan>(data.clone()) {
            Ok(plan) => summary(&plan),
            Err(_) => return safe_json(data),
        }
    } else if let Some(choices) = data.get("choices").and_then(Value::as_array) {
        let family = data.get("family");
        let mut rows = vec![t(if family.is_some() {
            "family-options"
        } else if choices.is_empty() {
            "no-choices"
        } else {
            "choose-repo"
        })];
        for (index, choice) in choices.iter().enumerate() {
            if let Some(alias) = family.and_then(|f| f.get("alias")).and_then(Value::as_str) {
                rows.push(t(if index == 0 {
                    "family-chat"
                } else {
                    "family-original"
                }));
                let variant = if index == 0 { "chat" } else { "original" };
                field(
                    &mut rows,
                    "try-command",
                    &format!("rlq save {alias} --variant {variant} --dry-run"),
                );
            }
            if let Some(repo) = choice.get("repo").and_then(Value::as_str) {
                rows.push(safe(repo))
            }
            if choice.get("restricted") == Some(&Value::Bool(true)) {
                rows.push(t("restricted"));
                continue;
            }
            if let Some(bytes) = choice.get("bytes").and_then(Value::as_u64) {
                field(&mut rows, "download-size", &size(bytes));
            }
            if let Some(uploader) = choice.get("uploader").and_then(Value::as_str) {
                field(&mut rows, "uploader", uploader);
            }
            if let Some(maker) = choice.get("creator").and_then(Value::as_str) {
                field(&mut rows, "family-maker", maker)
            } else {
                rows.push(t("unknown-maker"))
            }
            if choice.get("unofficial") == Some(&Value::Bool(true)) {
                rows.push(t("family-unofficial"))
            }
            if let Some(revision) = choice.get("revision").and_then(Value::as_str) {
                field(&mut rows, "pinned-revision", revision);
            }
            let review = choice
                .get("licence_review")
                .and_then(|r| serde_json::from_value(r.clone()).ok());
            licence(
                &mut rows,
                choice.get("licence").and_then(Value::as_str),
                review.as_ref(),
            );
        }
        if let Some(f) = family
            && let Some(alias) = f.get("alias").and_then(Value::as_str)
        {
            if let Some(extra) = f.get("images_extra_bytes").and_then(Value::as_u64) {
                field(&mut rows, "family-images", &size(extra));
                field(
                    &mut rows,
                    "try-command",
                    &format!("rlq save {alias} --variant images --dry-run"),
                );
            }
            if let Some(bytes) = f.get("both_bytes").and_then(Value::as_u64) {
                field(&mut rows, "family-both", &size(bytes));
                field(
                    &mut rows,
                    "try-command",
                    &format!("rlq save {alias} --variant both --dry-run"),
                );
            }
            rows.push(t("archive-only"));
        }
        rows.join("\n")
    } else if let Some(items) = data.get("candidates").and_then(Value::as_array) {
        let possible = data.get("possible_copies_for").is_some();
        let mut rows = vec![t(if possible && items.is_empty() {
            "no-possible-copies"
        } else if possible {
            "check-possible-copies"
        } else if items.is_empty() {
            "no-local"
        } else {
            "choose-local"
        })];
        if possible && data.get("partial") == Some(&Value::Bool(true)) {
            rows.push(t("partial-possible-copies"));
        }
        for item in items {
            for key in ["source", "folder", "item"] {
                if let Some(value) = item.get(key).and_then(Value::as_str) {
                    field(&mut rows, key, value);
                }
            }
        }
        rows.join("\n")
    } else if let Some(checks) = data.get("checks").and_then(Value::as_array)
        && checks.first().is_some_and(|c| c.get("intact").is_some())
    {
        let mut rows = Vec::new();
        for scan in checks {
            if let Some(name) = scan.pointer("/model/name").and_then(Value::as_str) {
                field(&mut rows, "model-name", name);
            }
            if scan.pointer("/model/confirmed") == Some(&Value::Bool(true))
                && let Some(id) = scan.pointer("/model/id").and_then(Value::as_str)
            {
                field(&mut rows, "copy-id", id);
            }
            rows.push(render(scan, false));
        }
        rows.join("\n")
    } else if let Some(intact) = data.get("intact").and_then(Value::as_bool) {
        let mut rows = vec![t(if intact {
            "intact"
        } else if data.get("altered") == Some(&Value::Bool(true)) {
            "seal-altered"
        } else if data.get("integrity_matches") == Some(&Value::Bool(true)) {
            "seal-unconfirmed"
        } else {
            "damaged"
        })];
        if let Some(hash) = data.get("identity_sha256").and_then(Value::as_str) {
            field(&mut rows, "identity-sha256", hash);
        }
        if let Some(fingerprint) = data.pointer("/pin/fingerprint").and_then(Value::as_str) {
            field(&mut rows, "engine-signer", fingerprint);
        }
        if data.pointer("/model/confirmed") == Some(&Value::Bool(false)) {
            for (pointer, label) in [
                ("/vault_id", "vault-id"),
                ("/model/id", "copy-id"),
                ("/fingerprint", "engine-signer"),
                ("/record_sha256", "record-sha256"),
            ] {
                if let Some(value) = data.pointer(pointer).and_then(Value::as_str) {
                    field(&mut rows, label, value);
                }
            }
        }
        if let Some(files) = data.get("affected_files").and_then(Value::as_array) {
            for file in files {
                let key = match file.get("reason").and_then(Value::as_str) {
                    Some("missing") => "file-missing",
                    Some("short") => "file-short",
                    Some("long") => "file-long",
                    Some("changed") => "file-changed",
                    _ => continue,
                };
                if let Some(path) = file.get("path").and_then(Value::as_str) {
                    field(&mut rows, key, path);
                }
            }
            if let Some(n) = data
                .get("omitted_files")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
            {
                field(&mut rows, "file-omitted", &n.to_string());
            }
            if data.get("unexpected_files") == Some(&Value::Bool(true)) {
                rows.push(t("file-unexpected"));
            }
        }
        if let Some(issues) = data.get("seal_issues").and_then(Value::as_array) {
            for issue in issues {
                let key = match issue.get("status").and_then(Value::as_str) {
                    Some("missing") => "file-missing",
                    Some("altered") => "seal-file-altered",
                    Some("failed") => "seal-file-failed",
                    Some("unverified") => "seal-file-unverified",
                    _ => continue,
                };
                if let Some(path) = issue.get("path").and_then(Value::as_str) {
                    field(&mut rows, key, path);
                }
            }
        }
        if data.get("external_index") == Some(&Value::Bool(true)) {
            rows.push(t("kit-external-index"));
        } else if data.get("damaged_blocks") == Some(&Value::Null)
            && data.get("index_valid").is_some()
        {
            rows.push(t("kit-no-index"));
            if let Some(count) = data.get("differing_files").and_then(Value::as_u64) {
                field(&mut rows, "kit-file-count", &count.to_string());
            }
        }
        rescue_counts(&mut rows, data);
        if let Some(count) = data.get("damaged_blocks").and_then(Value::as_u64) {
            field(&mut rows, "bad-blocks", &count.to_string());
        }
        if let Some(count) = data.get("repair_blocks_damaged").and_then(Value::as_u64) {
            field(&mut rows, "engine-parity", &count.to_string());
        }
        if let Some(count) = data
            .get("deficit")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
        {
            field(&mut rows, "repair-deficit", &count.to_string());
            deficit_windows(&mut rows, data);
        }
        if let Some(coverage) = data.get("donor_coverage")
            && let (Some(donors), Some(missing)) = (
                coverage.get("donors").and_then(Value::as_u64),
                coverage.get("missing_blocks").and_then(Value::as_u64),
            )
        {
            field(&mut rows, "kit-donors", &donors.to_string());
            field(&mut rows, "kit-combined-missing", &missing.to_string());
            deficit_windows(&mut rows, coverage);
            rows.push(t("kit-coverage-note"));
        }
        if let Some(trial) = data.get("recovery_test") {
            if let Some(count) = trial.get("reconstructed_blocks").and_then(Value::as_u64) {
                field(&mut rows, "kit-test-reconstructed", &count.to_string());
                rows.push(t("kit-test-verified"));
            } else {
                rows.push(t("kit-test-shortage"));
            }
        }
        rows.join("\n")
    } else if data.get("signature_valid") == Some(&Value::Bool(true))
        && data.get("identity_sha256").is_some()
    {
        let mut rows = vec![t(
            if data.get("reference_matches") == Some(&Value::Bool(true)) {
                "proof-match"
            } else {
                "proof-status"
            },
        )];
        for (pointer, label) in [
            ("/identity_sha256", "identity-sha256"),
            ("/pin/vault", "vault-id"),
            ("/pin/model", "copy-id"),
            ("/pin/fingerprint", "engine-signer"),
            ("/pin/record", "record-sha256"),
            ("/pin/content", "history-content"),
        ] {
            if let Some(value) = data.pointer(pointer).and_then(Value::as_str) {
                field(&mut rows, label, value);
            }
        }
        rows.join("\n")
    } else if data.get("operation_id").is_some() {
        let mut rows = vec![t("done")];
        if data.get("observations").is_some_and(Value::is_array) {
            rows.push(text(data));
        }
        rescue_counts(&mut rows, data);
        if let Some(hash) = data.get("identity_sha256").and_then(Value::as_str) {
            field(&mut rows, "identity-sha256", hash);
            rows.push(t("retain-identity"));
        }
        if data.get("devices").is_some() {
            rows.push(text(data));
            if let Some(report) = data.get("fit") {
                rows.push(text(report))
            }
        }
        if let Some(items) = data.get("newly_fitting").and_then(Value::as_array) {
            rows.push(t(if items.is_empty() {
                "fit-no-change"
            } else {
                "fit-new"
            }));
            if let Some(ids) = fitting_ids(data, items) {
                rows.push(t("fit-check-new"));
                for (name, id) in items.iter().filter_map(Value::as_str).zip(ids) {
                    field(&mut rows, "model-name", name);
                    rows.push(format!(
                        "rlq --offline --vault PATH run {id} --dry-run --no-history"
                    ));
                }
            } else {
                rows.extend(items.iter().filter_map(Value::as_str).map(safe));
            }
        }
        if let Some(model) = data.get("model_id").and_then(Value::as_str) {
            field(&mut rows, "model-name", model)
        }
        if let Some(items) = data.get("model_ids").and_then(Value::as_array) {
            for model in items.iter().filter_map(Value::as_str) {
                field(&mut rows, "model-name", model)
            }
        }
        if let Some(n) = data.get("reused_bytes").and_then(Value::as_u64) {
            field(&mut rows, "reused", &size(n))
        }
        rows.join("\n")
    } else {
        return text(data);
    };
    if details {
        out.push('\n');
        out.push_str(&safe_json(data));
    }
    out
}

#[test]
fn newly_fitting_commands_require_a_complete_ordered_receipt() -> Result<()> {
    let one = "019246fc-8dd0-7a40-8c0e-878580cd0801";
    let two = "019246fc-8dd0-7a40-8c0e-878580cd0802";
    let data = json!({
        "operation_id":"019246fc-8dd0-7a40-8c0e-878580cd0803",
        "vault_id":"019246fc-8dd0-7a40-8c0e-878580cd0804",
        "model_id":null,"newly_fitting":["sample","sample"],
        "fitting_models":[
            {"name":"sample","model_id":one,"content_id":"a".repeat(64)},
            {"name":"sample","model_id":two,"content_id":"a".repeat(64)}
        ]
    });
    let receipt = render(&data, false);
    assert!(receipt.contains(&t("fit-check-new")));
    for id in [one, two] {
        let command = format!("rlq --offline --vault PATH run {id} --dry-run --no-history");
        assert_eq!(receipt.matches(&command).count(), 1);
        let options =
            Options::try_parse_from(command.split_whitespace()).map_err(|_| Fault::Invalid)?;
        assert!(options.offline && options.dry_run);
        assert!(
            matches!(options.command, Some(Cmd::Run { model, no_history:true, .. }) if model == id)
        );
    }
    for (pointer, value) in [
        ("/operation_id", json!("bad")),
        ("/vault_id", json!(one)),
        ("/fitting_models", Value::Null),
        ("/newly_fitting", json!(["sample"])),
        ("/fitting_models/1/name", json!("old")),
        ("/fitting_models/1/content_id", json!("A".repeat(64))),
        ("/fitting_models/1/model_id", json!(one)),
        ("/fitting_models/1/model_id", json!(format!("{two};echo"))),
        (
            "/fitting_models/0/model_id",
            json!("019246fc-8dd0-7a40-8c0e-878580cd0805"),
        ),
    ] {
        let mut changed = data.clone();
        *changed.pointer_mut(pointer).ok_or(Fault::Invalid)? = value;
        assert!(!render(&changed, false).contains("rlq --offline"));
    }
    Ok(())
}

#[test]
fn damaged_files_are_displayed_as_data() {
    let text = render(
        &serde_json::json!({
            "intact":false, "affected_files":[{"reason":"short","path":"files/a\nb"}],
            "omitted_files":7, "unexpected_files":true
        }),
        false,
    );
    assert!(text.contains(r"Truncated file  files/a\u000ab"));
    assert!(text.contains("Additional affected files  7"));
    assert!(text.contains("Unlisted files are present."));
}

#[test]
fn omission_totals_do_not_wrap_or_display_untrusted_labels() {
    let mut rows = Vec::new();
    omissions(
        &mut rows,
        &[
            ("a".into(), u64::MAX, "excluded".into()),
            ("b".into(), 1, "excluded".into()),
            ("c".into(), 5, "redundant".into()),
            ("d".into(), 6, "other_variant_or_optional".into()),
            ("e".into(), 7, "untrusted".into()),
        ],
    );
    let text = rows.join("\n");
    assert_eq!(rows.len(), 5);
    assert!(text.contains("2  18446744073709551616 B"));
    for count in ["1  5 B", "1  6 B", "1  7 B"] {
        assert!(text.contains(count))
    }
    assert!(!text.contains("untrusted"));
}

fn rescue_counts(rows: &mut Vec<String>, data: &Value) {
    for (key, label) in [
        ("source_bytes", "rescue-source"),
        ("donor_bytes", "rescue-donor"),
        ("reconstructed_blocks", "rescue-rebuilt"),
    ] {
        if let Some(n) = data.get(key).and_then(Value::as_u64) {
            field(rows, label, &n.to_string());
        }
    }
}

fn deficit_windows(rows: &mut Vec<String>, data: &Value) {
    let label = t("repair-window");
    let missing = t("repair-window-blocks");
    for row in data
        .get("deficit_windows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(window), Some(blocks)) = (
            row.get("window").and_then(Value::as_u64),
            row.get("blocks").and_then(Value::as_u64),
        ) {
            rows.push(format!("{label} {window}  {missing} {blocks}"));
        }
    }
}

#[test]
fn donor_coverage_keeps_primary_damage_separate() -> std::result::Result<(), &'static str> {
    for missing in [0u64, 1] {
        let mut data = serde_json::json!({"intact":false,"deficit":3,"deficit_windows":[{"window":1,"blocks":3}]});
        let primary = render(&data, false);
        assert!(!primary.contains(&t("kit-donors")));
        let windows = if missing == 0 {
            serde_json::json!([])
        } else {
            serde_json::json!([{"window":1,"blocks":1}])
        };
        data.as_object_mut().ok_or("fixture")?.insert(
            "donor_coverage".into(),
            serde_json::json!({"donors":2,"missing_blocks":missing,"deficit_windows":windows}),
        );
        let output = render(&data, false);
        assert!(output.starts_with(&primary));
        assert!(output.contains(&t("damaged")));
        assert!(output.contains("Donor copies checked  2"));
        assert!(output.contains(&format!("Missing blocks after combining copies  {missing}")));
        assert_eq!(output.contains("Window 1  Missing blocks 1"), missing == 1);
        assert!(output.contains(&t("kit-coverage-note")));
        assert!(!output.contains(&t("intact")));
    }
    Ok(())
}
