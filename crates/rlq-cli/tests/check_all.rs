#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Snapshot = BTreeMap<PathBuf, (u64, u64, SystemTime)>;
const SHORT: &str = env!("CARGO_BIN_EXE_rlq");
const LONG: &str = env!("CARGO_BIN_EXE_reliquary");
const ALL: &[&str] = &["check", "--no-repair"];

// Include directories to catch transient files and the private profile to catch
// history or identity changes even when the sealed payload was left alone.
fn snapshot(root: &Path) -> io::Result<Snapshot> {
    let mut files = Snapshot::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&path)? {
                pending.push(entry?.path());
            }
        }
        files.insert(path, (meta.ino(), meta.len(), meta.modified()?));
    }
    Ok(files)
}

#[test]
fn whole_vault_checks_every_copy_without_repair_or_history() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-check-all-{}", std::process::id()));
    fs::create_dir(&root)?;
    let vault = root.join("vault");
    let invoke = |bin: &str, profile: &str, args: &[&str], code: i32| -> Result<Value> {
        let output = Command::new(bin)
            .args(["--json", "--offline", "--vault"])
            .arg(&vault)
            .args(args)
            .env("HOME", &root)
            .env("RELIQUARY_HOME", root.join(profile))
            .output()?;
        let reply: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(output.status.code(), Some(code), "{args:?}: {reply}");
        assert_eq!(reply.get("ok"), Some(&json!(code == 0)));
        Ok(reply)
    };
    invoke(SHORT, "owner", &["vault", "create", "--yes"], 0)?;
    let empty = snapshot(&root)?;
    let result = invoke(LONG, "owner", ALL, 3)?;
    assert_eq!(result.pointer("/error/code"), Some(&json!("NOT_FOUND")));
    assert_eq!(snapshot(&root)?, empty);

    // Same bytes and relative path, with name order opposite creation order.
    let source = root.join("source");
    fs::create_dir(&source)?;
    fs::write(source.join("weights"), [7; 65536])?;
    let mut ids = Vec::new();
    for name in ["zeta", "alpha"] {
        let added = invoke(
            SHORT,
            "owner",
            &[
                "add",
                source.to_str().ok_or("path")?,
                "--name",
                name,
                "--yes",
            ],
            0,
        )?;
        ids.push(
            added
                .pointer("/data/model_id")
                .and_then(Value::as_str)
                .ok_or("id")?
                .to_owned(),
        );
    }
    let damaged_id = ids.first().ok_or("missing zeta")?.clone();
    ids.sort();
    assert_ne!(ids.first(), ids.last());
    let pristine = snapshot(&root)?;
    for extra in [
        &["--yes"][..],
        &["--dry-run"],
        &["--from", "other"],
        &["--restore-to", "spare"],
    ] {
        let error = invoke(SHORT, "owner", &[ALL, extra].concat(), 2)?;
        assert!(error.pointer("/error/inspection").is_none());
    }
    assert_eq!(snapshot(&root)?, pristine);

    let check = |profile: &str, damaged: bool| -> Result<()> {
        let before = snapshot(&root)?;
        let healthy = if profile == "owner" { 0 } else { 4 };
        let status = if damaged { 6 } else { healthy };
        let mut expected = Vec::new();
        for id in &ids {
            let hit = damaged && *id == damaged_id;
            let exit = if hit { 6 } else { healthy };
            let single = invoke(SHORT, profile, &["check", id, "--no-repair"], exit)?;
            let scan = single
                .pointer(if exit == 0 {
                    "/data"
                } else {
                    "/error/inspection"
                })
                .ok_or("inspection")?;
            assert_eq!(scan.pointer("/model/id"), Some(&json!(id)));
            assert_eq!(scan.get("integrity_matches"), Some(&json!(!hit)));
            assert_eq!(scan.get("intact"), Some(&json!(exit == 0)));
            expected.push(scan.clone());
        }
        let plain = Command::new(SHORT)
            .args(["--plain", "--offline", "--vault"])
            .arg(&vault)
            .args(ALL)
            .env("HOME", &root)
            .env("RELIQUARY_HOME", root.join(profile))
            .output()?;
        assert_eq!(plain.status.code(), Some(status));
        let text = format!(
            "{}{}",
            String::from_utf8(plain.stdout)?,
            String::from_utf8(plain.stderr)?
        );
        for label in ids.iter().map(String::as_str).chain(["alpha", "zeta"]) {
            assert!(text.contains(label), "{text}");
        }
        for bin in [SHORT, LONG] {
            let reply = invoke(bin, profile, ALL, status)?;
            assert_eq!(reply.get("action"), Some(&json!("check")));
            let path = if status == 0 {
                "/data/checks"
            } else {
                let code = if damaged {
                    "DAMAGED"
                } else {
                    "IDENTITY_UNCONFIRMED"
                };
                assert_eq!(reply.pointer("/error/code"), Some(&json!(code)));
                "/error/inspection/checks"
            };
            assert_eq!(reply.pointer(path), Some(&json!(expected)));
            assert_eq!(snapshot(&root)?, before);
        }
        Ok(())
    };
    check("owner", false)?;
    check("fresh", false)?;
    let directory = fs::read_dir(vault.join("models/zeta"))?
        .next()
        .ok_or("model")??
        .path();
    let payload = directory.join("files/weights");
    fs::write(&payload, [8; 65536])?;
    check("owner", true)?;
    check("fresh", true)?;
    assert_eq!(fs::read(payload)?, vec![8; 65536]);
    assert!(!root.join("fresh").exists());
    fs::remove_dir_all(root)?;
    Ok(())
}
