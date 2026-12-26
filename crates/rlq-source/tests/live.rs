#![cfg(feature = "https")]
#![forbid(unsafe_code)]
use rlq_source::{Error, RangeSource, Result, hub::Hub};
use std::io::Read;
#[test]
#[ignore = "owner-authorised public contract check, no weights"]
fn anonymous_pinned_license() -> Result<()> {
    let mut hub = Hub::new(false)?;
    let snap = hub.resolve(
        "Qwen/Qwen3-0.6B",
        "c1899de289a04d12100db370d81485cdf75e47ca",
    )?;
    assert_eq!(snap.licence.as_deref(), Some("apache-2.0"));
    let licence = snap
        .files
        .iter()
        .find(|f| f.path == "LICENSE")
        .ok_or(Error::Invalid)?;
    assert_eq!(licence.size, 11343);
    let mut r = hub.open(licence, 0..licence.size)?;
    let mut content = vec![];
    r.body
        .by_ref()
        .take(licence.size + 1)
        .read_to_end(&mut content)
        .map_err(|_| Error::Interrupted)?;
    assert_eq!(content.len() as u64, licence.size);
    assert!(std::str::from_utf8(&content).is_ok_and(|s| s.contains("Apache License")));
    Ok(())
}

// A single anonymous stream. No staging, credentials, execution or retry of a
// partial response. Keep explicit pins independent of the candidate inventory.
fn verify_helper(repo: &str, revision: &str, name: &str, size: u64, expected: &str) -> Result<()> {
    use sha2::{Digest, Sha256};
    if std::env::var_os("RLQ_FIXTURE_PORT").is_some()
        || std::env::var("RLQ_VERIFY_HELPER").as_deref() != Ok(expected)
    {
        return Err(Error::Restricted);
    }
    let inventory: serde_json::Value =
        serde_json::from_str(include_str!("../../../data/helpers.json"))
            .map_err(|_| Error::Invalid)?;
    let candidates = inventory
        .get("candidates")
        .and_then(|v| v.as_array())
        .ok_or(Error::Invalid)?;
    assert!(
        candidates
            .iter()
            .any(|c| c.get("repo").and_then(|v| v.as_str()) == Some(repo)
                && c.get("revision").and_then(|v| v.as_str()) == Some(revision)
                && c.get("path").and_then(|v| v.as_str()) == Some(name)
                && c.get("weight_bytes").and_then(|v| v.as_u64()) == Some(size)
                && c.get("sha256").and_then(|v| v.as_str()) == Some(expected))
    );
    let mut hub = Hub::new(false)?;
    let snap = hub.resolve(repo, revision)?;
    let file = snap
        .files
        .iter()
        .find(|f| f.path == name)
        .ok_or(Error::Invalid)?;
    assert_eq!(file.repo, repo);
    assert_eq!(file.revision, revision);
    assert_eq!(file.size, size);
    assert_eq!(
        file.hash,
        Some(rlq_source::Evidence::Sha256(expected.into()))
    );
    let response = hub.open(file, 0..size)?;
    rlq_source::validate(&response, 0..size, size)?;
    let mut stream = response.body.take(size + 1);
    let mut prefix = [0; 4];
    stream
        .read_exact(&mut prefix)
        .map_err(|_| Error::Interrupted)?;
    assert_eq!(&prefix, b"GGUF");
    let mut hash = Sha256::new_with_prefix(prefix);
    let mut bytes = [0; 65536];
    let mut n = 4u64;
    loop {
        let count = stream.read(&mut bytes).map_err(|_| Error::Interrupted)?;
        if count == 0 {
            break;
        }
        n += count as u64;
        hash.update(bytes.get(..count).ok_or(Error::Invalid)?);
    }
    assert_eq!(n, size);
    assert_eq!(
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        expected
    );
    Ok(())
}

#[test]
#[ignore = "requires explicit permission and exact RLQ_VERIFY_HELPER digest for 1280835840 bytes"]
fn stream_qwen() -> Result<()> {
    verify_helper(
        "unsloth/Qwen3.5-2B-GGUF",
        "f6d5376be1edb4d416d56da11e5397a961aca8ae",
        "Qwen3.5-2B-Q4_K_M.gguf",
        1280835840,
        "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
    )
}

#[test]
#[ignore = "requires explicit permission and exact RLQ_VERIFY_HELPER digest for 2841481184 bytes"]
fn stream_gemma() -> Result<()> {
    verify_helper(
        "ggml-org/gemma-4-E2B-it-GGUF",
        "2a8538c2e2d4687953a86c422c7c623cfd022880",
        "gemma-4-E2B-it-Q4_0.gguf",
        2841481184,
        "8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52",
    )
}
