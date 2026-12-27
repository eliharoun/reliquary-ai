#![forbid(unsafe_code)]
#![cfg(unix)]
use rlq_actions::*;
use std::fs;
#[test]
fn r05_f38_pure_pinned_single_use() -> std::result::Result<(), Fault> {
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let root = root.canonicalize().map_err(|_| Fault::Storage)?;
    let cx = Context::new(root.join("local"), root.join("vault"), true)?;
    let input = Input::Create {
        name: "Backup".into(),
    };
    let p = cx.plan(input.clone())?;
    assert_eq!(fs::read_dir(&root).map_err(|_| Fault::Storage)?.count(), 0);
    let mut tampered = p.clone();
    tampered.destination = "other".into();
    assert_eq!(
        cx.apply(&input, &tampered, Approval::script(&tampered), |_| {})
            .err(),
        Some(Fault::Changed)
    );
    let mut expired = p.clone();
    expired.expires_at = expired.created_at;
    expired.plan_hash = expired.digest()?;
    assert_eq!(
        cx.apply(&input, &expired, Approval::script(&expired), |_| {})
            .err(),
        Some(Fault::Expired)
    );
    let mut changed = p.clone();
    changed.execution = true;
    changed.plan_hash = changed.digest()?;
    assert_eq!(
        cx.apply(&input, &changed, Approval::script(&changed), |_| {})
            .err(),
        Some(Fault::Changed)
    );
    let bytes = serde_json::to_vec(&p).map_err(|_| Fault::Invalid)?;
    assert_eq!(Plan::parse(&bytes)?, p);
    assert!(Plan::parse(br#"{"action":"a","action":"b"}"#).is_err());
    let mut events = Vec::new();
    cx.apply(&input, &p, Approval::script(&p), |e| events.push(e))?;
    assert_eq!(events.len(), 2);
    assert!(cx.apply(&input, &p, Approval::script(&p), |_| {}).is_err());
    assert!(cx.list()?.is_empty());
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn registration_survives_disconnect() -> Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let root = root.canonicalize().map_err(|_| Fault::Storage)?;
    let cx = Context::new(root.join("home"), root.join("drive"), true)?;
    for input in [
        Input::Create {
            name: "Archive".into(),
        },
        Input::Register,
    ] {
        let plan = cx.plan(input.clone())?;
        cx.apply(&input, &plan, Approval::script(&plan), |_| {})?;
    }
    fs::rename(root.join("drive"), root.join("unplugged")).map_err(|_| Fault::Storage)?;
    let remembered = cx.catalogue()?;
    assert_eq!(remembered.drives.len(), 1);
    assert!(remembered.drives.values().all(|v| v.independent.is_none()));
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn add_copy_remove_undo() -> Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let root = root.canonicalize().map_err(|_| Fault::Storage)?;
    let source = root.join("source");
    fs::create_dir(&source).map_err(|_| Fault::Storage)?;
    fs::write(source.join("notes"), b"original").map_err(|_| Fault::Storage)?;
    let context = |name: &str| Context::new(root.join("home"), root.join(name), true);
    let a = context("first")?;
    let b = context("second")?;
    let execute = |cx: &Context, input: Input| {
        let plan = cx.plan(input.clone())?;
        cx.apply(&input, &plan, Approval::script(&plan), |_| {})
    };
    for cx in [&a, &b] {
        execute(
            cx,
            Input::Create {
                name: "test".into(),
            },
        )?;
    }
    let add = Input::Add {
        name: "archive".into(),
        source: source.to_string_lossy().into(),
        kind: "folder".into(),
        item: None,
    };
    let plan = a.plan(add.clone())?;
    assert_eq!(plan.copy_bytes, 8);
    fs::write(source.join("notes"), b"modified").map_err(|_| Fault::Storage)?;
    assert!(
        a.apply(&add, &plan, Approval::script(&plan), |_| {})
            .is_err()
    );
    let model = execute(&a, add)?.model_id.ok_or(Fault::Missing)?;
    execute(
        &a,
        Input::Copy {
            to: root.join("second").to_string_lossy().into(),
            model: model.clone(),
            from: vec![],
        },
    )?;
    let copy = Input::Copy {
        to: root.join("second").to_string_lossy().into(),
        model: model.clone(),
        from: vec![],
    };
    let risk = a
        .plan(Input::Remove {
            model: model.clone(),
        })?
        .removal
        .ok_or(Fault::Missing)?;
    assert!(risk.at_risk);
    assert_eq!(risk.same_volume_history.len(), 1);
    assert_eq!(risk.independent_backups_confirmed, 0);
    let skip = a.plan(copy.clone())?;
    assert_eq!(skip.copy_bytes, 0);
    assert_eq!(
        skip.backup.as_ref().map(|b| &b.mode),
        Some(&CopyMode::Verified)
    );
    assert!(skip.backup.as_ref().is_some_and(|b| b.same_volume));
    let location = b.list()?.into_iter().next().ok_or(Fault::Missing)?.location;
    let target = root
        .join("second/models")
        .join(location)
        .join("files/notes");
    fs::write(&target, b"bad-copy").map_err(|_| Fault::Storage)?;
    assert_eq!(
        a.apply(&copy, &skip, Approval::script(&skip), |_| {}).err(),
        Some(Fault::Changed)
    );
    let refresh = a.plan(copy.clone())?;
    assert_eq!(
        refresh.backup.as_ref().map(|b| &b.mode),
        Some(&CopyMode::Repair)
    );
    assert_eq!(fs::read(&target).map_err(|_| Fault::Storage)?, b"bad-copy");
    execute(&a, copy.clone())?;
    assert_eq!(fs::read(&target).map_err(|_| Fault::Storage)?, b"modified");
    let pin = root.join("home").join(format!(
        "{}-{model}.pin",
        skip.vault_id.as_ref().ok_or(Fault::Invalid)?
    ));
    fs::remove_file(&pin).map_err(|_| Fault::Storage)?;
    let reconcile = a.plan(copy.clone())?;
    assert_eq!(
        reconcile.backup.as_ref().map(|b| &b.mode),
        Some(&CopyMode::Reconcile)
    );
    assert!(!pin.exists());
    execute(&a, copy.clone())?;
    assert!(pin.exists());
    assert_eq!(b.list()?.len(), 1);
    let acceptance = root
        .join("second/.reliquary/state")
        .join(format!("{model}.acceptance.json"));
    let original = fs::read(&acceptance).map_err(|_| Fault::Storage)?;
    fs::write(&acceptance, b"{}").map_err(|_| Fault::Storage)?;
    assert!(a.plan(copy).is_err());
    fs::write(acceptance, original).map_err(|_| Fault::Storage)?;
    execute(
        &a,
        Input::Priority {
            model: model.clone(),
            high: true,
        },
    )?;
    execute(
        &a,
        Input::Remove {
            model: model.clone(),
        },
    )?;
    assert!(a.list()?.is_empty());
    assert!(b.inspect(&model)?.intact);
    execute(&a, Input::Undo)?;
    assert!(a.inspect(&model)?.intact);
    assert!(a.plan(Input::Undo).is_err());
    assert_eq!(
        fs::read(source.join("notes")).map_err(|_| Fault::Storage)?,
        b"modified"
    );
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn provider_containment() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use rlq_source::import::inventory;
    use rlq_vault::{fsx::Directory, records::digest};
    use std::os::unix::fs::symlink;
    let dir = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&dir)?;
    let dir = dir.canonicalize()?;
    let root = Directory::absolute(&dir)?;
    let commit = "a".repeat(40);
    let snap = dir.join("snapshots").join(&commit);
    fs::create_dir_all(&snap)?;
    fs::create_dir(dir.join("blobs"))?;
    let hash = digest(b"data");
    let file = dir.join("blobs").join(&hash);
    fs::write(&file, b"data")?;
    symlink(format!("../../blobs/{hash}"), snap.join("inside"))?;
    assert_eq!(inventory(&root, "hf_cache", Some(&commit))?.total()?, 4);
    let git_id = "6320cd248dd8aeaab759d5871f8781b5c0505172";
    let notes = dir.join("blobs").join(git_id);
    fs::write(&notes, b"data")?;
    symlink(format!("../../blobs/{git_id}"), snap.join("notes"))?;
    assert_eq!(inventory(&root, "hf_cache", Some(&commit))?.total()?, 8);
    exercise_import(&dir, "hf_cache", Some(commit.clone()))?;
    fs::write(&notes, b"oops")?;
    assert!(inventory(&root, "hf_cache", Some(&commit)).is_err());
    fs::write(&notes, b"data")?;
    assert_eq!(fs::read(snap.join("inside"))?, b"data");
    assert!(snap.join("inside").is_symlink());
    symlink(format!("../../../blobs/{hash}"), snap.join("outside"))?;
    assert!(inventory(&root, "hf_cache", Some(&commit)).is_err());
    assert!(inventory(&root, "folder", None).is_err());
    fs::create_dir(dir.join("manifests"))?;
    let blob = dir.join(format!("blobs/sha256-{hash}"));
    fs::write(&blob, b"data")?;
    let layer = serde_json::json!({"mediaType":"application/vnd.ollama.image.model","size":4,"digest":format!("sha256:{hash}")});
    let doc = serde_json::json!({"schemaVersion":2,"config":{"mediaType":"config","digest":format!("sha256:{hash}"),"size":4},"layers":[layer]});
    fs::write(dir.join("manifests/test"), doc.to_string())?;
    let check = || inventory(&root, "ollama", Some("manifests/test"));
    assert_eq!(check()?.files.len(), 2);
    fs::write(&blob, b"oops")?;
    assert!(check().is_err());
    assert_eq!(fs::read(file)?, b"data");
    assert_eq!(fs::read(blob)?, b"oops");
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn f06_lmstudio_validates_shard_map_before_copy()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&path)?;
    let path = path.canonicalize()?;
    let dir = rlq_vault::fsx::Directory::absolute(&path)?;
    let shard = "model-00001-of-00001.safetensors";
    let mut header = br#"{"tensor":{"dtype":"U8","shape":[4],"data_offsets":[0,4]}}"#.to_vec();
    header.resize(header.len().next_multiple_of(8), b' ');
    let bytes = [
        (header.len() as u64).to_le_bytes().as_slice(),
        &header,
        b"data",
    ]
    .concat();
    fs::write(path.join(shard), &bytes)?;
    let inspect = || rlq_source::import::inventory(&dir, "lmstudio", None);
    assert!(inspect().is_err());
    let index = path.join("model.safetensors.index.json");
    fs::write(&index, br#"{"weight_map":{"tensor":"wrong.safetensors"}}"#)?;
    assert!(inspect().is_err());
    fs::write(
        &index,
        serde_json::json!({"weight_map":{"tensor":shard}}).to_string(),
    )?;
    assert_eq!(inspect()?.files.len(), 2);
    exercise_import(&path, "lmstudio", None)?;
    assert_eq!(fs::read(path.join(shard))?, bytes);
    fs::remove_dir_all(path)?;
    Ok(())
}

fn exercise_import(
    path: &std::path::Path,
    kind: &str,
    item: Option<String>,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let tmp = std::env::temp_dir()
        .canonicalize()?
        .join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&tmp)?;
    let cx = Context::new(tmp.join("home"), tmp.join("drive"), true).map_err(|_| "context")?;
    for input in [
        Input::Create {
            name: "Trial".into(),
        },
        Input::Add {
            name: "fixture".into(),
            source: path.to_str().ok_or("path")?.into(),
            kind: kind.into(),
            item,
        },
    ] {
        let p = cx.plan(input.clone()).map_err(|_| "preview")?;
        assert!(!p.network && !p.execution);
        cx.apply(&input, &p, Approval::script(&p), |_| {})
            .map_err(|_| "apply")?;
    }
    assert!(cx.inspect("fixture").map_err(|_| "verify")?.intact);
    fs::remove_dir_all(tmp)?;
    Ok(())
}

