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

#[test]
fn standalone_recovery() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-kit-{}", std::process::id()));
    fs::create_dir(&root)?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    let vault = root.join("vault");
    let home = root.join("home");
    let source = root.join("input");
    fs::create_dir(&source)?;
    let data = vec![71; 3 * 65536];
    fs::write(source.join("sample"), &data)?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rlq"))
            .env_clear()
            .env("RELIQUARY_HOME", &home)
            .arg("--vault")
            .arg(&vault)
            .args(args)
            .args(["--json", "--yes"])
            .output()
    };
    assert!(run(&["vault", "create"])?.status.success());
    assert!(
        run(&["add", source.to_str().ok_or("path")?])?
            .status
            .success()
    );
    let evidence = root.join("evidence");
    let r = run(&[
        "recovery",
        "export",
        "input",
        "--to",
        evidence.to_str().ok_or("path")?,
        "--with-index",
    ])?;
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    fs::rename(home, root.join("hidden"))?;
    let model = fs::read_dir(vault.join("models/input"))?
        .next()
        .ok_or("missing")??
        .path();
    let kit = root.join("kit");
    fs::copy(env!("CARGO_BIN_EXE_rlq-recover"), &kit)?;
    let invoke = |verb: &str, extra: &[&str]| {
        Command::new(&kit)
            .env_clear()
            .current_dir(&root)
            .arg(verb)
            .arg(&model)
            .arg("--evidence")
            .arg(&evidence)
            .args(extra)
            .arg("--json")
            .output()
    };
    assert!(invoke("verify", &[])?.status.success());
    let file = model.join("files/sample");
    let mut broken = data.clone();
    *broken.first_mut().ok_or("data")? = 0;
    fs::write(&file, &broken)?;
    assert_eq!(invoke("verify", &[])?.status.code(), Some(6));
    let dest = root.join("restored");
    let to = dest.to_str().ok_or("path")?;
    assert_eq!(invoke("restore", &["--to", to])?.status.code(), Some(4));
    assert!(!dest.exists());
    let r = invoke("restore", &["--to", to, "--yes"])?;
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    assert_eq!(fs::read(dest.join("files/sample"))?, data);
    assert_eq!(fs::read(file)?, broken);
    assert!(!invoke("restore", &["--to", to, "--yes"])?.status.success());
    fs::remove_dir_all(root)?;
    Ok(())
}
