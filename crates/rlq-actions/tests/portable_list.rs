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
    let key = "ed25519:U7eWV1dMVcE3EEV/fTI8CD9KMnAF8dPUdEVTqt0j/Hg=";
    let opened = rlq_actions::portable_open(&root, key).map_err(|_| "open")?;
    assert_eq!(opened.get("execution"), Some(&serde_json::json!(false)));
    assert_eq!(
        opened
            .pointer("/estimates/0/model_id")
            .and_then(|v| v.as_str()),
        Some(id)
    );
    assert_eq!(
        opened.pointer("/estimates/0/chat_input"),
        Some(&serde_json::json!("unconfirmed"))
    );
    assert_eq!(
        opened.pointer("/runtime_inventory/engine_versions"),
        Some(&serde_json::json!([]))
    );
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

mod transactions {
    use super::*;
    use rlq_vault::{
        fsx::{Event, Failure, Phase},
        inventory_unconfirmed,
    };
    use uuid::Uuid;

    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn fixture() -> TestResult<(PathBuf, Event)> {
        let base = std::env::var_os("RUNNER_TEMP")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        #[cfg(unix)]
        let base = base.canonicalize()?;
        let root = base.join(Uuid::now_v7().to_string());
        fs::create_dir(&root)?;
        let control = root.join(".reliquary");
        fs::create_dir(&control)?;
        fs::create_dir(root.join("models"))?;
        let sample: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/contracts/recovery-v1.json"))?;
        let raw = sample
            .get("vault")
            .and_then(|v| v.as_str())
            .ok_or("vault")?;
        fs::write(control.join("vault.json"), raw)?;
        let vault: serde_json::Value = serde_json::from_str(raw)?;
        let id = vault.get("vault_id").and_then(|v| v.as_str()).ok_or("id")?;
        Ok((
            root,
            Event {
                time: "2020-01-01T00:00:00Z".into(),
                operation: Uuid::now_v7(),
                phase: Phase::Intent,
                host: Uuid::now_v7(),
                action: "save".into(),
                summary: "save".into(),
                caller: "cli".into(),
                inputs: vec![id.parse()?],
                result: "pending".into(),
                undo: None,
            },
        ))
    }