#[test]
fn shared_agent_reservations() -> std::result::Result<(), Fault> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let make = || Context::new(root.join("private"), root.join("drive"), true);
    let first = make()?;
    let input = Input::Create {
        name: "Backup".into(),
    };
    let p = first.plan(input.clone())?;
    first.apply(&input, &p, Approval::script(&p), |_| {})?;
    let hold = first.reserve_transfer(30_000_000_000)?;
    assert!(make()?.reserve_transfer(20_000_000_001).is_err());
    hold.settle(10_000_000_000)?;
    drop(make()?.reserve_transfer(40_000_000_000)?);
    assert!(first.reserve_transfer(1).is_err());
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}

#[test]
fn r05_bind_existing_profile_host_and_fresh_parent() -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(uuid::Uuid::now_v7().to_string());
    let parent = tmp.join("profiles");
    let home = parent.join("local");
    let vault = tmp.join("vault");
    let mkdir = |path: &std::path::Path| {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|_| Fault::Storage)
    };
    mkdir(&tmp)?;
    mkdir(&parent)?;
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let create = Input::Create {
        name: "test".into(),
    };
    let plan = cx.plan(create.clone())?;
    let apply = |p: &Plan| cx.apply(&p.input, p, Approval::script(p), |_| {});
    fs::rename(&parent, tmp.join("original")).map_err(|_| Fault::Storage)?;
    mkdir(&parent)?;
    assert_eq!(apply(&plan).err(), Some(Fault::Changed));
    assert!(!home.exists() && !vault.exists());
    let fresh = cx.plan(create.clone())?;
    mkdir(&home)?;
    assert_eq!(apply(&fresh).err(), Some(Fault::Changed));
    assert!(
        fs::read_dir(&home)
            .map_err(|_| Fault::Storage)?
            .next()
            .is_none()
    );
    apply(&cx.plan(create)?)?;
    let next = cx.plan(Input::Register)?;
    let saved = parent.join("saved");
    fs::rename(&home, &saved).map_err(|_| Fault::Storage)?;
    mkdir(&home)?;
    for entry in fs::read_dir(&saved).map_err(|_| Fault::Storage)? {
        let entry = entry.map_err(|_| Fault::Storage)?;
        fs::copy(entry.path(), home.join(entry.file_name())).map_err(|_| Fault::Storage)?;
    }
    assert_eq!(apply(&next).err(), Some(Fault::Changed));
    let new_plan = cx.plan(Input::Register)?;
    let host = home.join("host.id");
    let original = fs::read(&host).map_err(|_| Fault::Storage)?;
    fs::write(&host, uuid::Uuid::now_v7().to_string()).map_err(|_| Fault::Storage)?;
    assert_eq!(apply(&new_plan).err(), Some(Fault::Changed));
    fs::write(&host, original).map_err(|_| Fault::Storage)?;
    apply(&new_plan)?;
    fs::remove_dir_all(tmp).map_err(|_| Fault::Storage)
}

