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
    assert!(cx.inspect(&second)?.intact);
    assert_eq!(fs::read(src.join("content")).map_err(io)?, b"original");
    fs::remove_dir_all(root).map_err(io)
}
