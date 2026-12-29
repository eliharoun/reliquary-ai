#![cfg(unix)]
#![forbid(unsafe_code)]
use rlq_actions::*;
use std::{fs, path::Path, process::Command};

fn context(root: &Path) -> Result<Context> {
    Context::new(root.join("local"), root.join("vault"), true)
}
fn apply(cx: &Context, input: Input) -> Result<Output> {
    let p = cx.plan(input.clone())?;
    cx.apply(&input, &p, Approval::script(&p), |_| {})
}
#[test]
fn c19_c20_move_recovery() -> Result<()> {
    const MARKER: &str = "RLQ_TEST_MOVE_CHILD";
    if let Some(path) = std::env::var_os(MARKER) {
        let root = std::path::PathBuf::from(path);
        let cx = context(&root)?;
        let input = if root.join("undo").exists() {
            Input::Undo
        } else {
            Input::Remove {
                model: "sample".into(),
            }
        };
        let p = cx.plan(input.clone())?;
        cx.apply(&input, &p, Approval::script(&p), |e| {
            if e.phase == "promoted" {
                std::process::exit(77)
            }
        })?;
        return Err(Fault::Invalid);
    }
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    let io = |_: std::io::Error| Fault::Storage;
    fs::create_dir(&root).map_err(io)?;
    let root = root.canonicalize().map_err(io)?;
    let source = root.join("source");
    fs::create_dir(&source).map_err(io)?;
    fs::write(source.join("sample"), b"original").map_err(io)?;
    let cx = context(&root)?;
    apply(
        &cx,
        Input::Create {
            name: "vault".into(),
        },
    )?;
    let id = apply(
        &cx,
        Input::Add {
            name: "sample".into(),
            source: source.to_string_lossy().into(),
            kind: "folder".into(),
            item: None,
        },
    )?
    .model_id
    .ok_or(Fault::Missing)?;
    let crash = || -> Result<()> {
        let status = Command::new(std::env::current_exe().map_err(io)?)
            .args(["--exact", "c19_c20_move_recovery"])
            .env(MARKER, &root)
            .status()
            .map_err(io)?;
        assert_eq!(status.code(), Some(77));
        Ok(())
    };
    crash()?;
    let state = root.join("local/drives.json");
    let before = fs::read(&state).map_err(io)?;
    for _ in 0..2 {
        let after = context(&root)?;
        assert!(after.list()?.is_empty());
        assert_eq!(after.catalogue()?.trash.len(), 1);
        after.plan(Input::Undo)?;
    }
    assert_eq!(fs::read(&state).map_err(io)?, before);
    let item = cx.catalogue()?.trash.pop().ok_or(Fault::Missing)?;
    let original = root.join("vault/models").join(item.original.location);
    fs::create_dir(&original).map_err(io)?;
    assert!(cx.plan(Input::Undo).is_err());
    assert!(original.is_dir());
    fs::remove_dir(&original).map_err(io)?;
    fs::write(root.join("undo"), []).map_err(io)?;
    crash()?;
    for _ in 0..2 {
        let after = context(&root)?;
        assert!(after.inspect(&id)?.intact);
        assert!(after.catalogue()?.trash.is_empty());
        assert!(after.plan(Input::Undo).is_err());
    }
    apply(&cx, Input::Check { model: id })?;
    let c = cx.catalogue()?;
    for action in ["remove", "undo"] {
        assert_eq!(c.history.iter().filter(|row| row.1 == action).count(), 1);
    }
    assert_eq!(
        fs::read(original.join("files/sample")).map_err(io)?,
        b"original"
    );
    fs::remove_dir_all(root).map_err(io)
}

