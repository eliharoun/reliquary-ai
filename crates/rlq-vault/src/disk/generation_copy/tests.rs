use super::*;

#[test]
fn signed_runs_preserve_state_and_refuse_conflicts() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&name)?;
    let local = base.mkdir("host")?;
    let key = local.identity_key(true)?;
    let v = Vault::create(&base, "vault", "test", &key, b"fixture")?;
    let host = local.local_id(true)?;
    let source = base.mkdir("input")?;
    source.put_new("data", b"inert")?;
    let seal = archive(
        &v,
        &local,
        host,
        &source,
        &Inventory::scan(&source)?,
        "demo",
    )?;
    let model = v.models.child("demo")?.child(&seal.leaf)?;
    let check = inspect(&v, &local, &model)?;
    assert!(check.chat_inputs(&v, &local, &model).is_err());
    // Exercise persistence independently with a test-only binding. No model runs.
    let binding = || GenerationBinding {
        profile: local.identity(),
        pin: check.pin.clone(),
        snapshot: check.snapshot.clone(),
        inputs: records::digest(b"weights"),
        template: records::digest(b"template"),
        limit: Some(4096),
    };
    binding().verify_selection(&v, &local, &model)?;
    let other = base.mkdir("other")?;
    other.remember(&check.pin)?;
    assert!(binding().verify_selection(&v, &other, &model).is_err());
    let home = tmp.join(&name).join("host");
    assert!(binding().watch_pin(&tmp.join(&name).join("other")).is_err());
    let watch = binding().watch_pin(&home)?;
    watch.verify()?;
    let marker = home.join(format!("{}-{}.pin", v.id, check.pin.model));
    let held = home.join("held");
    std::fs::rename(&marker, &held)?;
    assert!(watch.verify().is_err());
    local.remember(&check.pin)?;
    binding().verify_selection(&v, &local, &model)?;
    assert!(watch.verify().is_err());
    let fresh = binding().watch_pin(&home)?;
    let moved = tmp.join(&name).join("moved");
    std::fs::rename(&home, &moved)?;
    std::fs::create_dir(&home)?;
    assert!(fresh.verify().is_err());
    std::fs::remove_dir(&home)?;
    std::fs::rename(&moved, &home)?;
    fresh.verify()?;
    let runtime = || MeasuredRun {
        version: "v1.2.3",
        target: "linux-x64-cpu",
        signer: &check.pin.fingerprint,
        server: &check.pin.record,
        manifest: &check.pin.record,
        source: &check.pin.record,
        context: 2048,
        total_memory: 15 << 30,
        visible: 8,
        speed: 1234,
        correct: false,
    };
    let state = format!("{}.json", check.pin.model);
    let before = br#"{"custom":{"notes":["retained"]},"generations":[{"future":true}]}"#;
    v.state.put_new(&state, before)?;
    let root = tmp.join(&name).join("vault");
    let stale = v.generation(&root)?;
    drop(v.writer(host)?);
    assert!(stale.claim(&v, &root, host).is_err());
    let generation = v.generation(&root)?;
    assert!(generation.claim(&v, &tmp, host).is_err());
    let tx = generation.claim(&v, &root, host)?;
    assert!(generation.verify().is_err());
    let save = |measurement| binding().record(&tx, &local, &model, measurement);
    assert!(
        save(MeasuredRun {
            visible: 7,
            ..runtime()
        })
        .is_err()
    );
    assert!(
        save(MeasuredRun {
            context: 5000,
            ..runtime()
        })
        .is_err()
    );
    assert!(
        save(MeasuredRun {
            version: "../private",
            ..runtime()
        })
        .is_err()
    );
    assert_eq!(
        limited(&v.state, &state, LIMIT)?.as_deref(),
        Some(before.as_slice())
    );
    save(runtime())?;
    save(MeasuredRun {
        correct: true,
        ..runtime()
    })?;
    let rows = generations(&v, &local, check.pin.model)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.first().ok_or(BAD)?.chat_passed, Some(true));
    assert_eq!(rows.last().ok_or(BAD)?.chat_passed, Some(false));
    assert_eq!(rows.first().ok_or(BAD)?.memory_class_gib, 8);
    let raw = limited(&v.state, &state, LIMIT)?.ok_or(BAD)?;
    let data = records::parse(&raw).map_err(|_| BAD)?;
    assert_eq!(data.pointer("/custom/notes/0"), Some(&json!("retained")));
    assert_eq!(data.pointer("/generations/0/future"), Some(&json!(true)));
    let path = tmp.join(&name).join("vault/.reliquary/state").join(&state);
    let old = Stamp::read(&v.state.read(&state)?)?;
    std::fs::write(&path, b"{}")?;
    assert!(
        v.state
            .save_run(check.pin.model, Some(old), &raw, || Ok(()))
            .is_err()
    );
    assert_eq!(std::fs::read(&path)?, b"{}");
    for bad in [
        r#"{"min_reader":2}"#,
        r#"{"generations":null}"#,
        r#"{"a":1,"a":2}"#,
        &json!({"generations":vec![false;256]}).to_string(),
    ] {
        std::fs::write(&path, bad)?;
        assert!(save(runtime()).is_err());
        assert_eq!(std::fs::read(&path)?, bad.as_bytes());
    }
    let versions = v.root.mkdir("engines")?.mkdir("llama.cpp")?;
    for version in ["v1.2.3", "v1.2.4", "v1.2.5"] {
        versions.mkdir(version)?.put_new("fixture", b"x")?;
    }
    let review = |version| RuntimeRemoval::capture(&v, &local, version);
    assert!(review("v1.2.5")?.retained());
    std::fs::remove_file(&path)?;
    save(runtime())?;
    assert_eq!(generations(&v, &local, check.pin.model)?.len(), 1);
    let first = std::fs::read(&path)?;
    assert!(review("v1.2.3")?.retained());
    let mut stale = review("v1.2.4")?;
    assert!(!stale.retained());
    stale.selection(
        &versions.child("v1.2.4")?,
        &BTreeSet::from(["fixture".into()]),
    )?;
    save(MeasuredRun {
        version: "v1.2.4",
        ..runtime()
    })?;
    assert!(
        stale
            .apply(&v, &tx, Uuid::now_v7(), false, || Ok(()))
            .is_err()
    );
    assert!(review("v1.2.3")?.retained());
    assert!(review("v1.2.4")?.retained());
    assert!(!review("v1.2.5")?.retained());
    let dst = Vault::create(&base, "backup", "backup", &key, b"fixture")?;
    let copy = GenerationCopy::review(&v, &dst, &local, &check.pin)?.ok_or(BAD)?;
    let pin = Pin {
        vault: dst.id,
        ..check.pin.clone()
    };
    local.remember(&pin)?;
    copy.install(&v, &dst.writer(host)?, &local, &check.pin)?;
    assert!(protects(&dst, &local, pin.model, "v1.2.5").is_err());
    let acceptance = key.acceptance(&pin, &v.public_key).map_err(|_| BAD)?;
    dst.state
        .put_new(&format!("{}.acceptance.json", pin.model), &acceptance)?;
    assert!(!protects(&dst, &local, pin.model, "v1.2.5")?);
    assert!(protects(&dst, &local, pin.model, "v1.2.4")?);
    let full = std::fs::read(&path)?;
    std::fs::write(&path, first)?;
    assert!(review("v1.2.5")?.retained());
    assert!(save(runtime()).is_err());
    std::fs::remove_file(&path)?;
    assert!(review("v1.2.5")?.retained());
    assert!(save(runtime()).is_err());
    std::fs::write(&path, full)?;
    assert!(!review("v1.2.5")?.retained());
    std::fs::remove_file(
        tmp.join(&name)
            .join("host")
            .join(format!("{}-{}.runs", v.id, check.pin.model)),
    )?;
    assert!(review("v1.2.5")?.retained());
    save(runtime())?;
    assert!(review("v1.2.5")?.retained());
    model.child("files")?.put_new("unexpected", b"x")?;
    assert!(save(runtime()).is_err());
    drop(tx);
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}
