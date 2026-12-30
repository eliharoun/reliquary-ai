use super::*;

#[test]
fn retained_restart_binds_original_work_and_preserves_new_streams() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let local = base.mkdir("host")?;
    let key = local.identity_key(true)?;
    let host = local.local_id(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let tx = v.writer(host)?;
    for legacy in [false, true] {
        let job = Uuid::now_v7();
        let work = v.staging.mkdir(&job.to_string())?;
        let repair = work.mkdir("repair")?;
        repair.put_new("index.bin", b"old")?;
        let streams =
            BTreeMap::from([("index.bin".into(), Stamp::read(&repair.read("index.bin")?)?)]);
        let retained = RetainedRepair::register(&tx, &local, job, &work, &repair, &streams)?;
        let name = retained.to_string();
        let receipt = format!("retained-{name}.receipt");
        if legacy {
            // Reproduce a pre-origin host record and check its exact shape.
            let mut ticket = RetainedRepair::ticket(&v, &local, retained)?;
            ticket.origin = None;
            let raw = ticket.sign(&key)?;
            assert!(!raw.contains("\"origin\""));
            let path = tmp.join(&fixture).join("host").join(receipt);
            std::fs::write(path, raw)?;
        }
        work.promote("repair", repair.identity(), &v.staging, &name)?;
        let review = || RetainedRepair::review(&v, &local, retained);
        let replacement = work.mkdir("repair")?;
        replacement.put_new("index.bin", b"new")?;
        if !legacy {
            let pending = review()?;
            let dir = tmp.join(&fixture).join("vault/.reliquary/staging");
            let old = dir.join(job.to_string());
            let moved = dir.join("detached");
            std::fs::rename(&old, &moved)?;
            v.staging.mkdir(&job.to_string())?;
            assert!(review().is_err());
            assert!(pending.apply(&tx, &local, Uuid::now_v7()).is_err());
            assert_eq!(id(&v.staging.child(&name)?), id(&repair));
            std::fs::remove_dir(&old)?;
            std::fs::rename(moved, old)?;
        }
        review()?.apply(&tx, &local, Uuid::now_v7())?;
        assert!(maybe(v.staging.child(&name))?.is_none());
        assert_eq!(
            limited(&replacement, "index.bin", 8)?.as_deref(),
            Some(b"new".as_slice())
        );
    }
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}

#[test]
fn legacy_disposal_uses_original_signed_bytes_without_selecting_siblings() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let key = base.mkdir("host")?.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let tx = v.writer(Uuid::now_v7())?;
    let group = v.models.mkdir("group")?;
    let keep = group.mkdir("keep")?;
    keep.put_new("data", b"keep")?;
    let model = Uuid::now_v7();
    let operation = Uuid::now_v7();
    let staged = format!("delete-{operation}-{model}");
    let original = group.mkdir("old")?;
    original.put_new("data", b"fixture")?;
    let files = BTreeMap::from([("data".to_string(), Stamp::read(&original.read("data")?)?)]);
    let raw = Ticket::capture(
        &original,
        &files,
        operation,
        model_scope(&v, model, "approval")?,
        &key,
        |_| Ok(records::digest(b"fixture")),
    )?;
    assert!(!raw.contains("\"origin\""));
    group.promote("old", original.identity(), &v.staging, &staged)?;
    let reviewed = ModelCleanup::review(&v, model, "approval", &raw, &key)?;
    reviewed.apply(&v, &tx, Uuid::now_v7(), || Ok(()))?;
    assert!(maybe(v.staging.child(&staged))?.is_none());
    assert_eq!(
        limited(&keep, "data", 8)?.as_deref(),
        Some(b"keep".as_slice())
    );
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}