#[test]
fn undo_add_and_priority_once() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(uuid::Uuid::now_v7().to_string());
    let io = |_: std::io::Error| Fault::Storage;
    fs::create_dir(&root).map_err(io)?;
    let src = root.join("input");
    fs::create_dir(&src).map_err(io)?;
    fs::write(src.join("content"), b"original").map_err(io)?;
    let cx = context(&root)?;
    apply(
        &cx,
        Input::Create {
            name: "vault".into(),
        },
    )?;
    let add = Input::Add {
        source: src.to_string_lossy().into(),
        kind: "folder".into(),
        item: None,
        name: "first".into(),
    };
    let id = apply(&cx, add.clone())?.model_id.ok_or(Fault::Missing)?;
    let plan = cx.plan(Input::Undo)?;
    assert!(plan.removal.is_some());
    assert!(cx.inspect(&id)?.intact);
    apply(&cx, Input::Undo)?;
    assert!(cx.list()?.is_empty());
    assert!(cx.plan(Input::Undo).is_err());
    assert_eq!(cx.catalogue()?.trash.len(), 1);
    let second = apply(&cx, add.clone())?.model_id.ok_or(Fault::Missing)?;
    assert_ne!(id, second);
    let stale = cx.plan(Input::Undo)?;
    let content = cx.inspect(&second)?.model.content_id;
    apply(
        &cx,
        Input::Priority {
            model: second.clone(),
            high: true,
        },
    )?;
    assert_eq!(cx.catalogue()?.high.get(&content), Some(&true));
    assert!(
        cx.apply(&Input::Undo, &stale, Approval::script(&stale), |_| {})
            .is_err()
    );
    apply(&cx, Input::Undo)?;
    assert!(!cx.catalogue()?.high.contains_key(&content));
    assert!(cx.plan(Input::Undo).is_err());
    assert_eq!(apply(&cx, add)?.model_id, Some(second.clone()));
    assert!(cx.plan(Input::Undo).is_err());
    let goal = |copies| Input::CopyGoal {
        model: second.clone(),
        copies,
    };
    assert_eq!(cx.plan(goal(Some(0))).err(), Some(Fault::Invalid));
    let old = cx.plan(goal(Some(3)))?;
    apply(&cx, goal(Some(1)))?;
    let c = cx.catalogue()?;
    assert_eq!(c.goals.get(&content), Some(&1));
    let protection = cx.protection(&cx.list()?, &c)?;
    let group = protection.first().ok_or(Fault::Missing)?;
    assert_eq!(group.copy_goal, Some(1));
    assert!(group.at_risk);
    assert_eq!(group.independent_backups_confirmed, 0);
    assert_eq!(
        cx.apply(&goal(Some(3)), &old, Approval::script(&old), |_| {})
            .err(),
        Some(Fault::Changed)
    );
    apply(&cx, goal(Some(1)))?;
    apply(&cx, Input::Undo)?;
    assert!(!cx.catalogue()?.goals.contains_key(&content));
    assert!(cx.plan(Input::Undo).is_err());
    apply(&cx, goal(Some(3)))?;
    apply(&cx, goal(None))?;
    assert!(cx.catalogue()?.goals.is_empty());
    apply(&cx, Input::Undo)?;
    assert_eq!(cx.catalogue()?.goals.get(&content), Some(&3));
    assert!(cx.inspect(&second)?.intact);
    assert_eq!(fs::read(src.join("content")).map_err(io)?, b"original");
    fs::remove_dir_all(root).map_err(io)
}

