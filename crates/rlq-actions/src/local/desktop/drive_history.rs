//! Offline history reads the private catalogue and check records only.
use super::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PAGE: usize = 32;

// Operation names are persisted input. Never surface arbitrary strings, even
// when a stored drive was previously trusted. Staged deletes include a model
// ID in the journal, which is unnecessary in the activity list.
fn action(name: &str) -> Result<&str> {
    if let Some(model) = name.strip_prefix("delete.staged.") {
        records::id(model).map_err(|_| Fault::Damage)?;
        return Ok("delete.staged");
    }
    match name {
        "add"
        | "chat.save"
        | "check"
        | "check.sources"
        | "clear-history"
        | "compare.save"
        | "copy"
        | "engines.add"
        | "engines.add-conversion"
        | "engines.cache"
        | "engines.clear-cache"
        | "engines.export-recovery"
        | "engines.fetch"
        | "engines.remove"
        | "engines.repair"
        | "family.entry"
        | "fit.clear"
        | "fit.nvidia"
        | "fit.remember"
        | "library.edit"
        | "library.wish"
        | "mcp.install"
        | "ollama.import"
        | "pack.entry"
        | "pack.export"
        | "pack.save"
        | "recovery.adopt"
        | "recovery.discard-repair"
        | "recovery.discard-tails"
        | "recovery.export"
        | "recovery.export-tails"
        | "recovery.restore"
        | "remove"
        | "remove.now"
        | "save"
        | "save.family"
        | "save.later"
        | "settings.copies"
        | "settings.default_vault"
        | "settings.history"
        | "settings.idle"
        | "settings.port"
        | "settings.priority"
        | "settings.source_alerts"
        | "trash.empty"
        | "trash.finish"
        | "trash.restore"
        | "undo"
        | "vault.remove-kit"
        | "vault.add-kit"
        | "vault.create"
        | "vault.forget"
        | "vault.purge"
        | "vault.register"
        | "vault.restore"
        | "vault.trash" => Ok(name),
        _ => Err(Fault::Damage),
    }
}

pub fn desktop_history(home: &Path, drive: &str, section: &str, offset: usize) -> Result<Value> {
    records::id(drive).map_err(|_| Fault::Invalid)?;
    if !matches!(section, "models" | "activity") {
        return Err(Fault::Invalid);
    }
    let local = Directory::absolute(&host_path(home.to_owned())?)?;
    local.require_local_write()?;
    let catalogue = read_catalogue(&local)?;
    let baseline = digest(&catalogue)?;
    let page = history_page(home, catalogue, drive, section, offset)?;
    if digest(&read_catalogue(&local)?)? != baseline {
        return Err(Fault::Changed);
    }
    local.verify()?;
    Ok(page)
}

