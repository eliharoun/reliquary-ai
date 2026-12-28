use super::*;
const KEY: &str = "ed25519:SUwrRkS5fzgk4tXnT3GtX6nyIPvAM9WKRHzSvDzsMTM=";
const RAW: &[u8] = include_bytes!("conversion.json");
const VERSION: &str = "v1.2.3";
const TARGET: &str = "aarch64-apple-darwin";

#[test]
fn private_kit_requires_signed_source_and_all_pins() -> Result<(), Failure> {
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| Payload)?;
    let leaf = records::digest(&random);
    let base = tmp.join(&leaf);
    let root = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let source = root.mkdir("source")?;
    source.put_new("source.json", include_bytes!("source.json"))?;
    source.put_new("source.json.sig", include_bytes!("source.sig"))?;
    source.put_new("source.tar.gz", include_bytes!("source.bin"))?;
    let input = root.mkdir("input")?;
    let payload = input.mkdir("payload")?;
    input.put_new("conversion.json", RAW)?;
    input.put_new("conversion.json.sig", include_bytes!("conversion.sig"))?;
    for (path, data) in [
        ("python.LICENSE", "licence"),
        ("test_pkg.LICENSE", "notice"),
        ("convert_hf_to_gguf.py", "# inert signed fixture\n"),
        ("LICENSE", "fixture notice"),
    ] {
        payload.put_new(path, data.as_bytes())?;
    }
    payload.put_new("python.tar.gz", include_bytes!("tar.bin"))?;
    payload.put_new("test_pkg-1.0.0-py3-none-any.whl", include_bytes!("zip.bin"))?;
    let review = || ConversionPlan::review(&input, &source, VERSION, TARGET, KEY);
    assert!(ConversionPlan::review(&input, &source, VERSION, "x86_64-apple-darwin", KEY).is_err());
    assert!(ConversionPlan::review(&input, &source, VERSION, TARGET, "bad").is_err());
    assert!(records::authenticate_runtime(KEY, RAW, include_bytes!("conversion.sig")).is_err());
    let trusted = SourcePlan::review(&source, VERSION, KEY)?;
    for (pointer, value) in [
        ("/files/convert_hf_to_gguf.py/sha256", "0".repeat(64)),
        ("/source_sha256", "0".repeat(64)),
        ("/packages/0/wheel", "../bad.whl".into()),
        ("/packages/0/version", "latest".into()),
        ("/python", "3.12".into()),
    ] {
        let mut doc = records::parse(RAW).map_err(|_| Payload)?;
        *doc.pointer_mut(pointer).ok_or(Payload)? = value.into();
        let bad: Kit = serde_json::from_value(doc).map_err(|_| Payload)?;
        assert!(bad.validate(VERSION, TARGET, &trusted).is_err());
    }
    let out = root.mkdir("stage")?;
    let plan = review()?;
    assert!(plan.peak(out.available()?.0)? > 131072);
    assert!(out.entries()?.is_empty());
    let evidence = plan.stage(&out, || Ok(()))?;
    assert!(evidence.recovery_verified && !evidence.execution && !evidence.qualified);
    assert_eq!(evidence.packages, 1);
    let verify = || verify_conversion(&out, &source, VERSION, TARGET, KEY);
    verify()?;
    let aborted = root.mkdir("aborted")?;
    assert!(review()?.stage(&aborted, || Err(Payload)).is_err());
    assert!(aborted.entries()?.is_empty());
    for (name, trigger, absent) in [
        ("manifest-stop", "conversion.json", "conversion.json.sig"),
        ("member-stop", "payload/LICENSE", "repair"),
        ("repair-stop", "repair/index.bin", "SHA256SUMS"),
    ] {
        let staged = root.mkdir(name)?;
        let folder = base.join(name);
        let result = review()?.stage(&staged, || {
            if folder.join(trigger).exists() {
                Err(Authentication)
            } else {
                Ok(())
            }
        });
        assert!(matches!(result, Err(Authentication)), "{name}");
        assert!(!folder.join(absent).exists(), "{name}");
        if name == "member-stop" {
            assert_eq!(
                std::fs::metadata(folder.join(trigger))
                    .map_err(|_| Payload)?
                    .len(),
                0
            );
        }
    }
    for name in [
        "payload/python.tar.gz",
        "payload/test_pkg.LICENSE",
        "payload/convert_hf_to_gguf.py",
        "payload/test_pkg-1.0.0-py3-none-any.whl",
        "repair/index.bin",
        "repair/recovery.bin",
        "conversion.json.sig",
    ] {
        let path = base.join("stage").join(name);
        let old = std::fs::read(&path).map_err(|_| Payload)?;
        std::fs::write(&path, b"bad").map_err(|_| Payload)?;
        assert!(verify().is_err());
        std::fs::write(path, old).map_err(|_| Payload)?;
    }
    verify()?;
    let prior = review()?;
    std::fs::rename(base.join("input/conversion.json"), base.join("retired"))
        .map_err(|_| Payload)?;
    input.put_new("conversion.json", RAW)?;
    assert!(prior.current().is_err());
    let stale = review()?;
    assert_ne!(prior.binding()?, stale.binding()?);
    std::fs::rename(base.join("input/payload/LICENSE"), base.join("old")).map_err(|_| Payload)?;
    payload.put_new("LICENSE", b"fixture notice")?;
    assert!(stale.stage(&aborted, || Ok(())).is_err());
    assert!(aborted.entries()?.is_empty());
    payload.put_new("plugin.py", b"forbidden")?;
    assert!(review().is_err());
    std::fs::write(base.join("source/source.tar.gz"), b"changed").map_err(|_| Payload)?;
    assert!(verify().is_err());
    std::fs::remove_dir_all(base).map_err(|_| Payload)?;
    Ok(())
}
