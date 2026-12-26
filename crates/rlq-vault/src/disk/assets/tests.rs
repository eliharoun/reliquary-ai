use super::*;
use rlq_repair::{BLOCK, Shard};
#[test]
fn asset_recovery_matches_signed_order() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let payload = root.mkdir("payload")?;
    let library = vec![7u8; BLOCK + 3];
    let license = b"inert";
    payload.put_new("lib.bin", &library)?;
    payload.put_new("LICENSE", license)?;
    let assets = || {
        Assets::new(BTreeMap::from([
            (
                "lib.bin".into(),
                (library.len() as u64, records::digest(&library)),
            ),
            (
                "LICENSE".into(),
                (license.len() as u64, records::digest(license)),
            ),
        ]))
    };
    let proof = assets()?.protect(&root)?;
    assert!(assets()?.protect(&root).is_err());
    proof.verify(&root)?;
    let expected = format!(
        "{}  payload/LICENSE\n{}  payload/lib.bin\n",
        records::digest(license),
        records::digest(&library)
    );
    assert_eq!(
        limited(&root, "SHA256SUMS", 1024)?.ok_or(BAD)?,
        expected.as_bytes()
    );
    let mut index = rlq_repair::Index::verify(
        root.read_path(COPY)?,
        proof.seal.layout,
        proof.seal.index_hash,
    )
    .map_err(|_| BAD)?;
    let recovery = root.read_path(scan::RECOVERY)?;
    let restored = index
        .window(0)
        .map_err(|_| BAD)?
        .restore(|id, out| {
            match id {
                Shard::Recovery(i) => recovery.read_exact_at(out, (i * BLOCK) as u64)?,
                Shard::Data(0) => out
                    .get_mut(..license.len())
                    .ok_or(rlq_repair::Error::Invalid)?
                    .copy_from_slice(license),
                Shard::Data(_) => return Ok(false),
            }
            Ok(true)
        })
        .map_err(|_| BAD)?;
    let [(1, first), (2, last)] = restored.as_slice() else {
        return Err(BAD);
    };
    assert!(first.iter().all(|b| *b == 7));
    assert_eq!(last.get(..3), Some([7u8; 3].as_slice()));
    assert!(last.get(3..).ok_or(BAD)?.iter().all(|b| *b == 0));
    for file in [INDEX, COPY, scan::RECOVERY, "SHA256SUMS"] {
        let path = tmp.join(&name).join(file);
        let original = std::fs::read(&path)?;
        std::fs::write(&path, b"damage")?;
        assert!(proof.verify(&root).is_err());
        std::fs::write(&path, original)?;
        proof.verify(&root)?;
    }
    let fresh = assets()?.recheck(&root)?;
    assert_eq!(fresh.content_id(), proof.content_id());
    assert_eq!(fresh.index_sha256(), proof.index_sha256());
    assert_eq!(fresh.recovery_sha256(), proof.recovery_sha256());
    // A self-consistent repair set for different bytes of identical size must fail.
    let other = root.mkdir("other")?;
    let changed = vec![8u8; library.len()];
    let alternate = other.mkdir("payload")?;
    alternate.put_new("LICENSE", license)?;
    alternate.put_new("lib.bin", &changed)?;
    let mut different = assets()?;
    different.files.get_mut("lib.bin").ok_or(BAD)?.1 = records::digest(&changed);
    Assets::new(different.files)?.protect(&other)?;
    for item in [INDEX, COPY, scan::RECOVERY] {
        let base = tmp.join(&name);
        std::fs::copy(base.join("other").join(item), base.join(item))?;
    }
    assert!(assets()?.recheck(&root).is_err());
    let bad = root.mkdir("bad")?;
    let bad_payload = bad.mkdir("payload")?;
    bad_payload.put_new("LICENSE", license)?;
    bad_payload.put_new("lib.bin", &vec![8u8; library.len()])?;
    bad_payload.put_new("unlisted", b"unexpected")?;
    assert!(assets()?.protect(&bad).is_err());
    assert!(bad.child("repair").is_err());
    std::fs::remove_file(tmp.join(&name).join("bad/payload/unlisted"))?;
    assert!(assets()?.protect(&bad).is_err());
    assert!(bad.read("SHA256SUMS").is_err());
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}

#[test]
fn recovery_receipts_bind_scope_key_and_ordered_files() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let key = root.mkdir("local")?.identity_key(true)?;
    let other = root.mkdir("other")?.identity_key(true)?;
    let source = root.mkdir("source")?;
    source.put_new("source.tar.gz", b"abc")?;
    let assets = Assets::source_archive(3, records::digest(b"abc"))?;
    let proof = Assets::source_archive(3, records::digest(b"abc"))?.protect(&source)?;
    let scope = records::digest(b"vault,release,target,signer,manifest");
    let receipt = proof.receipt(&scope, &key)?;
    let reopen = |s: &str, r: &str| assets.authenticate_receipt(s, r, &key.public_key());
    let check = reopen(&scope, &receipt)?;
    assert_eq!(check.index_sha256(), proof.index_sha256());
    assert_eq!(check.recovery_sha256(), proof.recovery_sha256());
    check.verify(&source)?;
    assert!(
        assets
            .authenticate_receipt(&scope, &receipt, &other.public_key())
            .is_err()
    );
    assert!(reopen(&records::digest(b"other scope"), &receipt).is_err());
    assert!(
        Assets::source_archive(3, records::digest(b"xyz"))?
            .authenticate_receipt(&scope, &receipt, &key.public_key())
            .is_err()
    );
    assert!(reopen(&scope, "").is_err());
    for at in [0, 50, 110, 160] {
        let mut bytes = receipt.as_bytes().to_vec();
        let member = bytes.get_mut(at).ok_or(BAD)?;
        *member = if *member == b'A' { b'B' } else { b'A' };
        assert!(reopen(&scope, std::str::from_utf8(&bytes).map_err(|_| BAD)?).is_err());
    }
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}
