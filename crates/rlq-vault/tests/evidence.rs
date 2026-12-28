#![cfg(any(unix, windows))]
use base64::prelude::*;
use ed25519_dalek::{Signer, SigningKey};
use rlq_vault::{records, verify_export};
use std::{fs, path::PathBuf};

#[test]
fn detached_evidence() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let temp = base.join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&temp)?;
    let raw = include_bytes!("../../../fuzz/seeds/record");
    let sums = include_bytes!("../../../fuzz/seeds/sums");
    let signer = SigningKey::from_bytes(&[24; 32]);
    let key = signer.verifying_key();
    let signature = BASE64_STANDARD.encode(signer.sign(raw).to_bytes());
    let pin = records::authenticate(uuid::Uuid::now_v7(), &key, raw, &signature)
        .map_err(|_| "fixture")?;
    let guide = b"test";
    let identity = serde_json::to_vec(&serde_json::json!({
        "pin":pin, "public_key":format!("ed25519:{}",BASE64_STANDARD.encode(key.as_bytes())),
        "export_files":{"guide_sha256":records::digest(guide),"with_index":false,"acceptance_sha256":null}
    }))?;
    let files = [
        ("identity.json", identity.as_slice()),
        ("model.json", raw.as_slice()),
        ("model.json.sig", signature.as_bytes()),
        ("SHA256SUMS", sums.as_slice()),
        ("README.txt", guide.as_slice()),
    ];
    for (name, data) in files {
        fs::write(temp.join(name), data)?;
    }
    assert_eq!(verify_export(&temp)?, (pin, records::digest(&identity)));
    // Checkout conversion must never change what the signed record binds.
    let converted = std::str::from_utf8(sums)?.replace('\n', "\r\n");
    assert_ne!(converted.as_bytes(), sums);
    fs::write(temp.join("SHA256SUMS"), converted)?;
    assert!(verify_export(&temp).is_err());
    fs::write(temp.join("SHA256SUMS"), sums)?;
    verify_export(&temp)?;
    for (name, data) in files {
        let file = temp.join(name);
        fs::write(&file, b"invalid")?;
        assert!(verify_export(&temp).is_err());
        fs::write(&file, data)?;
        let other = temp.join("other");
        fs::hard_link(&file, &other)?;
        assert!(verify_export(&temp).is_err());
        fs::remove_file(other)?;
    }
    for name in ["index.bin", "acceptance.json"] {
        fs::write(temp.join(name), b"invalid")?;
        assert!(verify_export(&temp).is_err());
        fs::remove_file(temp.join(name))?;
    }
    verify_export(&temp)?;
    fs::remove_dir_all(temp)?;
    Ok(())
}
