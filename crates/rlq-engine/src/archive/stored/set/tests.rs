use super::*;
const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
#[test]
fn version_review_and_atomic_handoff() -> Result<(), Failure> {
    assert_eq!(selection(false, None)?.len(), 5);
    assert_eq!(selection(true, None)?.len(), STANDARD.len() + EXTRA.len());
    assert_eq!(
        selection(false, Some("linux-arm64-cuda"))?,
        ["linux-arm64-cuda", "linux-arm64-cudart"]
    );
    assert!(selection(false, Some("linux-arm64-cudart")).is_err());
    assert!(selection(true, Some("linux-arm64-cpu")).is_err());
    assert!(selection(false, Some("../other")).is_err());
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|_| Payload)?;
    let leaf = records::digest(&salt);
    let root = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let input = root.mkdir("input")?;
    let stage = root.mkdir("staging")?;
    let dest = root.mkdir("versions")?;
    let version = "v1.2.3";
    input.put_new("source.json", include_bytes!("../source/source.json"))?;
    input.put_new(
        "source.json.sig",
        include_bytes!("../source/source.json.sig"),
    )?;
    input.put_new("source.tar.gz", include_bytes!("../source/source.tar.gz"))?;
    let mac = "macos-arm64-metal";
    let win = "windows-x64-cpu";
    macro_rules! target {
        ($id:expr,$format:literal,$name:literal) => {
            let d = input.mkdir($id)?;
            d.put_new(
                "engine.json",
                include_bytes!(concat!("../stage/", $format, ".json")),
            )?;
            d.put_new(
                "engine.json.sig",
                include_bytes!(concat!("../source/", $format, ".sig")),
            )?;
            d.put_new($name, include_bytes!(concat!("../stage/", $format, ".bin")))?;
        };
    }
    target!(mac, "tar", "llama-v1.2.3-bin-macos-arm64.tar.gz");
    target!(win, "zip", "llama-v1.2.3-bin-win-cpu-x64.zip");
    // Stop at real filesystem boundaries without depending on callback counts.
    for (label, prefix, member) in [
        ("source-stop", ".version-", "source.tar.gz"),
        ("parity-stop", ".version-", "repair/index.bin"),
        ("extract-stop", ".engine-", "payload"),
        ("handoff-stop", ".version-", mac),
    ] {
        let isolated = root.mkdir(label)?;
        let plan = BundlePlan::prepare(&input, &isolated, version, KEY, &[mac, win])?;
        let refused = std::cell::Cell::new(false);
        let result = plan.stage_guarded(&|| {
            for (name, _) in isolated.entries()? {
                if name.starts_with(prefix)
                    && tmp.join(&leaf).join(label).join(name).join(member).exists()
                {
                    refused.set(true);
                    return Err(rlq_vault::fsx::Failure::io(
                        std::io::ErrorKind::PermissionDenied,
                    ));
                }
            }
            Ok(())
        });
        assert!(result.is_err() && refused.get(), "{label}");
        assert!(
            isolated
                .entries()?
                .iter()
                .all(|(n, _)| n.ends_with(".partial"))
        );
        assert!(dest.entries()?.is_empty());
    }
    // Replace a previously consumed member during a later target's handoff.
    // Both old and new files have authentic bytes, but approval was for one.
    let isolated = root.mkdir("late-change")?;
    let stale = BundlePlan::prepare(&input, &isolated, version, KEY, &[mac, win])?;
    let changed = std::cell::Cell::new(false);
    let result = stale.stage_guarded(&|| {
        for (name, _) in isolated.entries()? {
            if !changed.get()
                && name.ends_with(".partial")
                && tmp
                    .join(&leaf)
                    .join("late-change")
                    .join(name)
                    .join(mac)
                    .exists()
            {
                let target = input.child(mac)?;
                target.put_new("replacement", include_bytes!("../source/tar.sig"))?;
                let path = tmp.join(&leaf).join("input").join(mac);
                std::fs::rename(path.join("replacement"), path.join("engine.json.sig"))
                    .map_err(|e| rlq_vault::fsx::Failure::io(e.kind()))?;
                changed.set(true);
            }
        }
        Ok(())
    });
    assert!(changed.get() && result.is_err());
    assert!(
        isolated
            .entries()?
            .iter()
            .all(|(name, _)| name.ends_with(".partial"))
    );
    assert!(BundlePlan::review(&input, &stage, version, KEY, false, None).is_err());
    let single = BundlePlan::review(&input, &stage, version, KEY, false, Some(mac))?;
    let plan = BundlePlan::prepare(&input, &stage, version, KEY, &[mac, win])?;
    assert!(plan.peak_bytes > single.peak_bytes && stage.entries()?.is_empty());
    let item = plan.stage()?;
    assert!(dest.entries()?.is_empty());
    assert_eq!(
        item.proofs.keys().map(String::as_str).collect::<Vec<_>>(),
        [mac, "source", win]
    );
    assert!(single.verify(&item.directory).is_err());
    assert!(!plan.reusing());
    assert!(item.name.ends_with(".ready"));
    assert!(plan.stage().is_err());
    let retry = BundlePlan::prepare(&input, &stage, version, KEY, &[mac, win])?;
    assert!(retry.reusing() && retry.peak_bytes < plan.peak_bytes);
    assert!(!BundlePlan::review(&input, &stage, version, KEY, false, Some(mac))?.reusing());
    let reused = retry.stage()?;
    assert_eq!(reused.directory.identity(), item.directory.identity());
    assert_eq!(stage.entries()?.len(), 1);
    stage.promote(&item.name, item.directory.identity(), &dest, version)?;
    assert!(retry.stage().is_err());
    let installed = dest.child(version)?;
    plan.verify(&installed)?;
    installed.child(win)?.put_new("extra", b"bad")?;
    assert!(plan.verify(&installed).is_err());
    std::fs::write(
        tmp.join(&leaf)
            .join("input")
            .join(win)
            .join("engine.json.sig"),
        b"changed",
    )
    .map_err(|_| Payload)?;
    assert!(plan.stage().is_err());
    assert_eq!(dest.entries()?.len(), 1);
    std::fs::remove_dir_all(tmp.join(leaf)).map_err(|_| Payload)
}
