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
