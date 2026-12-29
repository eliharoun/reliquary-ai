#![cfg(any(unix, windows))]
use rlq_actions::{
    Fault, Health, portable_inspect, portable_inspect_all, portable_list, portable_quick,
};
use std::{fs, path::PathBuf};

#[test]
fn portable_metadata_does_not_grant_trust() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let root = base.join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root)?;
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/recovery-v1.json"))?;
    let field = |name: &str| sample.get(name).and_then(|v| v.as_str()).ok_or("fixture");
    let control = root.join(".reliquary");
    fs::create_dir(&control)?;
    fs::write(control.join("vault.json"), field("vault")?)?;
    let models = root.join("models");
    fs::create_dir(&models)?;
    let list = |selector: Option<&str>| portable_list(&root, selector);
    assert!(matches!(portable_inspect_all(&root), Err(Fault::Missing)));
    assert_eq!(
        list(None)
            .map_err(|_| "empty")?
            .get("models")
            .ok_or("models")?,
        &serde_json::json!([])
    );
    let model = models.join("sample/5fdf66750b75-original");
    fs::create_dir_all(model.join("repair"))?;
    let record = field("model.json")?;
    let sig = field("model.json.sig")?;
    fs::write(model.join("model.json"), record)?;
    fs::write(model.join("model.json.sig"), sig)?;
    let listed = list(Some("sample")).map_err(|_| "list")?;
    let pin: serde_json::Value = serde_json::from_str(field("identity.json")?)?;
    let id = pin
        .pointer("/pin/model")
        .and_then(|v| v.as_str())
        .ok_or("id")?;
    let fingerprint = pin.pointer("/pin/fingerprint").ok_or("fingerprint")?;
    assert_eq!(listed.get("unconfirmed_fingerprint"), Some(fingerprint));
    assert_eq!(
        listed.pointer("/models/0/confirmed"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        listed.pointer("/models/0/total_bytes"),
        Some(&serde_json::json!(65537))
    );
    assert_eq!(
        listed.pointer("/models/0/id").and_then(|v| v.as_str()),
        Some(id)
    );
    assert_eq!(listed.get("metadata_only"), Some(&serde_json::json!(true)));
    assert_eq!(
        listed.get("evidence"),
        Some(&serde_json::json!({(id): {
            "files":1, "matched":0, "purpose":"archive", "missing":2, "incomplete_chat":false
        }}))
    );
    assert_eq!(list(None).map_err(|_| "all")?, listed);
    assert_eq!(list(Some(id)).map_err(|_| "id")?, listed);
    assert!(matches!(list(Some("unknown")), Err(Fault::Missing)));
    assert!(!model.join("files").exists());
    let alias = root.join("linked");
    fs::hard_link(model.join("model.json"), &alias)?;
    assert!(list(None).is_err());
    assert!(portable_inspect_all(&root).is_err());
    fs::remove_file(alias)?;
    let copy = model.join("repair/model.json.sig.copy");
    fs::write(&copy, b"bad")?;
    assert!(list(None).is_err());
    fs::write(&copy, sig)?;
    assert!(list(None).is_ok());
    let journal = control.join("journal");
    assert_eq!(
        listed.pointer("/journal/incomplete"),
        Some(&serde_json::json!(true))
    );
    fs::create_dir(&journal)?;
    let month = journal.join("2026-01.jsonl");
    let other = journal.join("2026-02.jsonl");
    fs::write(&month, b"private_fragment")?;
    fs::write(&other, b"private_line\n")?;
    let diagnosis = list(None).map_err(|_| "journal")?;
    assert_eq!(
        diagnosis.get("journal"),
        Some(&serde_json::json!({"incomplete":false,"torn":1,"invalid":1}))
    );
    assert!(!diagnosis.to_string().contains("private_"));
    assert_eq!(fs::read(&month)?, b"private_fragment");
    fs::remove_file(other)?;
    fs::File::create(&month)?.set_len((64 << 20) + 1)?;
    assert_eq!(
        list(None)
            .map_err(|_| "limit")?
            .pointer("/journal/incomplete"),
        Some(&serde_json::json!(true))
    );
    fs::remove_file(month)?;
    fs::write(model.join("repair/model.json.copy"), record)?;
    fs::write(model.join("SHA256SUMS"), field("SHA256SUMS")?)?;
    fs::create_dir(model.join("files"))?;
    let payload = model.join("files/payload");
    fs::write(&payload, vec![0; 65537])?;
    fs::write(model.join("repair/recovery.bin"), vec![0; 131072])?;
    let index = field("index")?
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    for name in ["index.bin", "index.copy.bin"] {
        fs::write(model.join("repair").join(name), &index)?;
    }
    let quick = || portable_quick(&root, "sample").map_err(|_| "quick");
    let inspect_all = |fault| -> Result<(), Box<dyn std::error::Error>> {
        let report = portable_inspect_all(&root).map_err(|_| "whole vault")?;
        let [scan] = report.checks.as_slice() else {
            return Err("expected one full inspection".into());
        };
        assert_eq!(scan.model.id, id);
        assert!(!scan.model.confirmed && !scan.intact);
        assert_eq!(scan.fault(), Some(fault));
        let selected = portable_inspect(&root, id).map_err(|_| "selected")?;
        assert_eq!(serde_json::to_value(scan)?, serde_json::to_value(selected)?);
        Ok(())
    };
    assert_eq!(quick()?.status, Health::Changed);
    fs::write(model.join("README.txt"), field("guide")?)?;
    let q = quick()?;
    assert!(q.quick && q.complete && !q.model.confirmed);
    assert_eq!(q.status, Health::Unconfirmed);
    assert_eq!((q.unchanged, q.last_full), (None, None));
    let drill = |status: &str, kits: &str| -> Result<(), Box<dyn std::error::Error>> {
        let mut visited = Vec::new();
        let matches = rlq_vault::inventory_unconfirmed(&root)?.visit_checks(|entry, _| {
            visited.push(entry.pin.model.to_string());
        })?;
        assert_eq!(visited, [id]);
        if status == "identity_unconfirmed" {
            assert_eq!(matches, std::collections::BTreeSet::from([id.to_owned()]));
        } else {
            assert!(matches.is_empty());
        }
        let report = rlq_actions::portable_drill(&root).map_err(|_| "drill")?;
        assert!(report.offline && !report.isolation_verified && report.capability_passes == 0);
        assert_eq!(serde_json::json!(report.recovery_kit), kits);
        assert_eq!(
            serde_json::json!(report.outcomes),
            serde_json::json!([
                {"model_id":id, "status":status, "execution":false, "history":false}
            ])
        );
        Ok(())
    };
    drill("identity_unconfirmed", "unreadable")?;
    let recovery = root.join("recovery");
    fs::create_dir(&recovery)?;
    drill("identity_unconfirmed", "missing")?;
    let kit = recovery.join(format!("kit-{}", "a".repeat(64)));
    fs::create_dir(&kit)?;
    drill("identity_unconfirmed", "unverified")?;
    fs::rename(&kit, recovery.join("kit-private"))?;
    drill("identity_unconfirmed", "unreadable")?;
    fs::remove_file(&payload)?;
    drill("failed_verification", "unreadable")?;
    assert!(!payload.exists());
    fs::write(&payload, vec![1; 65537])?;
    // Save-time facts do not depend on payload health.
    assert_eq!(
        list(None).map_err(|_| "damaged")?.get("evidence"),
        listed.get("evidence")
    );
    drill("failed_verification", "unreadable")?;
    assert_eq!(quick()?.status, Health::Unconfirmed);
    inspect_all(Fault::Damage)?;
    assert_eq!(fs::read(&payload)?, vec![1; 65537]);
    assert!(matches!(
        portable_inspect(&root, id).map_err(|_| "scan")?.fault(),
        Some(Fault::Damage)
    ));
    fs::write(&payload, vec![0; 65537])?;
    let check = portable_inspect(&root, "sample").map_err(|_| "scan")?;
    assert!(check.integrity_matches && !check.intact && !check.model.confirmed);
    assert!(matches!(check.fault(), Some(Fault::UnknownIdentity)));
    inspect_all(Fault::UnknownIdentity)?;
    assert!(!control.join("lock").exists());
    // Even an identical replacement after a provisional full read invalidates
    // the aggregate. Keep the original file alive to prevent inode reuse.
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    let mut replaced = None;
    let observed = before.visit_stable_checks(|entry, check| {
        assert_eq!(entry.pin.model.to_string(), id);
        assert!(check.integrity_matches());
        replaced = Some(
            fs::rename(&payload, root.join("old-payload"))
                .and_then(|()| fs::write(&payload, vec![0; 65537])),
        );
    });
    replaced.ok_or("no full read")??;
    assert!(observed.is_err());
    assert!(before.inspect(id)?.integrity_matches());
    drop(before);
    // The drill keeps a row but must withdraw its provisional match even if
    // a fresh read of the replacement would pass.
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    let mut replaced = None;
    let matches = before.visit_checks(|entry, check| {
        assert_eq!(entry.pin.model.to_string(), id);
        assert!(check.is_ok_and(|c| c.integrity_matches()));
        replaced = Some(
            fs::rename(&payload, root.join("drill-payload"))
                .and_then(|()| fs::write(&payload, vec![0; 65537])),
        );
    })?;
    replaced.ok_or("no provisional drill match")??;
    assert!(matches.is_empty());
    drop(before);
    drill("identity_unconfirmed", "unreadable")?;
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    fs::write(&copy, b"changed")?;
    drill("failed_verification", "unreadable")?;
    assert_eq!(quick()?.status, Health::Changed);
    assert!(before.inspect(id).is_err());
    drop(before);
    let changed = portable_inspect(&root, id).map_err(|_| "changed")?;
    assert!(matches!(changed.fault(), Some(Fault::Altered)));
    inspect_all(Fault::Altered)?;
    fs::write(&copy, sig)?;
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    let mut intervened = None;
    let observed = before.visit_checks(|entry, check| {
        assert_eq!(entry.pin.model.to_string(), id);
        assert!(check.is_ok_and(|c| c.integrity_matches()));
        intervened = Some(fs::write(control.join("lock"), "changed"));
    });
    intervened.ok_or("no full read")??;
    assert!(observed.is_err());
    assert!(before.inspect(id).is_err());
    drop(before);
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    fs::write(journal.join("test"), "intent")?;
    assert!(before.inspect(id).is_err());
    drop(before);
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    fs::write(control.join("vault.json"), format!("{} ", field("vault")?))?;
    assert!(before.inspect(id).is_err());
    drop(before);
    fs::write(&payload, vec![0; 65536])?;
    assert_eq!(quick()?.status, Health::Changed);
    let check = portable_inspect(&root, id).map_err(|_| "damage")?;
    assert!(matches!(check.fault(), Some(Fault::Damage)));
    assert_eq!(check.damaged_blocks, Some(1));
    inspect_all(Fault::Damage)?;
    assert_eq!(fs::metadata(payload)?.len(), 65536);
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    let held = root.join("held");
    fs::rename(&model, &held)?;
    fs::create_dir(&model)?;
    for child in fs::read_dir(&held)? {
        let item = child?;
        fs::rename(item.path(), model.join(item.file_name()))?;
    }
    assert!(before.inspect(id).is_err());
    drop(before);
    assert!(portable_inspect(&root, id).is_ok());
    let before = rlq_vault::inventory_unconfirmed(&root)?;
    let other = models.join("sample/duplicate");
    fs::create_dir(&other)?;
    fs::write(other.join("model.json"), record)?;
    fs::write(other.join("model.json.sig"), sig)?;
    assert!(list(None).is_err());
    assert!(before.inspect(id).is_err());
    assert!(before.quick_complete(id).is_err());
    assert!(rlq_actions::portable_drill(&root).is_err());
    assert!(portable_inspect_all(&root).is_err());
    drop(before);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn portable_recovery_kit_checks_only_signed_bytes() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_actions::portable_kits;
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let root = base.join(uuid::Uuid::now_v7().to_string());
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/recovery-v1.json"))?;
    let kit: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/kit-v1.json"))?;
    let field = |name: &str| kit.get(name).and_then(|v| v.as_str()).ok_or("fixture");
    let recovery = root.join("recovery");
    fs::create_dir_all(root.join(".reliquary"))?;
    fs::write(
        root.join(".reliquary/vault.json"),
        sample
            .get("vault")
            .and_then(|v| v.as_str())
            .ok_or("vault")?,
    )?;
    fs::create_dir(root.join("models"))?;
    fs::create_dir(&recovery)?;
    // A broken model entry must not obstruct inspection of separate recovery media.
    fs::write(root.join("models/damaged"), b"unusable")?;
    assert!(portable_list(&root, None).is_err());
    let (id, key) = (field("id")?, field("key")?);
    assert_eq!(portable_kits(&root, None, None), Err(Fault::Missing));
    let folder = recovery.join(format!("kit-{id}"));
    fs::create_dir(&folder)?;
    assert_eq!(
        portable_kits(&root, None, None),
        Ok(serde_json::json!({"recovery_kits":[{"id":id,"verified":false}]}))
    );
    assert!(portable_kits(&root, None, Some(key)).is_err());
    fs::write(folder.join("kit.json"), field("kit.json")?)?;
    fs::write(folder.join("kit.sig"), field("kit.sig")?)?;
    let archive = folder.join("kit.tar.gz");
    fs::write(&archive, b"inert")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        for member in fs::read_dir(&folder)? {
            fs::set_permissions(member?.path(), fs::Permissions::from_mode(0o600))?;
        }
    }
    let valid = portable_kits(&root, None, Some(key)).map_err(|_| "valid")?;
    assert_eq!(
        valid.pointer("/recovery_kits/0/verified"),
        Some(&true.into())
    );
    assert_eq!(
        valid.pointer("/recovery_kits/0/qualified"),
        Some(&false.into())
    );
    assert_eq!(
        valid.pointer("/recovery_kits/0/execution"),
        Some(&false.into())
    );
    assert_eq!(
        valid
            .pointer("/recovery_kits/0/missing")
            .and_then(|a| a.as_array())
            .map(Vec::len),
        Some(4)
    );
    assert!(portable_kits(&root, Some(id), None).is_err());
    assert!(portable_kits(&root, None, Some("invalid")).is_err());
    let inventory = rlq_vault::RecoveryInventory::open(&root)?;
    let writer = root.join(".reliquary/lock");
    fs::write(&writer, b"changed")?;
    assert!(inventory.verify_kit(id, key).is_err());
    fs::remove_file(writer)?;
    let other = "0".repeat(64);
    fs::create_dir(recovery.join(format!("kit-{other}")))?;
    assert!(inventory.verify_kit(id, key).is_err());
    drop(inventory);
    assert_eq!(portable_kits(&root, None, Some(key)), Err(Fault::Invalid));
    assert_eq!(portable_kits(&root, Some(id), Some(key)), Ok(valid));
    let check = || portable_kits(&root, Some(id), Some(key));
    fs::write(folder.join("extra"), b"extra")?;
    assert!(check().is_err());
    fs::remove_file(folder.join("extra"))?;
    fs::hard_link(&archive, root.join("alias"))?;
    assert!(check().is_err());
    fs::remove_file(root.join("alias"))?;
    assert!(check().is_ok());
    fs::write(&archive, b"other")?;
    assert_eq!(check(), Err(Fault::UnknownIdentity));
    fs::remove_dir_all(root)?;
    Ok(())
}
