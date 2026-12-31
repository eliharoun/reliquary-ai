use super::review;
use crate::archive::stored::Failure::{self, Payload};
use rlq_vault::{fsx::Directory, records};
use serde_json::json;

const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
const TARGET: &str = "macos-arm64-metal";
const ASSET: &str = "llama-v1.2.3-bin-macos-arm64.tar.gz";

#[test]
fn signed_review_rechecks_every_member_before_return() -> Result<(), Failure> {
    let temp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| Payload)?;
    let leaf = records::digest(&nonce);
    let root = Directory::absolute(&temp)?.mkdir(&leaf)?;
    let bundle = root.mkdir("bundle")?;
    let target = bundle.mkdir(TARGET)?;
    let base = temp.join(leaf);
    let path = base.join("bundle");
    let source = include_bytes!("../source/source.json");
    let tar = include_bytes!("../source/source.tar.gz");
    let engine = include_bytes!("../stage/tar.json");
    let archive = include_bytes!("../stage/tar.bin");
    let members = [
        (&bundle, "source.json", source.as_slice()),
        (&bundle, "source.tar.gz", tar.as_slice()),
        (
            &bundle,
            "source.json.sig",
            include_bytes!("../source/source.json.sig").as_slice(),
        ),
        (&target, "engine.json", engine.as_slice()),
        (&target, ASSET, archive.as_slice()),
        // This fixture is signed by the source signer, unlike stage/tar.sig.
        (
            &target,
            "engine.json.sig",
            include_bytes!("../source/tar.sig").as_slice(),
        ),
    ];
    for (dir, name, bytes) in members {
        dir.put_new(name, bytes)?;
    }
    let request = serde_json::to_vec(&json!({
        "release":"v1.2.3", "commit":"a".repeat(40), "verify_key":KEY, "selection":TARGET
    }))
    .map_err(|_| Payload)?;
    let original = review(&path, &request, || Ok(()))?;
    let text = std::str::from_utf8(&original).map_err(|_| Payload)?;
    assert!(!text.contains(KEY) && !text.contains(path.to_str().ok_or(Payload)?));
    let report = records::parse(&original).map_err(|_| Payload)?;
    let signer = records::digest(records::public(KEY).map_err(|_| Payload)?.as_bytes());
    for (field, expected) in [
        ("/release", json!("v1.2.3")),
        ("/commit", json!("a".repeat(40))),
        ("/signer_sha256", json!(signer)),
        ("/execution", json!(false)),
        ("/source/manifest_sha256", json!(records::digest(source))),
        ("/source/asset_sha256", json!(records::digest(tar))),
        ("/source/asset_bytes", json!(tar.len())),
        ("/source/publisher_digest", json!(false)),
        ("/targets/0/target", json!(TARGET)),
        ("/targets/0/minimum_os", json!("13.3")),
        ("/targets/0/manifest_sha256", json!(records::digest(engine))),
        ("/targets/0/asset_sha256", json!(records::digest(archive))),
        ("/targets/0/asset_bytes", json!(archive.len())),
        ("/targets/0/publisher_digest", json!(false)),
        ("/targets/0/library_count", json!(0)),
        ("/targets/0/static_dependencies", json!("unresolved")),
        ("/targets/0/linux_server_imports", json!(null)),
        ("/targets/0/native_loader_resolved", json!(null)),
        ("/targets/0/server_startup_bytes", json!(null)),
        ("/targets/0/quantizer_startup_bytes", json!(null)),
        (
            "/targets/0/server_sha256",
            json!("6df632aca7526a4ad5a3e98dba10199c456c10c2414fc148a2864a29b2d69929"),
        ),
    ] {
        assert_eq!(report.pointer(field), Some(&expected), "{field}");
    }
    assert!(report.pointer("/targets/1").is_none());
    for (dir, name, bytes) in members {
        let destination = if dir.identity() == bundle.identity() {
            path.join(name)
        } else {
            path.join(TARGET).join(name)
        };
        let mut replaced = false;
        let result = review(&path, &request, || {
            root.put_new("replacement", bytes)?;
            std::fs::rename(base.join("replacement"), destination).map_err(|_| Payload)?;
            replaced = true;
            Ok(())
        });
        assert!(replaced && result.is_err(), "{name}");
        // The bytes still authenticate from scratch. Only the held review is stale.
        assert_eq!(review(&path, &request, || Ok(()))?, original, "{name}");
    }
    std::fs::remove_dir_all(base).map_err(|_| Payload)
}