#[test]
fn incremental_vault_copy_revalidates_and_preserves_destination() -> Result<()> {
    const MARKER: &str = "RLQ_TEST_BATCH_CHILD";
    if let Some(path) = std::env::var_os(MARKER) {
        let root = std::path::PathBuf::from(path);
        let cx = context(&root)?;
        let input = Input::CopyAll {
            to: root.join("backup").to_string_lossy().into(),
        };
        let plan = cx.plan(input.clone())?;
        cx.apply(&input, &plan, Approval::script(&plan), |event| {
            if event.phase == "model_done" {
                std::process::exit(77);
            }
        })?;
        return Err(Fault::Invalid);
    }
    let io = |_: std::io::Error| Fault::Storage;
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root).map_err(io)?;
    let root = root.canonicalize().map_err(io)?;
    let a = context(&root)?;
    let dst = root.join("backup");
    let b = Context::new(root.join("local"), dst.clone(), true)?;
    for cx in [&a, &b] {
        apply(
            cx,
            Input::Create {
                name: "test".into(),
            },
        )?;
    }
    let to = dst.to_string_lossy().to_string();
    let all = Input::CopyAll { to: to.clone() };
    assert_eq!(a.plan(all.clone()).err(), Some(Fault::Missing));
    let add = |cx: &Context, name: &str| -> Result<String> {
        let path = root.join(name);
        fs::create_dir(&path).map_err(io)?;
        fs::write(path.join("notes"), name).map_err(io)?;
        apply(
            cx,
            Input::Add {
                name: name.into(),
                source: path.to_string_lossy().into(),
                kind: "folder".into(),
                item: None,
            },
        )?
        .model_id
        .ok_or(Fault::Missing)
    };
    let retained = add(&b, "extra")?;
    let first = add(&a, "first")?;
    apply(
        &a,
        Input::Copy {
            model: first.clone(),
            to,
            from: vec![],
        },
    )?;
    let second = add(&a, "second")?;
    let plan = a.plan(all.clone())?;
    assert_eq!(plan.batch.len(), 2);
    assert_eq!(plan.copy_bytes, 6);
    assert!(plan.batch.iter().all(|e| e.backup.same_volume));
    assert!(
        plan.batch
            .iter()
            .any(|e| e.model.id == first && e.backup.mode == CopyMode::Verified)
    );
    assert!(
        plan.batch
            .iter()
            .any(|e| e.model.id == second && e.backup.mode == CopyMode::Create)
    );
    let target = dst
        .join("models")
        .join(
            b.list()?
                .into_iter()
                .find(|m| m.id == first)
                .ok_or(Fault::Missing)?
                .location,
        )
        .join("files/notes");
    fs::write(&target, b"wrong").map_err(io)?;
    assert_eq!(
        a.apply(&all, &plan, Approval::script(&plan), |_| {}).err(),
        Some(Fault::Changed)
    );
    assert_eq!(b.list()?.len(), 2);
    let fresh = a.plan(all.clone())?;
    assert!(
        fresh
            .batch
            .iter()
            .any(|e| e.model.id == first && e.backup.mode == CopyMode::Repair)
    );
    assert_eq!(fs::read(&target).map_err(io)?, b"wrong");
    let status = Command::new(std::env::current_exe().map_err(io)?)
        .args([
            "--exact",
            "incremental_vault_copy_revalidates_and_preserves_destination",
        ])
        .env(MARKER, &root)
        .status()
        .map_err(io)?;
    assert_eq!(status.code(), Some(77));
    assert_eq!(b.list()?.len(), 2);
    assert_eq!(fs::read(&target).map_err(io)?, b"first");
    assert_eq!(
        a.apply(&all, &fresh, Approval::script(&fresh), |_| {})
            .err(),
        Some(Fault::Changed)
    );
    let fresh = a.plan(all.clone())?;
    assert!(
        fresh
            .batch
            .iter()
            .any(|e| e.model.id == first && e.backup.mode == CopyMode::Verified)
    );
    a.apply(&all, &fresh, Approval::script(&fresh), |_| {})?;
    assert_eq!(fs::read(&target).map_err(io)?, b"first");
    assert_eq!(
        a.apply(&all, &fresh, Approval::script(&fresh), |_| {})
            .err(),
        Some(Fault::Replay)
    );
    assert_eq!(a.plan(all.clone())?.copy_bytes, 0);
    apply(
        &a,
        Input::Remove {
            model: first.clone(),
        },
    )?;
    apply(&a, all)?;
    let ids = b.list()?.into_iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(ids.len(), 3);
    for id in [first, second, retained] {
        assert!(ids.contains(&id));
    }
    fs::remove_dir_all(root).map_err(io)?;
    Ok(())
}

