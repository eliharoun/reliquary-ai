#![cfg(any(unix, windows))]
use rlq_actions::{Fault, portable_list};
use std::{fs, path::PathBuf};

#[test]
fn portable_metadata_does_not_grant_trust() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let root = base.join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&root)?;
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/contracts/recovery-v1.json"))?;
    let field = |name: &str| sample.get(name).and_then(|v| v.as_str()).ok_or("fixture");
    let control = root.join(".reliquary");
    fs::create_dir(&control)?;
    fs::write(control.join("vault.json"), field("vault")?)?;
    let models = root.join("models");
    fs::create_dir(&models)?;
    let list = |selector: Option<&str>| portable_list(&root, selector);
    assert_eq!(
        list(None)
            .map_err(|_| "empty")?
            .get("models")
            .ok_or("models")?,
        &serde_json::json!([])
    );
    let model = models.join("sample/5fdf66750b75-original");
    fs::create_dir_all(model.join("repair"))?;
    let record = field("model.json")?;
    let sig = field("model.json.sig")?;
    fs::write(model.join("model.json"), record)?;
    fs::write(model.join("model.json.sig"), sig)?;
    let listed = list(Some("sample")).map_err(|_| "list")?;
    let pin: serde_json::Value = serde_json::from_str(field("identity.json")?)?;
    let id = pin
        .pointer("/pin/model")
        .and_then(|v| v.as_str())
        .ok_or("id")?;
    let fingerprint = pin.pointer("/pin/fingerprint").ok_or("fingerprint")?;
    assert_eq!(listed.get("unconfirmed_fingerprint"), Some(fingerprint));
    assert_eq!(
        listed.pointer("/models/0/confirmed"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        listed.pointer("/models/0/total_bytes"),
        Some(&serde_json::json!(65537))
    );
    assert_eq!(
        listed.pointer("/models/0/id").and_then(|v| v.as_str()),
        Some(id)
    );
    assert_eq!(list(Some(id)).map_err(|_| "id")?, listed);
    assert!(matches!(list(Some("unknown")), Err(Fault::Missing)));
    assert!(!model.join("files").exists());
    let alias = root.join("linked");
    fs::hard_link(model.join("model.json"), &alias)?;
    assert!(list(None).is_err());
    fs::remove_file(alias)?;
    let copy = model.join("repair/model.json.sig.copy");
    fs::write(&copy, b"bad")?;
    assert!(list(None).is_err());
    fs::write(&copy, sig)?;
    assert!(list(None).is_ok());
    let other = models.join("sample/duplicate");
    fs::create_dir(&other)?;
    fs::write(other.join("model.json"), record)?;
    fs::write(other.join("model.json.sig"), sig)?;
    assert!(list(None).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}
