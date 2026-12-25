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
    let engines = invoke(a, &["engines", "list"], 0)?;
    assert_eq!(
        engines.pointer("/data/engine_versions"),
        Some(&serde_json::json!([]))
    );
    invoke(b, &["engines", "list", "--check"], 5)?;
    assert!(!vault.join("engines").exists());
    let runtime = vault.join("engines/llama.cpp/v1.2.0/macos-arm64-metal");
    fs::create_dir_all(&runtime)?;
    fs::write(runtime.join("llama-server"), b"inert")?;
    let unknown = invoke(b, &["engines", "list"], 0)?;
    assert_eq!(
        unknown.pointer("/data/engine_versions/0/verified"),
        Some(&Value::Bool(false))
    );
    fs::remove_dir_all(vault.join("engines"))?;
    assert_eq!(invoke(a, &["list"], 0)?, invoke(b, &["list"], 0)?);
    fs::create_dir(root.join("original"))?;
    fs::write(root.join("original/note"), b"test")?;
    let src = root.join("original");
    let src = src.to_str().ok_or("path")?;
    invoke(a, &["add", src, "--discover"], 0)?;
    invoke(a, &["save", src, "--dry-run"], 0)?;
    invoke(a, &["save", "https://example.invalid/weights", "--yes"], 5)?;
    invoke(a, &["add", src, "--yes"], 0)?;
    let listed = invoke(a, &["list"], 0)?;
    assert_eq!(
        listed.pointer("/data/protection/0/current_models/0/status"),
        Some(&Value::from("recent"))
    );
    let detached = root.join("detached");
    fs::rename(&vault, &detached)?;
    let history = invoke(b, &["list", "original"], 0)?;
    assert_eq!(history.pointer("/data/offline"), Some(&Value::Bool(true)));
    assert_eq!(
        history.pointer("/data/models/0/name"),
        Some(&Value::from("original"))
    );
    assert!(!vault.exists());
    let row = history
        .pointer("/data/checks/0")
        .ok_or("no offline history")?;
    assert!(row.get("last_full").is_some_and(Value::is_string));
    assert_eq!(row.get("model_id"), listed.pointer("/data/models/0/id"));
    assert_eq!(row.get("last_fault"), Some(&Value::Null));
    assert_eq!(
        history.pointer("/data/protection"),
        Some(&serde_json::json!([]))
    );
    fs::rename(&detached, &vault)?;
    let verified = invoke(b, &["check", "original", "--no-repair"], 0)?;
    assert_eq!(verified.pointer("/data/intact"), Some(&Value::Bool(true)));
    let dir = fs::read_dir(vault.join("models/original"))?
        .next()
        .ok_or("missing")??
        .path();
    let progress = fs::read_dir(root.join("home"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "pass"))
        .ok_or("no full pass")?
        .with_extension("scan");
    fs::write(&progress, b"incomplete")?;
    let result = invoke(a, &["check", "original", "--quick"], 6)?;
    assert_eq!(
        result.pointer("/error/inspection/incomplete_scan"),
        Some(&Value::Bool(true))
    );
    let summary = invoke(b, &["list"], 0)?;
    assert_eq!(
        summary.pointer("/data/protection/0/current_models/0/status"),
        Some(&Value::from("unconfirmed"))
    );
    invoke(b, &["check", "original", "--no-repair"], 0)?;
    assert_eq!(fs::read(&progress)?, b"incomplete");
    let interrupted = invoke(a, &["vault", "list"], 0)?;
    assert_eq!(
        interrupted.pointer("/data/checks/0/incomplete_scan"),
        Some(&Value::Bool(true))
    );
    invoke(a, &["check", "original", "--yes"], 0)?;
    assert_eq!(fs::read(&progress)?, b"done");
    let before = fs::read(root.join("home/drives.json"))?;
    let q = invoke(a, &["check", "original", "--quick"], 0)?;
    assert_eq!(q.pointer("/data/unchanged"), Some(&Value::Bool(true)));
    assert!(q.pointer("/data/intact").is_none());
    invoke(a, &["check", "original", "--quick", "--yes"], 2)?;
    let note = dir.join("files/note");
    let modified = fs::metadata(&note)?.modified()?;
    fs::write(&note, b"edit")?;
    fs::File::options()
        .write(true)
        .open(&note)?
        .set_modified(modified)?;
    invoke(b, &["check", "original", "--quick"], 6)?;
    let changed = invoke(a, &["list"], 0)?;
    assert_eq!(
        changed.pointer("/data/protection/0/current_models/0/status"),
        Some(&Value::from("changed"))
    );
    assert_eq!(fs::read(root.join("home/drives.json"))?, before);
    assert_eq!(fs::read(&note)?, b"edit");
    invoke(b, &["check", "original", "--yes"], 0)?;
    assert_eq!(fs::read(note)?, b"test");
    fs::rename(&vault, &detached)?;
    let repaired = invoke(b, &["list", "original"], 0)?;
    let row = repaired.pointer("/data/checks/0").ok_or("history")?;
    assert_eq!(
        row.pointer("/last_fault/damaged_blocks"),
        Some(&Value::from(1))
    );
    assert!(
        row.pointer("/last_fault/time")
            .is_some_and(Value::is_string)
    );
    assert_eq!(row.get("incomplete_scan"), Some(&Value::Bool(false)));
    let catalog = invoke(a, &["vault", "list"], 0)?;
    assert_eq!(catalog.pointer("/data/checks/0"), Some(row));
    let key = row.get("vault_id").and_then(Value::as_str).ok_or("id")?;
    assert_eq!(
        catalog.pointer(&format!("/data/drives/{key}/label")),
        Some(&Value::from("drive"))
    );
    let plain = Command::new(a)
        .args(["--plain", "--offline", "vault", "list"])
        .env_clear()
        .env("RELIQUARY_HOME", root.join("home"))
        .output()?;
    let out = String::from_utf8(plain.stdout)?;
    assert!(
        plain.status.success()
            && out.contains("Damage last recorded")
            && out.contains("Last full check passed")
            && out.contains(key)
    );
    let fault = progress.with_extension("fault");
    let original = fs::read(&fault)?;
    let mut altered: Value = serde_json::from_slice(&original)?;
    *altered.get_mut("record").ok_or("missing record")? = Value::from("0".repeat(64));
    fs::write(&fault, altered.to_string())?;
    invoke(a, &["vault", "list"], 6)?;
    fs::write(&fault, original)?;
    assert!(!vault.exists());
    fs::rename(&detached, &vault)?;
    invoke(a, &["check", "original", "--yes"], 0)?;
    assert_eq!(
        invoke(a, &["vault", "list"], 0)?.pointer("/data/checks/0/last_fault"),
        row.get("last_fault")
    );
    let record = dir.join("model.json");
    let sig = dir.join("model.json.sig");
    let raw = fs::read(&record)?;
    let signature = fs::read(&sig)?;
    let sums = dir.join("SHA256SUMS");
    let expected = fs::read(&sums)?;
    fs::remove_file(&record)?;
    fs::remove_file(&sig)?;
    fs::write(&sums, b"incorrect")?;
    invoke(b, &["check", "original", "--no-repair"], 6)?;
    assert!(!record.exists());
    invoke(a, &["check", "original", "--yes"], 0)?;
    assert_eq!(fs::read(&record)?, raw);
    assert_eq!(fs::read(&sig)?, signature);
    assert_eq!(fs::read(&sums)?, expected);
    fs::write(&sig, b"untrusted")?;
    let error = invoke(b, &["check", "original", "--no-repair"], 6)?;
    assert_eq!(
        error.pointer("/error/inspection/altered"),
        Some(&Value::Bool(true))
    );
    invoke(a, &["check", "original", "--yes"], 6)?;
    assert_eq!(fs::read(&sig)?, b"untrusted");
    fs::write(&sig, signature)?;
    let vault_json = vault.join(".reliquary/vault.json");
    let bytes = fs::read(&vault_json)?;
    let mut changed: Value = serde_json::from_slice(&bytes)?;
    *changed.get_mut("also_trusted").ok_or("trust")? = serde_json::json!(["other"]);
    fs::write(&vault_json, changed.to_string())?;
    invoke(a, &["check", "original", "--yes"], 6)?;
    fs::write(vault_json, bytes)?;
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