#[test]
fn permanent_batch_crashes() -> Result<()> {
    const CHILD: &str = "RLQ_TEST_DISPOSAL_CHILD";
    let io = |_: std::io::Error| Fault::Storage;
    if let Some(path) = std::env::var_os(CHILD) {
        let root = std::path::PathBuf::from(path);
        let cx = context(&root)?;
        let plan: Plan = serde_json::from_slice(&fs::read(root.join("plan")).map_err(io)?)
            .map_err(|_| Fault::Invalid)?;
        let stop = std::env::var("RLQ_TEST_PHASE").map_err(|_| Fault::Invalid)?;
        cx.apply(
            &plan.input,
            &plan,
            Approval::permanent(&plan, plan.confirmation()?)?,
            |e| {
                if e.phase == stop {
                    std::process::exit(77)
                }
            },
        )?;
        return Err(Fault::Invalid);
    }
    for (direct, phase) in [
        (true, "delete-staged"),
        (true, "delete-retired"),
        (false, "delete-intent"),
        (false, "delete-staged"),
        (false, "delete-retired"),
        (false, "delete-finished"),
    ] {
        let root = std::env::temp_dir()
            .canonicalize()
            .map_err(io)?
            .join(uuid::Uuid::now_v7().to_string());
        let source = root.join("source");
        fs::create_dir_all(&source).map_err(io)?;
        let cx = context(&root)?;
        apply(
            &cx,
            Input::Create {
                name: "vault".into(),
            },
        )?;
        for name in ["first", "second"] {
            fs::write(source.join("payload"), name).map_err(io)?;
            let id = apply(
                &cx,
                Input::Add {
                    name: name.into(),
                    source: source.to_string_lossy().into(),
                    kind: "folder".into(),
                    item: None,
                },
            )?
            .model_id
            .ok_or(Fault::Missing)?;
            if direct {
                break;
            }
            apply(&cx, Input::Remove { model: id })?;
        }
        let input = if direct {
            Input::Destroy {
                model: "first".into(),
            }
        } else {
            Input::EmptyTrash { model: None }
        };
        let p = cx.plan(input.clone())?;
        assert_eq!(p.deletions.len(), if direct { 1 } else { 2 });
        fs::write(
            root.join("plan"),
            serde_json::to_vec(&p).map_err(|_| Fault::Invalid)?,
        )
        .map_err(io)?;
        let status = Command::new(std::env::current_exe().map_err(io)?)
            .args(["--exact", "permanent_batch_crashes"])
            .env(CHILD, &root)
            .env("RLQ_TEST_PHASE", phase)
            .status()
            .map_err(io)?;
        assert_eq!(status.code(), Some(77));
        let state = root.join("local/drives.json");
        let before = fs::read(&state).map_err(io)?;
        let stage = root.join("vault/.reliquary/staging").join(format!(
            "delete-{}-{}",
            p.plan_id,
            p.deletions.first().ok_or(Fault::Invalid)?.model.id
        ));
        let residual = matches!(phase, "delete-staged" | "delete-retired");
        assert_eq!(stage.exists(), residual);
        assert_eq!(
            cx.unfinished()?
                .iter()
                .any(|j| j.action == "delete" && j.operation_id == p.plan_id),
            residual
        );
        if phase == "delete-staged" {
            let receipt = root.join("local").join(format!("{}.receipt", p.plan_id));
            fs::write(&receipt, b"wrong").map_err(io)?;
            assert!(cx.catalogue().is_err());
            fs::write(&receipt, p.plan_hash.as_bytes()).map_err(io)?;
            fs::rename(&stage, root.join("saved")).map_err(io)?;
            fs::create_dir(&stage).map_err(io)?;
            assert!(cx.catalogue().is_err());
            fs::remove_dir(&stage).map_err(io)?;
            fs::rename(root.join("saved"), &stage).map_err(io)?;
        }
        let finish = Input::FinishDeletion {
            model: p.deletions.first().ok_or(Fault::Invalid)?.model.id.clone(),
        };
        if !residual {
            assert!(cx.plan(finish.clone()).is_err());
        }
        if direct {
            let c = cx.catalogue()?;
            assert!(c.drives.values().all(|d| d.models.is_empty()));
            assert!(c.inverse.is_empty());
            assert!(cx.plan(Input::Undo).is_err());
            assert_eq!(fs::read(&state).map_err(io)?, before);
            let old = cx.plan(finish.clone())?;
            if phase == "delete-staged" {
                cx.apply(
                    &finish,
                    &old,
                    Approval::permanent(&old, old.confirmation()?)?,
                    |_| {},
                )?;
                assert!(!stage.exists());
                assert!(cx.catalogue()?.drives.values().all(|d| d.models.is_empty()));
                fs::remove_dir_all(root).map_err(io)?;
                continue;
            }
            let mut tampered: serde_json::Value =
                serde_json::from_slice(&before).map_err(|_| Fault::Invalid)?;
            let ticket = tampered
                .get_mut("model_removals")
                .and_then(|m| m.as_object_mut())
                .and_then(|m| m.values_mut().next())
                .and_then(|pair| pair.get_mut(1))
                .ok_or(Fault::Invalid)?;
            *ticket =
                serde_json::Value::String(format!("{} ", ticket.as_str().ok_or(Fault::Invalid)?));
            fs::write(
                &state,
                serde_json::to_vec(&tampered).map_err(|_| Fault::Invalid)?,
            )
            .map_err(io)?;
            assert!(cx.plan(finish.clone()).is_err());
            fs::write(&state, &before).map_err(io)?;
            let payload = stage.join("files/payload");
            fs::remove_file(payload).map_err(io)?;
            assert!(
                cx.apply(
                    &finish,
                    &old,
                    Approval::permanent(&old, old.confirmation()?)?,
                    |_| {}
                )
                .is_err()
            );
            let fresh = cx.plan(finish.clone())?;
            assert_eq!(old.files.len(), fresh.files.len() + 1);
            assert!(
                cx.apply(&finish, &fresh, Approval::script(&fresh), |_| {})
                    .is_err()
            );
            assert!(Approval::permanent(&fresh, "wrong").is_err());
            // Exit after the final unlink but before the host catalogue is saved.
            fs::write(
                root.join("plan"),
                serde_json::to_vec(&fresh).map_err(|_| Fault::Invalid)?,
            )
            .map_err(io)?;
            let status = Command::new(std::env::current_exe().map_err(io)?)
                .args(["--exact", "permanent_batch_crashes"])
                .env(CHILD, &root)
                .env("RLQ_TEST_PHASE", "delete-finished")
                .status()
                .map_err(io)?;
            assert_eq!(status.code(), Some(77));
            assert!(!stage.exists());
            assert_eq!(cx.catalogue()?.interrupted_deletions().len(), 1);
            let forget = Input::Forget {
                vault: p.vault_id.clone().ok_or(Fault::Invalid)?,
            };
            let disconnected = Context::new(root.join("local"), root.join("unmounted"), true)?;
            assert!(matches!(cx.plan(forget.clone()), Err(Fault::Changed)));
            assert!(matches!(
                disconnected.plan(forget.clone()),
                Err(Fault::Changed)
            ));
            let stale = cx.plan(finish.clone())?;
            assert_eq!(stale.destination, "RELIQUARY_HOME/drives.json");
            assert!(stale.files.is_empty());
            assert!(stale.clears_deletion_hint());
            assert!(!fresh.clears_deletion_hint());
            std::os::unix::fs::symlink(root.join("absent"), &stage).map_err(io)?;
            assert!(cx.plan(finish.clone()).is_err());
            fs::remove_file(&stage).map_err(io)?;
            fs::write(&stage, b"unrelated").map_err(io)?;
            assert!(cx.plan(finish.clone()).is_err());
            assert_eq!(fs::read(&stage).map_err(io)?, b"unrelated");
            fs::remove_file(&stage).map_err(io)?;
            assert!(
                cx.apply(&finish, &stale, Approval::script(&stale), |_| {})
                    .is_err()
            );
            fs::create_dir(&stage).map_err(io)?;
            fs::write(stage.join("new"), b"preserve").map_err(io)?;
            assert!(
                cx.apply(
                    &finish,
                    &stale,
                    Approval::permanent(&stale, stale.confirmation()?)?,
                    |_| {}
                )
                .is_err()
            );
            assert_eq!(fs::read(stage.join("new")).map_err(io)?, b"preserve");
            fs::rename(&stage, root.join("replacement")).map_err(io)?;
            let retry = cx.plan(finish.clone())?;
            cx.apply(
                &finish,
                &retry,
                Approval::permanent(&retry, retry.confirmation()?)?,
                |_| {},
            )?;
            assert!(cx.catalogue()?.interrupted_deletions().is_empty());
            assert!(!stage.exists());
            assert!(cx.plan(finish).is_err());
            apply(&disconnected, forget)?;
            assert!(disconnected.catalogue()?.drives.is_empty());
            assert!(root.join("vault/.reliquary/vault.json").exists());
            fs::remove_dir_all(root).map_err(io)?;
            continue;
        }
        let expected = if phase == "delete-intent" { 2 } else { 1 };
        for _ in 0..2 {
            assert_eq!(cx.catalogue()?.trash.len(), expected);
            assert_eq!(cx.plan(input.clone())?.deletions.len(), expected);
        }
        assert_eq!(fs::read(&state).map_err(io)?, before);
        assert!(matches!(
            cx.apply(
                &input,
                &p,
                Approval::permanent(&p, p.confirmation()?)?,
                |_| {}
            ),
            Err(Fault::Replay)
        ));
        let fresh = cx.plan(input.clone())?;
        assert!(
            cx.apply(&input, &fresh, Approval::script(&fresh), |_| {})
                .is_err()
        );
        cx.apply(
            &input,
            &fresh,
            Approval::permanent(&fresh, fresh.confirmation()?)?,
            |_| {},
        )?;
        assert!(cx.catalogue()?.trash.is_empty());
        if residual {
            let payload = stage.join("files/payload");
            assert_eq!(fs::read(&payload).map_err(io)?, b"first");
            let extra = stage.join("extra");
            fs::create_dir(&extra).map_err(io)?;
            assert!(cx.plan(finish.clone()).is_err());
            fs::remove_dir(extra).map_err(io)?;
            if phase == "delete-retired" {
                fs::write(&payload, b"other").map_err(io)?;
                assert!(cx.plan(finish.clone()).is_err());
                assert!(payload.exists());
            } else {
                let plan = cx.plan(finish.clone())?;
                cx.apply(
                    &finish,
                    &plan,
                    Approval::permanent(&plan, plan.confirmation()?)?,
                    |_| {},
                )?;
                assert!(!stage.exists());
            }
        }
        fs::remove_dir_all(root).map_err(io)?;
    }
    Ok(())
}

