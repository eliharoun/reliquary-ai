use super::*;
const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
#[test]
fn source_is_bound_and_never_extracted() -> Result<(), Failure> {
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| Payload)?;
    let leaf = records::digest(&random);
    let root = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let input = root.mkdir("input")?;
    let stage = root.mkdir("pending")?;
    input.put_new("source.json", include_bytes!("source.json"))?;
    input.put_new("source.json.sig", include_bytes!("source.json.sig"))?;
    input.put_new("source.tar.gz", include_bytes!("source.tar.gz"))?;
    let version = "v1.2.3";
    assert!(SourcePlan::review(&input, "v1.2.4", KEY).is_err());
    assert!(SourcePlan::review(&input, version, "invalid").is_err());
    let plan = SourcePlan::review(&input, version, KEY)?;
    assert!(plan.peak(stage.available()?.0)? > 131072);
    assert!(stage.entries()?.is_empty());
    let evidence = plan.stage(&stage)?;
    assert_eq!(evidence.commit, "a".repeat(40));
    assert!(evidence.recovery_verified && !evidence.execution);
    assert_eq!(stage.entries()?.len(), 5);
    assert!(stage.read("convert_hf_to_gguf.py").is_err());
    stage.require_private_data("source.tar.gz")?;
    let installed = root.child("pending")?;
    let verify = || verify_source(&installed, version, KEY);
    assert!(verify()?.recovery_verified);
    let target = tmp.join(&leaf).join("pending");
    for name in [
        "source.tar.gz",
        "source.json",
        "source.json.sig",
        "SHA256SUMS",
        "repair/index.bin",
        "repair/recovery.bin",
    ] {
        let path = target.join(name);
        let old = std::fs::read(&path).map_err(|_| Payload)?;
        let mut damaged = old.clone();
        *damaged.last_mut().ok_or(Payload)? ^= 1;
        std::fs::write(&path, damaged).map_err(|_| Payload)?;
        assert!(verify().is_err());
        std::fs::write(&path, old).map_err(|_| Payload)?;
    }
    assert!(verify()?.recovery_verified);
    let stale = SourcePlan::review(&input, version, KEY)?;
    std::fs::write(tmp.join(&leaf).join("input/source.tar.gz"), b"changed").map_err(|_| Payload)?;
    let another = root.mkdir("empty")?;
    assert!(stale.stage(&another).is_err() && another.entries()?.is_empty());
    std::fs::remove_dir_all(tmp.join(leaf)).map_err(|_| Payload)
}
