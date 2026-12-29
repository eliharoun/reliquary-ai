//! Integration harness for the signed inert runtime_selection.py fixture.
//! Only the isolation probe runs. The staged tools remain private data.
#[test]
#[ignore = "tests/runtime_selection.py supplies a disposable signed tool"]
fn signed_quantizer_stage() -> Result<(), crate::archive::stored::Failure> {
    use crate::archive::stored::{Failure::Payload, QuantizerPlan, quantizer_inventory};
    use base64::prelude::*;
    use rlq_vault::{disk, fsx::Directory, layout::Vault};
    use std::path::Path;
    fn digest(
        file: std::fs::File,
    ) -> Result<sha2::digest::Output<sha2::Sha256>, crate::archive::stored::Failure> {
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
    use super::approval::{Identity, Pin};
    let args: Vec<String> =
        serde_json::from_str(&std::env::var("RLQ_STAGE_INPUT").map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
    let [
        vault,
        profile,
        version,
        target,
        key,
        signer,
        source,
        manifest,
        program,
        parent_id,
        folder,
        expected_model,
        expected_matrix,
        private_digest,
        private_base64,
        candidate_base64,
    ] = args.as_slice()
    else {
        return Err(Payload);
    };
    let base = Path::new(profile);
    let vault_path = Path::new(vault);
    let vault = Vault::open(Directory::absolute(vault_path)?)?;
    let root = vault
        .root
        .child("engines")?
        .child("llama.cpp")?
        .child(version)?;
    let home = Directory::absolute(base)?;
    let before = home.entries()?;
    for name in ["splitsizing", "lowsizing"] {
        let group = vault.models.child(name)?;
        let entries = group.entries()?;
        let [(leaf, true)] = entries.as_slice() else {
            return Err(Payload);
        };
        let child = group.child(leaf)?;
        let checked = disk::inspect(&vault, &home, &child)?;
        assert!(checked.intact());
        assert!(checked.sizing_input(&vault, &home, &child).is_err());
    }
    let group = vault.models.child("parent")?;
    let entries = group.entries()?;
    let [(leaf, true)] = entries.as_slice() else {
        return Err(Payload);
    };
    let model_path = vault_path.join("models/parent").join(leaf);
    let dir = group.child(leaf)?;
    let check = disk::inspect(&vault, &home, &dir)?;
    assert!(check.intact());
    assert_eq!(&check.pin.model.to_string(), parent_id);
    let unconfirmed = disk::inspect_unconfirmed(&vault, &dir)?;
    assert!(
        super::SizingParent::review(&vault, &home, &dir, &unconfirmed, vault_path, &model_path)
            .is_err()
    );
    let limit = check.sizing_input(&vault, &home, &dir)?.size;
    let parent = super::SizingParent::review(&vault, &home, &dir, &check, vault_path, &model_path)?;
    parent.verify()?;
    let folder = Path::new(folder);
    assert!(
        parent
            .bind_matrix(folder, expected_matrix, expected_model)
            .is_err()
    );
    assert!(
        parent
            .bind_matrix(folder, expected_model, &"0".repeat(64))
            .is_err()
    );
    let pair = parent.bind_matrix(folder, expected_model, expected_matrix)?;
    pair.verify()?;
    // Test-only pins come from the fixture builder, outside the installation.
    let pin = || Pin {
        identity: Identity {
            version: version.clone(),
            target: target.clone(),
            commit: "a".repeat(40),
            signer: signer.clone(),
            source: source.clone(),
            manifest: manifest.clone(),
            program: program.clone(),
        },
        team: Some("A1B2C3D4E5".into()),
        method: crate::isolation::Method::MacSandbox,
        build: "b1234".into(),
    };
    let make =
        |p| QuantizerPlan::review_from(&root, &home, version, key, target, std::iter::once(p));
    let review = || make(pin());
    assert!(matches!(
        QuantizerPlan::review(&root, &home, version, key, target),
        Err(super::Authentication)
    ));
    let mut other = pin();
    other.identity.program = "0".repeat(64);
    assert!(matches!(make(other), Err(super::Authentication)));
    assert_eq!(home.entries()?, before);
    let signed = quantizer_inventory(&root, &home, version, key, target)?;
    let plan = review()?;
    assert_eq!(plan.build(), "b1234");
    assert!(!plan.writer_available());
    assert!(!plan.writer_available_for(&"0".repeat(64)));
    assert_eq!(plan.manifest_sha256(), signed.manifest_sha256);
    assert_eq!(Some(plan.peak_bytes()), signed.session_peak_bytes);
    if std::env::var("RLQ_STAGE_CHANGE").as_deref() == Ok("invalid-library") {
        // The inventory, cache, graph and file digests are internally
        // consistent. A broken platform signature must still be rejected.
        let session = plan.copy_data(base, || false)?;
        session.verify_data()?;
        let result = crate::supervision::verify_fixture_images(
            &session.tree,
            &session.path,
            &session.plan.selection.files,
            || Ok(()),
        );
        assert!(matches!(result,Err(e) if e.kind()==std::io::ErrorKind::PermissionDenied));
        session.remove()?;
        assert_eq!(home.entries()?, before);
        return Ok(());
    }
    let change = std::env::var("RLQ_STAGE_CHANGE");
    if let Ok(mode) = &change
        && mode != "derive"
    {
        use std::io::Write;
        let changed = || -> Result<(), crate::archive::stored::Failure> {
            let mut out = std::io::stderr().lock();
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
                assert!(matches!(plan.stage(base, || false), Err(Payload)));
            }
            "after" => {
                let session = plan.copy_data(base, || false)?;
                changed()?;
                assert!(matches!(session.verify(), Err(Payload)));
                session.remove()?;
            }
            "parent" => {
                changed()?;
                assert!(parent.verify().is_err());
                assert!(pair.verify().is_err());
                assert!(pair.stage_private(base, || false).is_err());
            }
            "matrix" => {
                let private = pair.stage_private(base, || false)?;
                private.verify()?;
                changed()?;
                parent.verify()?;
                assert!(pair.verify().is_err());
                assert!(private.verify().is_err());
                private.remove()?;
                assert!(pair.stage_private(base, || false).is_err());
                parent
                    .bind_matrix(folder, expected_model, expected_matrix)?
                    .verify()?;
            }
            _ => return Err(Payload),
        }
        assert_eq!(home.entries()?, before);
        return Ok(());
    }
    // The fixture is a structural comparison only. It must never be
    // promoted to execution or tool provenance by a successful check.
    let bytes = BASE64_STANDARD
        .decode(candidate_base64)
        .map_err(|_| Payload)?;
    let make = |body: &[u8]| -> Result<_, crate::archive::stored::Failure> {
        let output = rlq_vault::fsx::QuantizerOutput::new(&home, base, limit - 1)?;
        std::fs::write(output.path(), body).map_err(|_| Payload)?;
        Ok(output)
    };
    let checked = pair.inspect_calibrated_output(make(&bytes)?, || false)?;
    checked.verify()?;
    assert_eq!(checked.sha256(), rlq_vault::records::digest(&bytes));
    assert_eq!(checked.bytes(), bytes.len() as u64);
    assert_eq!(checked.tensor_bytes(), 64 * 18);
    assert_eq!(checked.facts().quantization_version, Some(2));
    assert_eq!(checked.facts().architecture.as_deref(), Some("llama"));
    if change.as_deref() == Ok("derive") {
        use disk::TransferStep;
        use rlq_vault::fsx::Failure;
        use std::{cell::Cell, io::ErrorKind};
        // Only the separately copied disposable tree may receive a synthetic
        // seal. No production writer is qualified by this fixture.
        let clone = base.parent().ok_or(Payload)?;
        assert!(clone.ends_with("derived-fixture"));
        assert_eq!(clone.join("profile"), base);
        assert_eq!(clone.join("drive"), vault_path);
        assert_eq!(clone.join("matrix"), folder);
        let host = home.local_id(false)?;
        let save = |target, transfer: disk::Transfer<'_>| {
            let tx = vault.writer(host)?;
            disk::archive_derived(
                &tx,
                &home,
                &dir,
                &check,
                disk::DerivedSeal {
                    output: &checked,
                    build: "b1234",
                    executable: program,
                    target,
                },
                transfer,
            )
        };
        let idle = vault.staging.entries()?;
        {
            // A matching inode alone does not prove live vault ancestry.
            let detached = Directory::absolute(&model_path)?;
            assert_eq!(dir.identity(), detached.identity());
            let tx = vault.writer(host)?;
            assert!(
                disk::archive_derived(
                    &tx,
                    &home,
                    &detached,
                    &check,
                    disk::DerivedSeal {
                        output: &checked,
                        build: "b1234",
                        executable: program,
                        target: limit - 1
                    },
                    &|_| panic!("detached parent reached transfer")
                )
                .is_err()
            );
        }
        let cap = limit - 1;
        assert!(save(cap - 1, &|_| panic!("wrong limit reached transfer")).is_err());
        assert_eq!(vault.staging.entries()?, idle);
        let sent = Cell::new(0u64);
        let interrupted = save(cap, &|step| {
            match step {
                TransferStep::Payload(n) => sent.set(sent.get() + n),
                TransferStep::Publish => return Err(Failure::io(ErrorKind::Interrupted)),
            }
            Ok(())
        });
        assert!(matches!(interrupted, Err(e) if e.0 == ErrorKind::Interrupted));
        let evidence = ["LICENSE", "README.md"];
        let originals = dir.child("files")?;
        let mut expected = checked.bytes();
        for name in evidence {
            expected += rlq_vault::fsx::Stamp::read(&originals.read(name)?)?.len;
        }
        assert_eq!(sent.get(), expected);
        assert_ne!(vault.staging.entries()?, idle);
        assert_eq!(group.entries()?, entries);
        check.verify_snapshot(&vault, &home, &dir)?;
        let resumed = |step| {
            assert!(matches!(step, TransferStep::Publish));
            Ok(())
        };
        let sealed = save(cap, &resumed)?;
        assert!(sealed.created);
        assert_eq!(vault.staging.entries()?, idle);
        assert_ne!(sealed.pin.model, check.pin.model);
        let child = group.child(&sealed.leaf)?;
        let inspected = disk::inspect(&vault, &home, &child)?;
        assert!(inspected.intact() && inspected.pin == sealed.pin);
        assert_eq!(
            home.pin(vault.id, sealed.pin.model)?.as_ref(),
            Some(&sealed.pin)
        );
        let (record, _) = disk::metadata(&vault, &child)?;
        disk::metadata(&vault, &dir)?
            .0
            .manifest()
            .verify_quantized_child(record.manifest())
            .map_err(|_| Payload)?;
        let data = &record.manifest().data;
        for (field, value) in [
            ("/slug", "parent"),
            ("/variant/label", "quantized"),
            ("/source/tool/version", "b1234"),
            ("/source/tool/sha256", program.as_str()),
        ] {
            assert_eq!(data.pointer(field).and_then(|v| v.as_str()), Some(value));
        }
        assert_eq!(
            data.pointer("/source/settings/target_size_bytes")
                .and_then(|v| v.as_u64()),
            Some(cap)
        );
        let files = child.child("files")?;
        assert_eq!(files.entries()?.len(), 3);
        for name in evidence {
            assert_eq!(digest(files.read(name)?)?, digest(originals.read(name)?)?);
        }
        let weight = files.read("model.gguf")?;
        let stamp = rlq_vault::fsx::Stamp::read(&weight)?;
        assert_eq!(disk::checked_digest(weight, stamp)?, checked.sha256());
        let again = save(cap, &resumed)?;
        assert!(!again.created);
        assert_eq!(again.pin, sealed.pin);
        assert_eq!(again.leaf, sealed.leaf);
        // Simulate a lost payload without overwriting the original bytes.
        child.promote("files", files.identity(), &home, "held-files")?;
        let empty = child.mkdir("files")?;
        assert!(save(cap, &resumed).is_err());
        // Return the exact sealed tree so the independent CLI can inspect it.
        child.promote("files", empty.identity(), &home, "empty-files")?;
        home.promote("held-files", files.identity(), &child, "files")?;
        assert_eq!(group.entries()?.len(), 2);
        assert_eq!(vault.staging.entries()?, idle);
        check.verify_snapshot(&vault, &home, &dir)?;
        checked.remove()?;
        return Ok(());
    }
    checked.remove()?;
    assert_eq!(home.entries()?, before);
    let mut changed = bytes.clone();
    let marker = b"imatrix.gguf";
    let index = changed
        .windows(marker.len())
        .position(|p| p == marker)
        .ok_or(Payload)?;
    *changed.get_mut(index).ok_or(Payload)? = b'X';
    assert!(
        pair.inspect_calibrated_output(make(&changed)?, || false)
            .is_err()
    );
    assert_eq!(home.entries()?, before);
    let mut ticks = 0;
    assert!(
        pair.inspect_calibrated_output(make(&bytes)?, || {
            ticks += 1;
            ticks == 4
        })
        .is_err()
    );
    assert_eq!(ticks, 4);
    assert_eq!(home.entries()?, before);
    pair.verify()?;
    // A synthetic inventory and test pin never authorize a real sizing run.
    let unapproved = review()?.copy_data(base, || false)?;
    assert!(matches!(
        unapproved.estimate_target(&pair, manifest, 128, || false),
        Err(super::Authentication)
    ));
    assert_eq!(home.entries()?, before);
    assert!(plan.stage(vault_path, || false).is_err());
    assert!(review()?.stage(base, || true).is_err());
    assert!(pair.stage_private(vault_path, || false).is_err());
    assert!(pair.stage_private(folder, || false).is_err());
    assert!(pair.stage_private(base, || true).is_err());
    assert_eq!(home.entries()?, before);
    let current = || -> Result<_, crate::archive::stored::Failure> {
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
    // Interrupt after the private tree exists. A cancelled copy cannot be
    // returned to a caller or left behind for the next review.
    let mut stopped = false;
    assert!(
        pair.stage_private(base, || {
            stopped = current().is_ok();
            stopped
        })
        .is_err()
    );
    assert!(stopped);
    assert_eq!(home.entries()?, before);
    assert_ne!(private_digest, expected_matrix);
    for explicit in [true, false] {
        use std::io::Read;
        let private = pair.stage_private(base, || false)?;
        private.verify()?;
        assert_eq!(private.path, base.join(private.tree.name()));
        let staged = current()?;
        let name = "imatrix.gguf";
        assert_eq!(staged.entries()?, [(name.to_owned(), false)]);
        staged.require_private_data(name)?;
        let (grant, stamp) = private.asset()?;
        assert_eq!(grant, private.path.join(name));
        assert_ne!(grant, folder.join(name));
        assert_eq!(stamp, rlq_vault::fsx::Stamp::read(&staged.read(name)?)?);
        let mut data = Vec::new();
        staged
            .read(name)?
            .take(4096)
            .read_to_end(&mut data)
            .map_err(|_| Payload)?;
        assert_eq!(&BASE64_STANDARD.encode(&data), private_base64);
        assert_eq!(&rlq_vault::records::digest(&data), private_digest);
        let expected = std::collections::BTreeMap::from([(
            name.to_owned(),
            (data.len() as u64, private_digest.clone()),
        )]);
        private.tree.verify_data(&private.path, &expected)?;
        if explicit {
            private.remove()?;
        } else {
            drop(private);
        }
        assert_eq!(home.entries()?, before);
        pair.verify()?;
    }
    // Interrupt a partially copied tree, independent of chunk sizes.
    let mut interrupted = false;
    let attempt = review()?.stage(base, || {
        interrupted = current().is_ok_and(|dir| dir.entries().is_ok_and(|v| !v.is_empty()));
        interrupted
    });
    assert!(interrupted && attempt.is_err());
    assert_eq!(home.entries()?, before);
    // Ad hoc signatures satisfy integrity checks but cannot establish
    // Developer ID ownership. Failure must retire the temporary files.
    assert!(matches!(
        review()?.stage(base, || false),
        Err(super::Authentication)
    ));
    assert_eq!(home.entries()?, before);
    for explicit in [true, false] {
        let session = review()?.copy_data(base, || false)?;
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
        session.verify_data()?;
        crate::supervision::verify_fixture_images(
            &session.tree,
            &session.path,
            &session.plan.selection.files,
            || Ok(()),
        )
        .map_err(|_| Payload)?;
        if explicit {
            session.probe_parent(&parent, None, || false)?;
            session.probe_parent(&parent, Some(&pair), || false)?;
            let inventory = home.entries()?;
            assert!(session.probe_output(&pair, 0, || false).is_err());
            assert!(session.probe_output(&pair, limit, || false).is_err());
            assert!(session.probe_output(&pair, limit - 1, || true).is_err());
            session.probe_output(&pair, limit - 1, || false)?;
            assert!(matches!(
                session.check_output_isolation(&pair, limit - 1, || false),
                Err(super::Authentication)
            ));
            assert_eq!(home.entries()?, inventory);
            assert!(session.probe_parent(&parent, Some(&pair), || true).is_err());
            assert!(matches!(
                session.check_pair_isolation(&pair, || false),
                Err(super::Authentication)
            ));
            parent.verify()?;
        }
        assert!(matches!(session.verify(), Err(super::Authentication)));
        session.verify_data()?;
        if explicit {
            session.remove()?
        } else {
            drop(session)
        }
        assert_eq!(home.entries()?, before);
    }
    Ok(())
}