#[test]
fn f06_scoped_provider_discovery() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-discover-{}", std::process::id()));
    fs::create_dir(&root)?;
    let ollama = root.join("ollama");
    let hf = root.join("hub");
    let lm = root.join(".lmstudio/models/demo/fixture");
    let commit = "b".repeat(40);
    let id = "manifests/registry.example/test/small/latest";
    fs::create_dir_all(ollama.join("manifests/registry.example/test/small"))?;
    fs::write(ollama.join(id), b"{}")?;
    fs::create_dir_all(hf.join("models--demo--small/snapshots").join(&commit))?;
    fs::create_dir_all(&lm)?;
    fs::write(lm.join("fixture.gguf"), b"invalid")?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rlq"))
            .env_clear()
            .env("HOME", &root)
            .env("RELIQUARY_HOME", root.join("private"))
            .env("HF_HUB_CACHE", &hf)
            .env("OLLAMA_MODELS", &ollama)
            .args(["--json", "--offline", "add", "--discover"])
            .args(args)
            .output()
    };
    let all = run(&[])?;
    assert!(
        all.status.success(),
        "{}",
        String::from_utf8_lossy(&all.stdout)
    );
    let value: Value = serde_json::from_slice(&all.stdout)?;
    let options = value
        .pointer("/data/candidates")
        .and_then(Value::as_array)
        .ok_or("candidates")?;
    assert_eq!(options.len(), 3);
    for expected in [id, commit.as_str()] {
        assert!(
            options
                .iter()
                .any(|o| o.get("item").and_then(Value::as_str) == Some(expected))
        )
    }
    assert!(
        options
            .iter()
            .all(|o| o.get("verified") == Some(&Value::Bool(false)))
    );
    assert!(run(&["--source", "ollama"])?.status.success());
    assert!(!run(&["--yes"])?.status.success());
    assert!(!root.join("private").exists());
    assert_eq!(fs::read(ollama.join(id))?, b"{}");
    assert_eq!(fs::read(lm.join("fixture.gguf"))?, b"invalid");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn permanent_requires_exact_approval() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-delete-{}", std::process::id()));
    fs::create_dir(&root)?;
    let source = root.join("source");
    fs::create_dir(&source)?;
    fs::write(source.join("original"), b"untouched")?;
    let vault = root.join("vault");
    let cli = |args: &[&str], code: i32| -> Result<Value, Box<dyn std::error::Error>> {
        let out = Command::new(env!("CARGO_BIN_EXE_rlq"))
            .args(["--offline", "--json", "--vault"])
            .arg(&vault)
            .args(args)
            .env("RELIQUARY_HOME", root.join("local"))
            .output()?;
        let value: Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(out.status.code(), Some(code), "{value}");
        Ok(value)
    };
    cli(&["vault", "create", "--yes"], 0)?;
    let mut ids = Vec::new();
    for name in ["one", "two", "three"] {
        let output = cli(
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
            output
                .pointer("/data/model_id")
                .and_then(Value::as_str)
                .ok_or("id")?
                .to_owned(),
        );
    }
    let first = ids.first().ok_or("model")?;
    let preview = cli(&["remove", first, "--now", "--dry-run"], 0)?;
    assert_eq!(preview.pointer("/data/permanent"), Some(&Value::Bool(true)));
    let path = root.join("plan");
    fs::write(&path, preview.to_string())?;
    let path = path.to_str().ok_or("path")?;
    cli(&["remove", first, "--now", "--yes"], 4)?;
    cli(&["--apply-plan", path, "--yes"], 4)?;
    cli(&["remove", first, "--now", "--permanently"], 4)?;
    cli(
        &[
            "--apply-plan",
            path,
            "--yes",
            "--permanently",
            "remove",
            "two",
            "--now",
        ],
        4,
    )?;
    cli(&["--apply-plan", path, "--yes", "--permanently"], 0)?;
    cli(&["--apply-plan", path, "--yes", "--permanently"], 4)?;
    cli(&["list", "one"], 3)?;
    cli(&["remove", "two", "--yes"], 0)?;
    let old = cli(&["trash", "empty", "--dry-run"], 0)?;
    fs::write(path, old.to_string())?;
    cli(&["remove", "three", "--yes"], 0)?;
    cli(&["--apply-plan", path, "--yes", "--permanently"], 4)?;
    cli(&["trash", "empty", "--yes"], 4)?;
    cli(
        &["trash", "empty", "--model", "two", "--yes", "--permanently"],
        2,
    )?;
    let second = ids.get(1).ok_or("second")?;
    cli(
        &[
            "trash",
            "empty",
            "--model",
            second,
            "--yes",
            "--permanently",
        ],
        0,
    )?;
    assert_eq!(fs::read_dir(vault.join(".reliquary/trash"))?.count(), 1);
    cli(&["undo", "--yes"], 0)?;
    cli(&["check", "three", "--no-repair"], 0)?;
    let group = vault.join("models/three");
    let dir = fs::read_dir(group)?.next().ok_or("sealed")??.path();
    std::os::unix::fs::symlink(source.join("original"), dir.join("link"))?;
    cli(&["remove", "three", "--now", "--yes", "--permanently"], 6)?;
    assert!(dir.join("model.json").exists());
    fs::remove_file(dir.join("link"))?;
    cli(&["remove", "three", "--yes"], 0)?;
    cli(
        &[
            "add",
            source.to_str().ok_or("path")?,
            "--name",
            "four",
            "--yes",
        ],
        0,
    )?;
    cli(&["remove", "four", "--yes"], 0)?;
    let batch = cli(&["trash", "empty", "--dry-run"], 0)?;
    assert_eq!(
        batch
            .pointer("/data/deletions")
            .and_then(Value::as_array)
            .ok_or("targets")?
            .len(),
        2
    );
    fs::write(path, batch.to_string())?;
    cli(&["--apply-plan", path, "--yes", "--permanently"], 0)?;
    assert_eq!(fs::read_dir(vault.join(".reliquary/trash"))?.count(), 0);
    cli(&["undo", "--yes"], 3)?;
    assert_eq!(fs::read(source.join("original"))?, b"untouched");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn guarded_plan_paths_and_vault_selection() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir()
        .canonicalize()?
        .join(format!("selection-{}", std::process::id()));
    fs::create_dir(&base)?;
    let run = |args: &[&str],
               env: Option<&str>,
               status: i32|
     -> Result<Value, Box<dyn std::error::Error>> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rlq"));
        cmd.env_clear()
            .env("RELIQUARY_HOME", base.join("home"))
            .current_dir(&base)
            .args(["--offline", "--json"])
            .args(args);
        if let Some(v) = env {
            cmd.env("RELIQUARY_VAULT", v);
        }
        let r = cmd.output()?;
        let v: Value = serde_json::from_slice(&r.stdout)?;
        assert_eq!(r.status.code(), Some(status), "{v}");
        Ok(v)
    };
    let first = base.join("first");
    let second = base.join("second");
    let a = first.to_str().ok_or("first")?;
    let b = second.to_str().ok_or("second")?;
    run(&["vault", "list"], None, 0)?;
    assert!(!base.join("home").exists());
    let plan = run(&["vault", "create", a, "--dry-run"], None, 0)?;
    fs::create_dir(base.join("plans"))?;
    let file = base.join("plans/valid");
    fs::write(&file, plan.to_string())?;
    let apply =
        |path: &str, status| run(&["--vault", a, "--apply-plan", path, "--yes"], None, status);
    symlink("plans", base.join("linked"))?;
    symlink("plans/valid", base.join("alias"))?;
    apply("linked/valid", 2)?;
    apply("alias", 2)?;
    fs::hard_link(&file, base.join("hard"))?;
    apply("plans/valid", 2)?;
    fs::remove_file(base.join("hard"))?;
    assert!(!first.exists());
    apply("plans/valid", 0)?;
    fs::create_dir(base.join("payload"))?;
    fs::write(base.join("payload/file"), b"example")?;
    run(
        &[
            "add",
            base.join("payload").to_str().ok_or("payload")?,
            "--yes",
        ],
        None,
        0,
    )?;
    run(&["list"], None, 0)?;
    run(&["vault", "create", b, "--yes"], None, 0)?;
    let before = fs::read(base.join("home/drives.json"))?;
    let ambiguous = run(&["list"], None, 4)?;
    assert_eq!(
        ambiguous.pointer("/error/code").and_then(Value::as_str),
        Some("VAULT_AMBIGUOUS")
    );
    assert_eq!(
        ambiguous
            .pointer("/error/vault_ids")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    let selected = run(&["--vault", a, "list"], Some(b), 0)?;
    assert_eq!(selected, run(&["list"], Some(a), 0)?);
    assert_ne!(selected, run(&["list"], Some(b), 0)?);
    assert!(
        matches!(rlq_actions::select_vault(&base.join("home"), &first.join("reliquary/rlq"),false),Ok(rlq_actions::VaultChoice::Known(v)) if v==first)
    );
    run(&["vault", "list"], None, 0)?;
    use std::os::unix::fs::PermissionsExt;
    let config = base.join("home/config.toml");
    let known = rlq_actions::history(&base.join("home")).map_err(|_| "history")?;
    let id = known
        .drives
        .iter()
        .find(|(_, d)| d.path == b)
        .ok_or("second id")?
        .0;
    let setting = format!("default_vault = '{id}'\n");
    fs::write(&config, &setting)?;
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
    assert_eq!(run(&["list"], None, 0)?, run(&["list"], Some(b), 0)?);
    assert_eq!(selected, run(&["list"], Some(a), 0)?);
    assert!(
        matches!(rlq_actions::select_vault(&base.join("home"), &first.join("bin/rlq"),false),Ok(rlq_actions::VaultChoice::Known(v)) if v==first)
    );
    for invalid in [
        setting.repeat(2),
        "default_vault = '00000000-0000-7000-8000-000000000001'".into(),
        "default_vault = '/tmp'".into(),
        "offline = false".into(),
        "#".repeat(4097),
    ] {
        fs::write(&config, invalid)?;
        assert!(rlq_actions::select_vault(&base.join("home"), &base, false).is_err());
    }
    fs::write(&config, &setting)?;
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644))?;
    assert!(rlq_actions::select_vault(&base.join("home"), &base, false).is_err());
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
    fs::hard_link(&config, base.join("other"))?;
    assert!(rlq_actions::select_vault(&base.join("home"), &base, false).is_err());
    fs::remove_file(&config)?;
    symlink("../other", &config)?;
    assert!(rlq_actions::select_vault(&base.join("home"), &base, false).is_err());
    fs::remove_file(&config)?;
    fs::rename(base.join("other"), &config)?;
    fs::rename(&second, base.join("gone"))?;
    assert!(rlq_actions::select_vault(&base.join("home"), &base, false).is_err());
    assert!(
        matches!(rlq_actions::select_vault(&base.join("home"), &base,true),Ok(rlq_actions::VaultChoice::Known(v)) if v==second)
    );
    fs::rename(&first, &second)?;
    run(&["list"], None, 6)?;
    fs::rename(&second, &first)?;
    fs::remove_file(&config)?;
    assert_eq!(selected, run(&["list"], None, 0)?);
    symlink(&first, &second)?;
    let fault = run(&["list"], None, 6)?;
    assert_eq!(fault.get("ok"), Some(&Value::Bool(false)));
    assert_eq!(fs::read(base.join("home/drives.json"))?, before);
    fs::remove_dir_all(base)?;
    Ok(())
}
