use crate::{Fault, Result, StorageIssue};
use serde_json::{Value, json};

// Installed kits use PermissionDenied for failed privacy checks too.
// Never describe an untrusted file mode as a request to grant access.
pub(crate) fn kit_error(error: rlq_vault::fsx::Failure, fallback: Fault) -> Fault {
    match error.storage_issue() {
        Some(StorageIssue::Permission) | None => fallback,
        Some(issue) => Fault::StorageIssue(issue),
    }
}

pub(crate) fn kit_identity_error(error: rlq_vault::fsx::Failure) -> Fault {
    kit_error(error, Fault::UnknownIdentity)
}

pub(crate) fn validate(id: Option<&str>, key: Option<&str>) -> Result<()> {
    if id.is_some() && key.is_none() {
        return Err(Fault::Invalid);
    }
    if let Some(id) = id {
        crate::validate_identity_digest(id)?;
    }
    Ok(())
}

pub(crate) fn report(
    ids: &[String],
    id: Option<&str>,
    key: Option<&str>,
    verify: impl FnOnce(&str, &str) -> Result<rlq_vault::KitContents>,
) -> Result<Value> {
    if ids.is_empty() || id.is_some_and(|s| !ids.iter().any(|name| name == s)) {
        return Err(Fault::Missing);
    }
    let rows = if let Some(key) = key {
        let selected = match (id, ids) {
            (Some(s), _) => s,
            (None, [only]) => only,
            _ => return Err(Fault::Invalid),
        };
        let media = verify(selected, key)?;
        let missing = rlq_vault::kit::TARGETS
            .into_iter()
            .filter(|name| !media.targets.iter().any(|t| t == name))
            .collect::<Vec<_>>();
        vec![
            json!({"id":selected,"verified":true,"targets":media.targets,"missing":missing,
            "archive_sha256":media.archive_sha256,"archive_bytes":media.archive_bytes,
            "qualified":false,"execution":false}),
        ]
    } else {
        ids.iter()
            .map(|id| json!({"id":id,"verified":false}))
            .collect()
    };
    Ok(json!({"recovery_kits":rows}))
}

/// Inspect signed archive contents without a local profile or installation authority.
pub fn portable_kits(path: &std::path::Path, id: Option<&str>, key: Option<&str>) -> Result<Value> {
    validate(id, key)?;
    crate::export_path(path.to_str().ok_or(Fault::Invalid)?)?;
    let kits = rlq_vault::RecoveryInventory::open(path).map_err(crate::evidence_error)?;
    report(kits.ids(), id, key, |selected, key| {
        kits.verify_kit(selected, key).map_err(kit_identity_error)
    })
}
