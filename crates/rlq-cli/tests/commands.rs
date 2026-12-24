#![cfg(unix)]
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn script_parity() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-cli-{}", std::process::id()));
    fs::create_dir(&root)?;
    let vault = root.join("drive");
    let invoke =
        |bin: &str, args: &[&str], status: i32| -> Result<Value, Box<dyn std::error::Error>> {
            let out = Command::new(bin)
                .args(["--json", "--plain", "--offline", "--vault"])
                .arg(&vault)
                .args(args)
                .env("RELIQUARY_HOME", root.join("home"))
                .output()?;
            let value: Value = serde_json::from_slice(&out.stdout)?;
            assert_eq!(out.status.code(), Some(status), "{value}");
            assert_eq!(value.get("schema"), Some(&Value::from(1)));
            for line in String::from_utf8(out.stderr)?.lines() {
                serde_json::from_str::<Value>(line)?;
            }
            Ok(value)
        };
    let a = env!("CARGO_BIN_EXE_reliquary");
    let b = env!("CARGO_BIN_EXE_rlq");
    for bin in [a, b] {
        let err = invoke(bin, &["secret-sentinel"], 2)?;
        assert!(!err.to_string().contains("secret-sentinel"));
        invoke(bin, &["vault", "create"], 4)?;
        assert!(!vault.exists());
    }
    let p = invoke(a, &["vault", "create", "--dry-run"], 0)?;
    let path = root.join("plan");
    fs::write(&path, p.to_string())?;
    let args = ["--apply-plan", path.to_str().ok_or("path")?, "--yes"];
    invoke(b, &args, 0)?;
    invoke(a, &args, 4)?;
    assert_eq!(invoke(a, &["list"], 0)?, invoke(b, &["list"], 0)?);
    fs::create_dir(root.join("original"))?;
    fs::write(root.join("original/note"), b"test")?;
    let src = root.join("original");
    let src = src.to_str().ok_or("path")?;
    invoke(a, &["add", src, "--discover"], 0)?;
    invoke(a, &["save", src, "--dry-run"], 0)?;
    invoke(a, &["save", "https://example.invalid/weights", "--yes"], 5)?;
    invoke(a, &["add", src, "--yes"], 0)?;
    let verified = invoke(b, &["check", "original", "--no-repair"], 0)?;
    assert_eq!(verified.pointer("/data/intact"), Some(&Value::Bool(true)));
    invoke(a, &["remove", "original"], 4)?;
    invoke(b, &["check", "original", "--no-repair"], 0)?;
    fs::remove_dir_all(root)?;
    Ok(())
}
