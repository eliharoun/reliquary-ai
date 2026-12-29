//! Integration harness for the signed inert runtime_selection.py fixture.
//! No executable permissions, process launch, model input or conversion.
#[cfg(unix)]
fn main() -> Result<(), rlq_engine::archive::stored::Failure> {
    use rlq_engine::archive::stored::{Failure::Payload, QuantizerPlan, quantizer_inventory};
    use rlq_vault::fsx::Directory;
    use std::path::Path;
    fn digest(
        file: std::fs::File,
    ) -> Result<sha2::digest::Output<sha2::Sha256>, rlq_engine::archive::stored::Failure> {
        use sha2::Digest;
        use std::io::Read;
        let mut sha = sha2::Sha256::new();
        let mut file = file.take(4 << 30);
        let mut buf = [0; 65536];
        loop {
            let n = file.read(&mut buf).map_err(|_| Payload)?;
            if n == 0 {
                return Ok(sha.finalize());
            }
            sha.update(buf.get(..n).ok_or(Payload)?);
        }
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [vault, profile, version, target, key] = args.as_slice() else {
        return Err(Payload);
    };
    let base = Path::new(profile);
    let root = Directory::absolute(Path::new(vault))?;
    let home = Directory::absolute(base)?;
    let before = home.entries()?;
    let review = || QuantizerPlan::review(&root, &home, version, key, target);
    let signed = quantizer_inventory(&root, &home, version, key, target)?;
    let plan = review()?;
    assert_eq!(plan.manifest_sha256(), signed.manifest_sha256);
    assert_eq!(Some(plan.peak_bytes()), signed.session_peak_bytes);
    if let Ok(mode) = std::env::var("RLQ_STAGE_CHANGE") {
        use std::io::Write;
        let changed = || -> Result<(), rlq_engine::archive::stored::Failure> {
            let mut out = std::io::stdout().lock();
            out.write_all(b"ready\n").map_err(|_| Payload)?;
            out.flush().map_err(|_| Payload)?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).map_err(|_| Payload)?;
            if line != "changed\n" {
                return Err(Payload);
            }
            Ok(())
        };
        match mode.as_str() {
            "before" => {
                changed()?;
                assert!(plan.stage(base, || false).is_err());
            }
            "after" => {
                let session = plan.stage(base, || false)?;
                changed()?;
                assert!(session.verify().is_err());
                session.remove()?;
            }
            _ => return Err(Payload),
        }
        assert_eq!(home.entries()?, before);
        return Ok(());
    }
    assert!(plan.stage(Path::new(vault), || false).is_err());
    assert!(review()?.stage(base, || true).is_err());
    assert_eq!(home.entries()?, before);
    let current = || -> Result<_, rlq_engine::archive::stored::Failure> {
        let mut items = home
            .entries()?
            .into_iter()
            .filter(|row| !before.contains(row));
        let Some((name, true)) = items.next() else {
            return Err(Payload);
        };
        if !name.starts_with("session-") || items.next().is_some() {
            return Err(Payload);
        }
        home.child(&name).map_err(Into::into)
    };
    // Interrupt a partially copied tree, independent of chunk sizes.
    let mut interrupted = false;
    let attempt = review()?.stage(base, || {
        interrupted = current().is_ok_and(|dir| dir.entries().is_ok_and(|v| !v.is_empty()));
        interrupted
    });
    assert!(interrupted && attempt.is_err());
    assert_eq!(home.entries()?, before);
    for explicit in [true, false] {
        let session = review()?.stage(base, || false)?;
        let dir = current()?;
        let payload = root.child(target)?.child("payload")?;
        let expected = ["leaf.dylib", "llama-quantize", "tool.dylib"];
        assert_eq!(
            dir.entries()?,
            expected.map(|name| (name.to_owned(), false))
        );
        for name in expected {
            dir.require_private_data(name)?;
            assert_eq!(digest(dir.read(name)?)?, digest(payload.read(name)?)?);
        }
        session.verify()?;
        if explicit {
            session.remove()?
        } else {
            drop(session)
        }
        assert_eq!(home.entries()?, before);
    }
    Ok(())
}
#[cfg(not(unix))]
fn main() {}
