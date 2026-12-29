#![cfg(unix)]
// Keep this test in its own integration binary. During fs::copy a
// concurrent fork in a sibling test could inherit a writable descriptor
// until exec, preventing immediate execution of the copy on Linux.
use std::{fs, path::Path, process::Command};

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
    let sibling = root.join("sibling");
    let other_home = root.join("other-home");
    let created = Command::new(env!("CARGO_BIN_EXE_rlq"))
        .env_clear()
        .env("RELIQUARY_HOME", &other_home)
        .arg("--vault")
        .arg(&sibling)
        .args(["vault", "create", "--json", "--yes"])
        .output()?;
    assert!(created.status.success());
    fs::rename(other_home, root.join("other-hidden"))?;
    let model = fs::read_dir(vault.join("models/input"))?
        .next()
        .ok_or("missing")??
        .path();
    let kit = root.join("kit");
    let original = env!("CARGO_BIN_EXE_rlq-recover");
    let len = fs::metadata(original)?.len();
    assert!(len > 0);
    assert_eq!(fs::copy(original, &kit)?, len);
    assert_eq!(fs::metadata(&kit)?.len(), len);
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
    // Neither private profile is available to the copied recovery executable.
    // Refuse during planning, before even a temporary intent or stage is made.
    let protected = |parent: &Path| -> Result<(), Box<dyn std::error::Error>> {
        let snapshot = || {
            let mut names = fs::read_dir(parent)?
                .map(|entry| entry.map(|e| e.file_name()))
                .collect::<std::io::Result<Vec<_>>>()?;
            names.sort();
            Ok::<_, std::io::Error>((names, fs::metadata(parent)?.modified()?))
        };
        let before = snapshot()?;
        let output = parent.join("recovered");
        for mode in ["--dry-run", "--yes"] {
            let r = invoke("restore", &["--to", output.to_str().ok_or("path")?, mode])?;
            assert_eq!(r.status.code(), Some(2), "{mode} {parent:?}");
            let reply: serde_json::Value = serde_json::from_slice(&r.stdout)?;
            assert_eq!(
                reply.pointer("/error/code"),
                Some(&serde_json::json!("INVALID_INPUT"))
            );
            assert_eq!(snapshot()?, before, "{mode} changed {parent:?}");
        }
        Ok(())
    };
    protected(&vault)?;
    protected(&sibling.join("models"))?;
    // A detached copy may have lost the primary record and either backup.
    // Check each remaining marker independently, outside any vault.
    let detached = root.join("detached");
    let files = detached.join("files");
    fs::create_dir_all(&files)?;
    fs::set_permissions(&files, fs::Permissions::from_mode(0o700))?;
    fs::write(files.join("sample"), &data)?;
    fs::create_dir(detached.join("repair"))?;
    let ordinary = files.join("recovered");
    let preview = invoke(
        "restore",
        &["--to", ordinary.to_str().ok_or("path")?, "--dry-run"],
    )?;
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stdout)
    );
    for marker in ["repair/model.json.copy", "repair/model.json.sig.copy"] {
        fs::copy(model.join(marker), detached.join(marker))?;
        protected(&files)?;
        fs::remove_file(detached.join(marker))?;
    }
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