#[test]
fn reservation_refuses_replaced_profile_and_host() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(uuid::Uuid::now_v7().to_string());
    let home = root.join("private");
    let original = root.join("original");
    let create = || -> Result<()> {
        fs::create_dir(&home).map_err(|_| Fault::Storage)?;
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).map_err(|_| Fault::Storage)
    };
    fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    create()?;
    let context = Context::new(home.clone(), root.join("vault"), true)?;
    let hold = context.reserve_transfer(100)?;
    fs::rename(&home, &original).map_err(|_| Fault::Storage)?;
    create()?;
    for name in ["host.id", "usage.json"] {
        fs::copy(original.join(name), home.join(name)).map_err(|_| Fault::Storage)?;
    }
    let usage = home.join("usage.json");
    let read = || fs::read(&usage).map_err(|_| Fault::Storage);
    let before = read()?;
    assert!(hold.settle(1).is_err());
    assert_eq!(read()?, before);
    assert!(!home.join("lock").exists());
    let held = context.reserve_transfer(50)?;
    let before = read()?;
    fs::write(home.join("host.id"), uuid::Uuid::now_v7().to_string())
        .map_err(|_| Fault::Storage)?;
    assert!(held.settle(2).is_err());
    assert_eq!(read()?, before);
    fs::set_permissions(&usage, fs::Permissions::from_mode(0o644)).map_err(|_| Fault::Storage)?;
    assert!(context.reserve_transfer(1).is_err());
    assert_eq!(read()?, before);
    fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
