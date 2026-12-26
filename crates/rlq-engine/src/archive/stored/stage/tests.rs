use super::*;

#[test]
fn signed_archive_roundtrip() -> Result<(), Failure> {
    // Ephemeral test signer. Only inert byte strings are present in both archives.
    let key = "ed25519:tv9rTOP7QGMqUFqQtx9REoqZWrq+V7AfdIb/s0VSR44=";
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| Payload)?;
    let path = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Payload)?
        .join(records::digest(&nonce));
    let root = Directory::absolute(path.parent().ok_or(Payload)?)?
        .mkdir(path.file_name().and_then(|n| n.to_str()).ok_or(Payload)?)?;
    for (target, raw, sig, bytes) in [
        (
            "macos-arm64-metal",
            include_bytes!("tar.json").as_slice(),
            include_bytes!("tar.sig").as_slice(),
            include_bytes!("tar.bin").as_slice(),
        ),
        (
            "windows-x64-cpu",
            include_bytes!("zip.json").as_slice(),
            include_bytes!("zip.sig").as_slice(),
            include_bytes!("zip.bin").as_slice(),
        ),
    ] {
        let source = root.mkdir(target)?;
        let m: Manifest = serde_json::from_slice(raw).map_err(|_| Payload)?;
        source.put_new("engine.json", raw)?;
        source.put_new("engine.json.sig", sig)?;
        source.put_new(&m.asset, bytes)?;
        let staging = source.mkdir("pending")?;
        let review = || StagePlan::review(&source, &staging, "v1.2.3", target, key);
        assert!(StagePlan::review(&source, &staging, "v1.2.3", target, "bad").is_err());
        assert!(StagePlan::review(&source, &staging, "v1.2.4", target, key).is_err());
        let plan = review()?;
        assert!(staging.entries()?.is_empty());
        assert!(plan.required_with_reserve() > (2 << 30) + 79812);
        let Staged {
            name,
            directory: pending,
            evidence: proof,
            protection,
        } = plan.stage()?;
        protection.verify(&pending)?;
        assert_eq!(pending.identity(), staging.child(&name)?.identity());
        assert!(!proof.execution && proof.files == 2 && proof.bytes == 79812);
        assert_eq!(proof.publisher_digest, target.starts_with("windows"));
        drop(protection);
        let reopen = || verify(&staging.child(&name)?, "v1.2.3", target, key);
        assert!(reopen()?.recovery_verified);
        let repair = path.join(target).join("pending").join(&name).join("repair");
        let index = repair.join("index.copy.bin");
        let original = std::fs::read(&index).map_err(|_| Payload)?;
        std::fs::write(&index, b"changed").map_err(|_| Payload)?;
        assert!(reopen().is_err());
        std::fs::write(&index, original).map_err(|_| Payload)?;
        assert!(reopen()?.recovery_verified);
        std::fs::remove_file(&index).map_err(|_| Payload)?;
        assert!(reopen().is_err());
        let bin = pending.child("payload")?.child("bin")?;
        bin.require_private_data(if target.starts_with("windows") {
            "llama-server.exe"
        } else {
            "llama-server"
        })?;
        let stale = review()?;
        let file = path.join(target).join(&m.asset);
        let mut changed = bytes.to_vec();
        *changed.last_mut().ok_or(Payload)? ^= 1;
        std::fs::write(&file, &changed).map_err(|_| Payload)?;
        assert!(stale.stage().is_err());
        assert!(review().is_err());
        assert_eq!(staging.entries()?.len(), 1);
        std::fs::write(&file, bytes).map_err(|_| Payload)?;
        let stale = review()?;
        std::fs::write(path.join(target).join("engine.json.sig"), [b'x'; 88])
            .map_err(|_| Payload)?;
        assert!(stale.stage().is_err());
        assert!(review().is_err());
        assert_eq!(staging.entries()?.len(), 1);
    }
    std::fs::remove_dir_all(path).map_err(|_| Payload)
}