    #[test]
    fn portable_matched_static_imports_grant_no_execution() -> TestResult {
        use rlq_vault::records::digest;
        // Signed test-only PE32+ header. The section contains only zeros.
        const KEY: &str = "ed25519:DgEeuFO444qd+si3xjFLener1rZlYN4Pdxz8Y59tZ1U=";
        const SIG: &[u8] = b"CkKCwMLoeR4mrFTCeQDRqJXmTbKvHNT2YfxWJMsjmvgt+D53t3pg+qgBu3OIPSZK37I4vHmSwLsj6h4+0tcwAg==";
        let mut image = vec![0; 1024];
        for (offset, value) in [
            (0, 0x5a4du32),
            (60, 64),
            (64, 0x4550),
            (68, 0x18664),
            (84, 0x200f0),
            (88, 0x20b),
            (104, 4096),
            (120, 4096),
            (124, 512),
            (144, 8192),
            (148, 512),
            (158, 0x140),
            (196, 16),
            (336, 512),
            (340, 4096),
            (344, 512),
            (348, 512),
            (364, 0x60000020),
        ] {
            image
                .get_mut(offset..offset + 4)
                .ok_or("header")?
                .copy_from_slice(&value.to_le_bytes());
        }
        let raw = include_str!("../../rlq-engine/src/archive/stored/stage/zip.json")
            .replace("79800", "1024")
            .replace(
                &digest(&b"inert test payload ".repeat(4200)),
                &digest(&image),
            );
        let (root, _) = fixture()?;
        let target = root.join("engines/llama.cpp/v1.2.3/windows-x64-cpu");
        fs::create_dir_all(target.join("payload/bin"))?;
        fs::write(target.join("payload/bin/llama-server.exe"), image)?;
        fs::write(target.join("payload/LICENSE"), b"fixture only")?;
        fs::write(target.join("engine.json"), raw)?;
        fs::write(target.join("engine.json.sig"), SIG)?;
        let report =
            rlq_actions::portable_verified_engines(&root, KEY).map_err(|_| "signed fixture")?;
        let item = report
            .pointer("/engine_versions/0/inventories/0")
            .ok_or("target")?;
        assert_eq!(
            item.get("static_dependencies"),
            Some(&serde_json::json!("matched"))
        );
        assert_eq!(item.get("minimum_os"), Some(&serde_json::json!("13.3")));
        for field in ["execution", "recovery_verified", "runtime_companion"] {
            assert_eq!(item.get(field), Some(&serde_json::json!(false)));
        }
        assert_eq!(
            report.pointer("/engine_versions/0/verified"),
            Some(&serde_json::json!(false))
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_signed_companion_alone_has_no_engine() -> TestResult {
        let (root, _) = fixture()?;
        let target = root.join("engines/llama.cpp/v1.2.3/windows-x64-cudart");
        let sample: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/contracts/portable-companion.json"
        ))?;
        let field = |name: &str| sample.get(name).and_then(|v| v.as_str()).ok_or("fixture");
        fs::create_dir_all(target.join("payload"))?;
        fs::write(target.join("payload/cudart64_13.dll"), b"inert")?;
        fs::write(target.join("payload/LICENSE"), b"fixture notice")?;
        fs::write(target.join("engine.json"), field("manifest")?)?;
        fs::write(target.join("engine.json.sig"), field("signature")?)?;
        let report = rlq_actions::portable_verified_engines(&root, field("key")?)
            .map_err(|_| "companion")?;
        let version = report
            .pointer("/engine_versions/0")
            .ok_or("missing version")?;
        assert_eq!(
            version.pointer("/inventories/0/runtime_companion"),
            Some(&serde_json::json!(true))
        );
        assert_eq!(
            version.pointer("/inventories/0/static_dependencies"),
            Some(&serde_json::json!("unresolved"))
        );
        assert_ne!(
            version.get("platform_engine"),
            Some(&serde_json::json!("same_platform"))
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    fn write_engine_recovery(dir: &std::path::Path, sorted_names: &[&str]) -> TestResult {
        use rlq_repair::Error::Invalid;
        use std::io::{Cursor, Read};

        let mut sums = String::new();
        let mut files = Vec::new();
        let mut lengths = Vec::new();
        for name in sorted_names {
            let bytes = fs::read(dir.join(name))?;
            let hash = rlq_vault::records::digest(&bytes);
            sums.push_str(&format!("{hash}  {name}\n"));
            lengths.push(bytes.len() as u64);
            files.push(bytes);
        }
        let mut index = Vec::new();
        let mut recovery = Vec::new();
        rlq_repair::encode(
            &lengths,
            |i, offset, buf| {
                let start = usize::try_from(offset).map_err(|_| Invalid)?;
                let mut data = files.get(i).and_then(|f| f.get(start..)).ok_or(Invalid)?;
                data.read_exact(buf)?;
                Ok(())
            },
            &mut recovery,
            &mut index,
            &mut Cursor::new(Vec::new()),
        )?;
        let repair = dir.join("repair");
        fs::create_dir(&repair)?;
        fs::write(dir.join("SHA256SUMS"), sums)?;
        fs::write(repair.join("index.bin"), &index)?;
        fs::write(repair.join("index.copy.bin"), &index)?;
        fs::write(repair.join("recovery.bin"), recovery)?;
        Ok(())
    }

    #[test]
    fn portable_engines_requires_one_signed_commit_for_source_and_target() -> TestResult {
        use rlq_actions::portable_verified_engines;
        use rlq_vault::records::digest;
        use serde_json::json;

        // Disposable signer for source.json, zip.json and the same zip.json
        // with a different commit. Each record authenticates independently.
        const KEY: &str = "ed25519:Ro76QExkDrII9dqiC6PbYt/IRDyVLqS+CD07H4OyueY=";
        const SOURCE_SIG: &[u8] =
            b"gJYNIu8NKXXphIZqDgt+mBLmVSO0vkOkHvd40hPL+4qRqVOIULLeoFlfv8Ri0wTbzkkOpKVElBqo2QJRV34cDw==";
        const TARGET_SIG: &[u8] =
            b"stwOXGIt9Z/mi3DuUDqX4u5zx8PbR0dpIu335UhBa8B65/mviDaXQcrkQYFErImUP+G2YZc9nTU5WQPd+LubCA==";
        const OTHER_SIG: &[u8] =
            b"K67pN/ndsD2EJ2JS7JgAqAE1Tt/gj6aGfj0gzEGOOTT6FxJoNyGPpXpVRCDZayJlX4ZlXLDjYJghqScE9skvBQ==";
        let raw = include_str!("../../rlq-engine/src/archive/stored/stage/zip.json");
        let other = raw.replace(&"a".repeat(40), &"b".repeat(40));
        let source = include_bytes!("../../rlq-engine/src/archive/stored/source/source.json");
        let archive = include_bytes!("../../rlq-engine/src/archive/stored/source/source.tar.gz");
        let (root, _) = fixture()?;
        let version = root.join("engines/llama.cpp/v1.2.3");
        let target = version.join("windows-x64-cpu");
        fs::create_dir_all(target.join("payload/bin"))?;
        fs::write(
            target.join("payload/bin/llama-server.exe"),
            b"inert test payload ".repeat(4200),
        )?;
        fs::write(target.join("payload/LICENSE"), b"fixture only")?;
        let record = target.join("engine.json");
        let sig = target.join("engine.json.sig");
        fs::write(&record, &other)?;
        fs::write(&sig, OTHER_SIG)?;
        let verify = || portable_verified_engines(&root, KEY);
        assert!(verify().is_ok());
        fs::write(version.join("source.json"), source)?;
        fs::write(version.join("source.tar.gz"), archive)?;
        assert_eq!(verify(), Err(Fault::UnknownIdentity));
        fs::write(version.join("source.json.sig"), SOURCE_SIG)?;
        assert_eq!(verify(), Err(Fault::Damage));
        fs::write(&record, raw)?;
        fs::write(&sig, TARGET_SIG)?;
        let result = verify().map_err(|_| "matching signed source")?;
        assert_eq!(
            result.pointer("/engine_versions/0/source"),
            Some(&json!({
                "manifest_sha256":digest(source), "commit":"a".repeat(40),
                "asset_bytes":archive.len(), "asset_sha256":digest(archive),
                "publisher_digest":false, "execution":false, "recovery_verified":false
            }))
        );
        assert_eq!(
            result.pointer("/engine_versions/0/inventories/0/publisher_digest"),
            Some(&json!(true))
        );
        assert_eq!(
            result.pointer("/engine_versions/0/inventories/0/static_dependencies"),
            Some(&json!("unresolved"))
        );
        let mut expected = result;
        let source_flag = "/engine_versions/0/source/recovery_verified";
        let target_flag = "/engine_versions/0/inventories/0/recovery_verified";
        assert_eq!(expected.pointer(target_flag), Some(&json!(false)));
        write_engine_recovery(&version, &["source.tar.gz"])?;
        *expected.pointer_mut(source_flag).ok_or("source recovery")? = json!(true);
        assert_eq!(verify(), Ok(expected.clone()));
        write_engine_recovery(
            &target,
            &["payload/LICENSE", "payload/bin/llama-server.exe"],
        )?;
        *expected.pointer_mut(target_flag).ok_or("target recovery")? = json!(true);
        assert_eq!(verify(), Ok(expected.clone()));
        for dir in [&version, &target] {
            for member in [
                "SHA256SUMS",
                "repair/index.bin",
                "repair/index.copy.bin",
                "repair/recovery.bin",
            ] {
                let path = dir.join(member);
                let original = fs::read(&path)?;
                fs::remove_file(&path)?;
                assert_eq!(verify(), Err(Fault::Damage));
                let mut corrupted = original.clone();
                *corrupted.last_mut().ok_or("empty recovery artifact")? ^= 1;
                fs::write(&path, corrupted)?;
                assert_eq!(verify(), Err(Fault::Damage));
                fs::write(&path, original)?;
            }
            let extra = dir.join("repair/unexpected");
            fs::write(&extra, b"inert")?;
            assert_eq!(verify(), Err(Fault::Damage));
            fs::remove_file(extra)?;
            assert_eq!(verify(), Ok(expected.clone()));
        }
        fs::write(version.join("source.tar.gz"), vec![0; archive.len()])?;
        assert_eq!(verify(), Err(Fault::Damage));
        assert!(!root.join(".reliquary/lock").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_engines_authenticates_exact_signed_payload_without_execution() -> TestResult {
        use rlq_actions::portable_verified_engines;
        use serde_json::json;

        // Same independent signature and inert files as tests/runtime_inventory.py.
        const KEY: &str = "ed25519:U7eWV1dMVcE3EEV/fTI8CD9KMnAF8dPUdEVTqt0j/Hg=";
        const OTHER: &str = "ed25519:TOby8WOCKZZyxQrqLwxh5JV9n0SlqXNnjPiHtCBiajE=";
        const SIG: &[u8] =
            b"hRqhgp85XKKx6iSYPi6xT+OrSfDJdovOGIONssqC4pdEnN4wc6T71VrBY9ivCMvyYgsKgv/z42lShlD4iIKnCA==";
        let raw = include_bytes!("../../rlq-engine/src/archive/stored/fixture.json");
        let (root, _) = fixture()?;
        let version = root.join("engines/llama.cpp/v1.2.3");
        let target = version.join("macos-arm64-metal");
        let payload = target.join("payload");
        fs::create_dir_all(payload.join("bin"))?;
        fs::create_dir(payload.join("lib"))?;
        let server = payload.join("bin/llama-server");
        fs::write(&server, b"inert fixture")?;
        fs::write(payload.join("lib/libggml.dylib"), b"inert library")?;
        fs::write(payload.join("LICENSE"), b"fixture notice")?;
        let record = target.join("engine.json");
        let signature = target.join("engine.json.sig");
        fs::write(&record, raw)?;
        let verify = || portable_verified_engines(&root, KEY);
        assert_eq!(verify(), Err(Fault::UnknownIdentity));
        fs::write(&signature, SIG)?;
        assert_eq!(
            portable_verified_engines(&root, OTHER),
            Err(Fault::UnknownIdentity)
        );
        let (platform, engine) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => ("same_platform", "same_platform"),
            ("macos", "x86_64") => ("different_arch", "absent"),
            ("linux" | "windows", "x86_64" | "aarch64") => ("different_os", "absent"),
            _ => ("unknown", "unknown"),
        };
        let expected = json!({
            "checked_online":false, "metadata_only":false, "execution":false,
            "engine_versions":[{
                "version":"v1.2.3", "directories":["macos-arm64-metal"], "platform_engine":engine,
                "source_present":false, "source":null, "verified":false,
                "inventories":[{
                    "target":"macos-arm64-metal", "commit":"a".repeat(40), "files":3,
                    "minimum_os":"13.3", "runtime_companion":false, "platform_match":platform,
                    "manifest_sha256":rlq_vault::records::digest(raw),
                    "publisher_digest":false, "execution":false, "recovery_verified":false,
                    "static_dependencies":"unresolved"
                }]
            }]
        });
        assert_eq!(verify(), Ok(expected.clone()));
        let opened = rlq_actions::portable_open(&root, KEY).map_err(|_| "signed open")?;
        assert_eq!(opened.get("runtime_inventory"), Some(&expected));
        assert_eq!(opened.get("estimates"), Some(&json!([])));
        assert_eq!(opened.get("execution"), Some(&json!(false)));
        assert_eq!(
            rlq_actions::portable_open(&root, OTHER),
            Err(Fault::UnknownIdentity)
        );
        fs::write(&server, b"inert fixturE")?;
        assert_eq!(verify(), Err(Fault::Damage));
        assert_eq!(rlq_actions::portable_open(&root, KEY), Err(Fault::Damage));
        fs::write(&server, b"inert fixture")?;
        let extra = payload.join("bin/extra");
        fs::write(&extra, b"unsigned")?;
        assert_eq!(verify(), Err(Fault::Damage));
        fs::remove_file(extra)?;
        let unknown = version.join("private-unknown");
        fs::create_dir(&unknown)?;
        assert_eq!(verify(), Err(Fault::Damage));
        fs::remove_dir(unknown)?;
        let switched = version.join("windows-x64-cpu");
        fs::rename(&target, &switched)?;
        assert_eq!(verify(), Err(Fault::Damage));
        fs::rename(&switched, &target)?;
        assert_eq!(verify(), Ok(expected));
        assert_eq!(fs::read(record)?, raw.as_slice());
        assert_eq!(fs::read(signature)?, SIG);
        assert!(!root.join(".reliquary/lock").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_engines_lists_only_unverified_release_folders() -> TestResult {
        use rlq_actions::portable_engines;
        use serde_json::json;

        let (root, _) = fixture()?;
        let list = || portable_engines(&root);
        let mut expected = json!({
            "engine_versions": [], "checked_online": false, "metadata_only": true, "execution": false
        });
        assert_eq!(list(), Ok(expected.clone()));
        assert!(!root.join("engines").exists());
        let engine = root.join("engines/llama.cpp");
        let version = engine.join("v1.2.3");
        fs::create_dir_all(engine.join("v1.2.4/windows-x64-cpu"))?;
        fs::create_dir_all(version.join("macos-arm64-metal"))?;
        fs::create_dir(version.join("linux-arm64-cpu"))?;
        let private = version.join("linux-arm64-cpu/private-partial");
        fs::write(&private, b"private-data")?;
        fs::write(version.join("source.json"), b"unverified")?;
        *expected.get_mut("engine_versions").ok_or("versions")? = json!([
            {"version":"v1.2.3", "directories":["linux-arm64-cpu","macos-arm64-metal"],
             "source_present":true, "verified":false},
            {"version":"v1.2.4", "directories":["windows-x64-cpu"],
             "source_present":false, "verified":false}
        ]);
        assert_eq!(list(), Ok(expected.clone()));
        for invalid in [engine.join("v1.2.3-rc"), version.join("private-target")] {
            fs::create_dir(&invalid)?;
            assert!(list().is_err());
            fs::remove_dir(invalid)?;
        }
        assert_eq!(list(), Ok(expected));
        assert_eq!(fs::read(private)?, b"private-data");
        assert!(!root.join(".reliquary/lock").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_staging_counts_only_direct_entries_without_disclosure() -> TestResult {
        let (root, _) = fixture()?;
        let control = root.join(".reliquary");
        let staging = control.join("staging");
        let check = |folders: usize, files: usize, incomplete: bool| -> TestResult {
            let data = portable_list(&root, None).map_err(|_| "portable staging")?;
            assert_eq!(
                data.get("staging"),
                Some(&serde_json::json!({
                    "folders": folders, "files": files, "incomplete": incomplete
                }))
            );
            assert!(!data.to_string().contains("private-"));
            assert!(!control.join("lock").exists());
            Ok(())
        };
        check(0, 0, true)?;
        assert!(!staging.exists());
        fs::create_dir(&staging)?;
        check(0, 0, false)?;
        assert_eq!(fs::read_dir(&staging)?.count(), 0);

        let unknown = staging.join("private-unknown");
        let nested = unknown.join("private-nested");
        fs::create_dir_all(&nested)?;
        fs::create_dir(staging.join("private-other"))?;
        let file = staging.join("private-transfer.part");
        fs::write(&file, b"private-checkpoint")?;
        // A hard link below the first level would fail a recursive inspection.
        // Nothing in that folder is needed to count its parent.
        let inside = nested.join("private-payload");
        fs::write(&inside, b"private-data")?;
        let alias = root.join("private-alias");
        fs::hard_link(&inside, &alias)?;
        let snapshot = || {
            [&control, &staging, &unknown, &nested, &inside, &file]
                .into_iter()
                .map(|path| fs::metadata(path)?.modified())
                .collect::<std::io::Result<Vec<_>>>()
        };
        let before = snapshot()?;
        check(2, 1, false)?;
        assert_eq!(snapshot()?, before);
        assert_eq!(fs::read_dir(&staging)?.count(), 3);
        assert_eq!(fs::read(&file)?, b"private-checkpoint");
        assert_eq!(fs::read(&inside)?, b"private-data");
        assert_eq!(fs::read(&alias)?, b"private-data");

        let linked = staging.join("private-linked");
        fs::hard_link(&alias, &linked)?;
        assert!(portable_list(&root, None).is_err());
        assert_eq!(fs::read(&linked)?, b"private-data");
        fs::remove_file(&linked)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&nested, &linked)?;
            assert!(portable_list(&root, None).is_err());
            assert_eq!(fs::read_link(&linked)?, nested);
            fs::remove_file(&linked)?;
        }
        check(2, 1, false)?;
        fs::rename(&staging, root.join("private-held"))?;
        fs::write(&staging, b"private-wrong-kind")?;
        assert!(portable_list(&root, None).is_err());
        assert_eq!(fs::read(&staging)?, b"private-wrong-kind");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn portable_staging_limit_counts_folders_and_files_together() -> TestResult {
        let (root, _) = fixture()?;
        let staging = root.join(".reliquary/staging");
        fs::create_dir(&staging)?;
        fs::create_dir(staging.join("unknown"))?;
        for index in 0..1023 {
            fs::File::create(staging.join(index.to_string()))?;
        }
        let report = portable_list(&root, None).map_err(|_| "staging at limit")?;
        assert_eq!(
            report.get("staging"),
            Some(&serde_json::json!({"folders":1,"files":1023,"incomplete":false}))
        );
        fs::create_dir(staging.join("overflow"))?;
        assert!(portable_list(&root, None).is_err());
        assert_eq!(fs::read_dir(&staging)?.count(), 1025);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_review_phase_is_read_only() -> TestResult {
        let (root, mut event) = fixture()?;
        let control = root.join(".reliquary");
        let journal = control.join("journal");
        let (host, job) = (event.host, event.operation);
        let review = || inventory_unconfirmed(&root)?.review_phase(host, job, "save");
        assert!(review().is_err());
        assert!(!journal.exists());
        fs::create_dir(&journal)?;
        assert_eq!(review()?, None);
        assert_eq!(fs::read_dir(&journal)?.count(), 0);

        let first = journal.join(event.month()?);
        let intent = event.line()?;
        fs::write(&first, &intent)?;
        assert_eq!(review()?, Some(Phase::Intent));
        let held = inventory_unconfirmed(&root)?;
        assert_eq!(held.review_phase(host, Uuid::now_v7(), "save")?, None);
        assert!(held.review_phase(Uuid::now_v7(), job, "save").is_err());
        assert!(held.review_phase(host, job, "copy").is_err());
        // Same bytes under a different file identity invalidate a captured month.
        fs::rename(&first, root.join("held"))?;
        fs::write(&first, &intent)?;
        assert!(held.review_phase(host, job, "save").is_err());
        drop(held);
        assert_eq!(review()?, Some(Phase::Intent));

        // Historical torn tails remain untouched. Empty intervening months need no file.
        let original = format!("{intent}unfinished");
        fs::write(&first, &original)?;
        let held = inventory_unconfirmed(&root)?;
        event.time = "2020-03-01T00:00:00Z".into();
        let last = journal.join(event.month()?);
        let mut lines = String::new();
        for phase in [Phase::Prepared, Phase::Promoted, Phase::Completed] {
            event.phase = phase;
            if phase == Phase::Completed {
                event.result = "complete".into();
            }
            lines.push_str(&event.line()?);
            fs::write(&last, &lines)?;
            assert_eq!(review()?, Some(phase));
        }
        assert!(held.review_phase(host, job, "save").is_err());
        drop(held);
        assert_eq!(fs::read_to_string(&first)?, original);
        assert_eq!(fs::read_to_string(&last)?, lines);
        assert_eq!(fs::read_dir(&journal)?.count(), 2);
        assert_eq!(fs::read_dir(&control)?.count(), 2);
        assert!(!control.join("lock").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_review_phase_rejects_unreliable_journals() -> TestResult {
        let (root, mut event) = fixture()?;
        let journal = root.join(".reliquary/journal");
        fs::create_dir(&journal)?;
        let (host, job) = (event.host, event.operation);
        let review = || inventory_unconfirmed(&root)?.review_phase(host, job, "save");
        let first = journal.join(event.month()?);
        let intent = event.line()?;
        event.phase = Phase::Prepared;
        let prepared = event.line()?;
        event.phase = Phase::Promoted;
        let promoted = event.line()?;
        event.phase = Phase::Completed;
        let pending = event.line()?;
        event.phase = Phase::Intent;
        event.inputs = vec![Uuid::now_v7()];
        for bad in [
            "bad record\n".into(),
            format!("{intent}{intent}"),
            format!("{intent}{promoted}"),
            format!("{prepared}{intent}"),
            format!("{intent}{prepared}{promoted}{pending}"),
            event.line()?,
        ] {
            fs::write(&first, &bad)?;
            assert!(review().is_err());
            assert_eq!(fs::read_to_string(&first)?, bad);
        }
        let other = journal.join("2020-02.jsonl");
        fs::rename(&first, &other)?;
        fs::write(&other, &intent)?;
        assert!(review().is_err()); // valid record filed in the wrong month
        fs::write(&first, &intent)?;
        let size = (64_u64 << 20) - fs::metadata(&first)?.len() + 1;
        fs::File::create(&other)?.set_len(size)?;
        assert_eq!(review(), Err(Failure::io(std::io::ErrorKind::Unsupported)));
        assert_eq!(fs::metadata(&other)?.len(), size);
        fs::remove_file(other)?;
        event.time = jiff::Timestamp::now().to_string();
        let current = journal.join(event.month()?);
        fs::write(&current, b"partial")?;
        assert!(review().is_err());
        assert_eq!(fs::read(&current)?, b"partial");
        assert_eq!(fs::read_to_string(first)?, intent);
        assert!(!root.join(".reliquary/lock").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