#[test]
fn desktop_interrupted_deletion() -> Result<()> {
    const CHILD: &str = "RLQ_TEST_DESKTOP_DELETE_CHILD";
    let io = |_: std::io::Error| Fault::Storage;
    if let Some(path) = std::env::var_os(CHILD) {
        let root = std::path::PathBuf::from(path);
        let model = std::env::var("RLQ_TEST_DELETE_MODEL").map_err(|_| Fault::Invalid)?;
        let phase = std::env::var("RLQ_TEST_PHASE").map_err(|_| Fault::Invalid)?;
        let input = match phase.as_str() {
            "delete-staged" | "delete-retired" => Input::EmptyTrash {
                model: Some(model.clone()),
            },
            "delete-finished" => Input::FinishDeletion {
                model: model.clone(),
            },
            _ => return Err(Fault::Invalid),
        };
        let desktop = Context::desktop(root.join("local"), root.join("vault"))?;
        let review = DesktopReview::purge(desktop, input)?;
        let hash = review.plan().plan_hash.clone();
        review.approve_typed(&hash, Some(&model), |event| {
            if event.phase == phase {
                std::process::exit(77);
            }
        })?;
        return Err(Fault::Invalid);
    }

    for interrupted in ["delete-staged", "delete-retired"] {
        let root = std::env::temp_dir()
            .canonicalize()
            .map_err(io)?
            .join(uuid::Uuid::now_v7().to_string());
        let source = root.join("source");
        fs::create_dir_all(&source).map_err(io)?;
        fs::write(source.join("payload"), b"original").map_err(io)?;
        let cx = context(&root)?;
        let vault = apply(
            &cx,
            Input::Create {
                name: "vault".into(),
            },
        )?
        .vault_id;
        let model = apply(
            &cx,
            Input::Add {
                name: "sample".into(),
                source: source.to_string_lossy().into(),
                kind: "folder".into(),
                item: None,
            },
        )?
        .model_id
        .ok_or(Fault::Missing)?;
        apply(
            &cx,
            Input::Remove {
                model: model.clone(),
            },
        )?;

        let crash = |phase: &str| -> Result<()> {
            let status = Command::new(std::env::current_exe().map_err(io)?)
                .args(["--exact", "desktop_interrupted_deletion"])
                .env(CHILD, &root)
                .env("RLQ_TEST_DELETE_MODEL", &model)
                .env("RLQ_TEST_PHASE", phase)
                .status()
                .map_err(io)?;
            assert_eq!(status.code(), Some(77));
            Ok(())
        };
        let finish = Input::FinishDeletion {
            model: model.clone(),
        };
        let desktop = || Context::desktop(root.join("local"), root.join("vault"));
        let review = || DesktopReview::purge(desktop()?, finish.clone());
        let confirm = |r: DesktopReview| {
            let hash = r.plan().plan_hash.clone();
            r.approve_typed(&hash, Some(&model), |_| {})
        };
        let refusals = || -> Result<()> {
            let r = review()?;
            let hash = r.plan().plan_hash.clone();
            assert_eq!(r.approve(&hash, |_| {}).err(), Some(Fault::Restricted));
            let r = review()?;
            let hash = r.plan().plan_hash.clone();
            assert_eq!(
                r.approve_typed(&hash, Some(&vault), |_| {}).err(),
                Some(Fault::Invalid)
            );
            assert_eq!(
                review()?.approve_typed("wrong", Some(&model), |_| {}).err(),
                Some(Fault::Changed)
            );
            // A consumed plan is refused even with the correct hash and model ID.
            let r = review()?;
            let receipt = root
                .join("local")
                .join(format!("{}.receipt", r.plan().plan_id));
            fs::write(&receipt, r.plan().plan_hash.as_bytes()).map_err(io)?;
            assert_eq!(confirm(r).err(), Some(Fault::Replay));
            Ok(())
        };
        assert!(review().is_err());
        crash(interrupted)?;
        let state = root.join("local/drives.json");
        let before = fs::read(&state).map_err(io)?;
        let r = review()?;
        let plan = r.plan();
        assert_eq!(plan.confirmation()?, model);
        assert_eq!(plan.vault_id.as_ref(), Some(&vault));
        assert!(plan.permanent && !plan.clears_deletion_hint());
        assert_eq!(plan.files, cx.plan(finish.clone())?.files);
        let pending = cx.unfinished()?;
        let operation = pending
            .iter()
            .find(|j| j.action == "delete")
            .ok_or(Fault::Missing)?;
        let job = uuid::Uuid::parse_str(&operation.operation_id).map_err(|_| Fault::Invalid)?;
        let relative = format!(".reliquary/staging/delete-{job}-{model}");
        assert_eq!(plan.destination, format!("VAULT/{relative}"));
        let stage = root.join("vault").join(relative);
        let payload = stage.join("files/payload");
        refusals()?;
        assert_eq!(fs::read(&state).map_err(io)?, before);
        assert_eq!(fs::read(&payload).map_err(io)?, b"original");
        let receipt = root.join("local").join(format!("{job}.receipt"));
        let original = fs::read(&receipt).map_err(io)?;
        fs::write(&receipt, b"bad").map_err(io)?;
        assert!(review().is_err());
        assert!(confirm(r).is_err());
        fs::write(&receipt, original).map_err(io)?;
        let r = review()?;
        fs::write(stage.join("extra"), b"preserve").map_err(io)?;
        assert!(review().is_err());
        assert!(confirm(r).is_err());
        assert_eq!(fs::read(stage.join("extra")).map_err(io)?, b"preserve");
        fs::remove_file(stage.join("extra")).map_err(io)?;
        // Unlinks can begin only after the catalogue retires the original.
        if interrupted == "delete-retired" {
            let stale = review()?;
            fs::remove_file(&payload).map_err(io)?;
            assert!(confirm(stale).is_err());
            assert!(stage.join("model.json").exists());
        }
        assert_eq!(fs::read(&state).map_err(io)?, before);
        crash("delete-finished")?;
        assert!(!stage.exists());
        let r = review()?;
        assert!(r.plan().clears_deletion_hint() && r.plan().files.is_empty());
        assert_eq!(r.plan().destination, "RELIQUARY_HOME/drives.json");
        refusals()?;
        fs::create_dir(&stage).map_err(io)?;
        fs::write(stage.join("extra"), b"replacement").map_err(io)?;
        assert!(confirm(r).is_err());
        assert_eq!(fs::read(stage.join("extra")).map_err(io)?, b"replacement");
        fs::rename(&stage, root.join("replacement")).map_err(io)?;
        confirm(review()?)?;
        assert!(cx.catalogue()?.interrupted_deletions().is_empty());
        assert!(review().is_err());
        assert_eq!(fs::read(source.join("payload")).map_err(io)?, b"original");
        fs::remove_dir_all(root).map_err(io)?;
    }
    Ok(())
}