fn history_page(
    home: &Path,
    mut catalogue: Catalogue,
    drive: &str,
    section: &str,
    offset: usize,
) -> Result<Value> {
    if catalogue.vault_trash.contains_key(drive) {
        return Err(Fault::Missing);
    }
    let mut entry = catalogue.drives.remove(drive).ok_or(Fault::Missing)?;
    if catalogue.pending.contains_key(drive)
        || catalogue.retiring.contains_key(drive)
        || catalogue.kit_removals.contains_key(drive)
        || catalogue.engine_removals.contains_key(drive)
        || catalogue
            .model_removals
            .keys()
            .any(|key| key.split_once('/').is_some_and(|(v, _)| v == drive))
    {
        return Err(Fault::Changed);
    }
    // Compare registered paths as data only. Never canonicalize or open them.
    let path = host_path(entry.path.clone().into()).map_err(|_| Fault::Damage)?;
    if catalogue
        .drives
        .values()
        .any(|other| Path::new(&other.path) == path)
        || entry.seen < 0
        || Timestamp::from_second(entry.seen).is_err()
    {
        return Err(Fault::Damage);
    }
    records::public(&entry.key).map_err(|_| Fault::Damage)?;
    validate_identity_digest(entry.descriptor.as_deref().ok_or(Fault::UnknownIdentity)?)
        .map_err(|_| Fault::Damage)?;
    let seen = entry.seen;
    let mut rows = Vec::new();
    let total = if section == "activity" {
        let mut count = 0;
        for (id, name, _) in catalogue
            .history
            .iter()
            .rev()
            .filter(|(_, _, scope)| scope == drive)
        {
            records::id(id).map_err(|_| Fault::Damage)?;
            let label = action(name)?;
            if count >= offset && rows.len() < PAGE {
                rows.push(json!({"id":id, "action":label}));
            }
            count += 1;
        }
        count
    } else {
        let mut ids = BTreeSet::new();
        for model in &entry.models {
            let id = records::id(&model.id).map_err(|_| Fault::Damage)?;
            validate_identity_digest(&model.content_id).map_err(|_| Fault::Damage)?;
            if !ids.insert(id)
                || !rlq_vault::paths::component(&model.name)
                || model.name.len() > 64
                || !model
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
            {
                return Err(Fault::Damage);
            }
        }
        let total = entry.models.len();
        entry.models = entry.models.into_iter().skip(offset).take(PAGE).collect();
        // Limit local pin and check-file reads to this drive and this page.
        let mut selected = Catalogue::default();
        selected.drives.insert(drive.to_owned(), entry);
        let mut checks = BTreeMap::new();
        for check in historical_checks(home, &selected, None)? {
            validate_identity_digest(&check.record_id).map_err(|_| Fault::Damage)?;
            checks.insert(check.model_id.clone(), check);
        }
        for model in &selected.drives.get(drive).ok_or(Fault::Changed)?.models {
            rows.push(json!({"id":model.id, "name":model.name, "total_bytes":model.total_bytes, "check":checks.get(&model.id)}));
        }
        total
    };
    if offset > total {
        return Err(Fault::Invalid);
    }
    Ok(json!({"seen":seen, "total":total, "rows":rows}))
}

#[test]
fn history_rejects_ambiguous_pending_and_untrusted_entries() -> Result<()> {
    let root = desktop_fixture()?;
    let home = root.join("private");
    let load = || history(&home);
    let drive = load()?.drives.into_keys().next().ok_or(Fault::Missing)?;
    let models = |c| history_page(&home, c, &drive, "models", 0);
    let activities = |c| history_page(&home, c, &drive, "activity", 0);
    let mut c = load()?;
    c.vault_trash.insert(drive.clone(), VaultTrash::default());
    assert_eq!(models(c), Err(Fault::Missing));
    let mut c = load()?;
    c.engine_removals.insert(drive.clone(), BTreeMap::new());
    assert_eq!(activities(c), Err(Fault::Changed));
    let mut c = load()?;
    let extra = load()?.drives.remove(&drive).ok_or(Fault::Missing)?;
    c.drives.insert(Uuid::now_v7().to_string(), extra);
    assert_eq!(models(c), Err(Fault::Damage));
    let entry = Model {
        id: Uuid::now_v7().to_string(),
        name: "inert".into(),
        location: "inert/example".into(),
        content_id: "a".repeat(64),
        total_bytes: 3,
        confirmed: false,
    };
    let mut c = load()?;
    c.drives.get_mut(&drive).ok_or(Fault::Missing)?.models = vec![entry.clone(), entry.clone()];
    assert_eq!(models(c), Err(Fault::Damage));
    let mut c = load()?;
    c.drives
        .get_mut(&drive)
        .ok_or(Fault::Missing)?
        .models
        .push(Model {
            name: "/private/drive".into(),
            ..entry.clone()
        });
    assert_eq!(models(c), Err(Fault::Damage));
    let mut c = load()?;
    c.drives
        .get_mut(&drive)
        .ok_or(Fault::Missing)?
        .models
        .push(Model {
            confirmed: true,
            ..entry.clone()
        });
    assert_eq!(models(c), Err(Fault::UnknownIdentity));
    let mut c = load()?;
    c.history.push((
        Uuid::now_v7().to_string(),
        format!("delete.staged.{}", entry.id),
        drive.clone(),
    ));
    let page = activities(c)?;
    assert_eq!(
        page.pointer("/rows/0/action"),
        Some(&json!("delete.staged"))
    );
    assert!(!page.to_string().contains(&entry.id));
    for name in ["delete.staged./private", "save\ninvalid", "unknown"] {
        let mut c = load()?;
        c.history
            .push((Uuid::now_v7().to_string(), name.into(), drive.clone()));
        assert_eq!(activities(c), Err(Fault::Damage));
    }
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
