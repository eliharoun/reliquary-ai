//! Storage only. The engine is responsible for authorizing a particular
//! producer, measuring fit and obtaining consent before requesting a seal.
use super::*;

pub struct DerivedSeal<'a> {
    pub output: &'a CalibratedOutput,
    pub build: &'a str,
    pub executable: &'a str,
    pub target: u64,
}

/// Seal a new sibling without ever taking a caller-selected source path,
/// inventory or destination. A retry needs the same authenticated inputs.
pub fn archive_derived(
    tx: &crate::layout::Transaction<'_>,
    local: &Directory,
    parent: &Directory,
    check: &Check,
    request: DerivedSeal<'_>,
    transfer: Transfer<'_>,
) -> Result<Sealed> {
    let DerivedSeal {
        output,
        build,
        executable,
        target,
    } = request;
    tx.verify()?;
    let vault = tx.vault();
    vault.root.controlled()?;
    vault.models.controlled()?;
    vault.staging.controlled()?;
    let signer = local.identity_key(false)?;
    ensure(signer.public_key() == vault.public_key)?;
    let input = check.sizing_input(vault, local, parent)?;
    let candidate = || output.sealed_input(local, parent, &input, target);
    candidate()?;
    let (reference, replicas) = auth(vault, parent, Some(&check.pin))?;
    ensure(reference.pin() == &check.pin && replicas == [Replica::Valid; 4])?;
    let original = reference.manifest();
    let evidence = original.quantization_evidence().map_err(|_| BAD)?;
    let content = evidence
        .projected_content_id(output.sha256())
        .map_err(|_| BAD)?;
    let name = original
        .data
        .get("slug")
        .and_then(|s| s.as_str())
        .ok_or(BAD)?;
    ensure(crate::paths::slug(name) == name)?;
    let dest = vault.models.child(name)?;
    dest.controlled()?;
    parent.direct_child_of(&dest)?;
    let record = |parity: &str, index: &str| {
        original
            .quantized_record(records::DerivedRecord {
                build,
                executable,
                target,
                bytes: output.bytes(),
                sha256: output.sha256(),
                parity,
                index,
                facts: output.facts(),
            })
            .map_err(|_| BAD)
    };
    // Validate the complete proposed description before reserving space.
    // These placeholders are never signed or written.
    let placeholder = "0".repeat(64);
    let projection =
        records::Manifest::read(&record(&placeholder, &placeholder)?).map_err(|_| BAD)?;
    let identity = records::digest(
        &serde_json::to_vec(&(&check.pin, build, executable, target, &content)).map_err(|_| BAD)?,
    );
    let paths = crate::paths::locations(name, None, &content, "quantized", &identity).ok_or(BAD)?;
    let leaf = paths.last().and_then(|s| s.rsplit('/').next()).ok_or(BAD)?;
    let publication = publish::Target {
        vault,
        local,
        tx,
        action: "save",
        leaf,
        slot: publish::slot(vault, ("quantize", name, leaf, &identity))?,
    };
    let verify = || {
        transfer(TransferStep::Publish)?;
        tx.verify()?;
        check.verify_snapshot(vault, local, parent)?;
        candidate()?;
        parent.direct_child_of(&dest)?;
        ensure(local.identity_key(false)?.public_key() == vault.public_key)
    };
    let existing = |dir: &Directory, pin: &Pin| -> Result<Sealed> {
        let (child, replicas) = auth(vault, dir, Some(pin))?;
        ensure(child.pin() == pin && pin.content == content && replicas == [Replica::Valid; 4])?;
        original
            .verify_quantized_child(child.manifest())
            .map_err(|_| BAD)?;
        let data = &child.manifest().data;
        for key in [
            "/slug",
            "/variant",
            "/source/tool",
            "/source/settings",
            "/files",
            "/licence",
        ] {
            ensure(data.pointer(key) == projection.data.pointer(key))?;
        }
        Ok(Sealed {
            created: false,
            leaf: leaf.into(),
            pin: pin.clone(),
        })
    };
    if let Some(state) = publication.pending()? {
        let dir = match maybe(dest.child(leaf))? {
            Some(dir) => dir,
            None => vault.staging.child(&state.job.to_string())?,
        };
        let result = existing(&dir, &state.pin)?;
        verify()?;
        publication.finish(&dest, &state, None)?;
        return Ok(result);
    }
    if let Some(dir) = maybe(dest.child(leaf))? {
        let child = inspect(vault, local, &dir)?;
        let result = existing(&dir, &child.pin)?;
        verify()?;
        child.verify_snapshot(vault, local, &dir)?;
        return Ok(result);
    }

    let mut expected = BTreeMap::new();
    for &(path, len) in evidence.sizes() {
        expected.insert(
            format!("files/{path}"),
            (len, evidence.hash(path).map_err(|_| BAD)?.to_owned()),
        );
    }
    ensure(
        expected
            .insert(
                "files/model.gguf".into(),
                (output.bytes(), output.sha256().to_owned()),
            )
            .is_none(),
    )?;
    let source = |path: &str| {
        if path == "model.gguf" {
            candidate()
        } else {
            evidence.hash(path).map_err(|_| BAD)?;
            parent.read_path(&format!("files/{path}"))
        }
    };
    let sizes: Vec<_> = expected.values().map(|v| v.0).collect();
    let publish::Work {
        job,
        stage,
        verified,
    } = publication.work(
        &expected,
        |path| source(path).map(Some),
        |_, _| Err(BAD),
        &|prior| {
            let (unit, free) = vault.staging.available()?;
            let total = archive_cost(
                &sizes,
                evidence.sizes().iter().map(|v| v.0).chain(["model.gguf"]),
                unit,
                u64::MAX,
            )?;
            ArchiveBudget::remaining(
                total,
                sizes
                    .iter()
                    .try_fold(0u64, |n, &size| n.checked_add(size).ok_or(BAD))?,
                unit,
                free,
                prior,
            )?;
            Ok(())
        },
    )?;
    let payload = stage.child("files")?;
    let copy = ArchiveCopy {
        tx,
        payload: &payload,
        verified: &verified,
        transfer,
    };
    let mut incoming = Vec::new();
    for (full, (length, digest)) in &expected {
        tx.verify()?;
        let file = source(full.strip_prefix("files/").ok_or(BAD)?)?;
        let stamp = Stamp::read(&file)?;
        ensure(stamp.len == *length)?;
        let sha256 = scan::hash(digest).map_err(|_| BAD)?;
        copy.member(full, file, stamp, *length, sha256)?;
        incoming.push(scan::Incoming {
            path: full,
            length: *length,
            sha256,
        });
    }
    verify()?;
    let repair = stage.child("repair")?;
    let seal = write_repair(
        &repair,
        projection.layout,
        &|| {
            transfer(TransferStep::Publish)?;
            tx.verify()
        },
        #[cfg(test)]
        "save",
        |parity, index| {
            let seal = scan::protect(
                &Tree::open(&stage)?,
                &incoming,
                parity,
                index,
                &mut vault.staging.scratch()?,
            )?;
            let hash = seal.index_hash;
            Ok((seal, hash))
        },
    )?;
    verify()?;
    let raw = record(
        &hex_digest(seal.recovery_hash),
        &hex_digest(seal.index_hash),
    )?;
    let child = seal_archive(tx, local, &signer, &stage, &repair, &raw, &projection.sums)?;
    existing(&stage, &child.pin)?;
    verify()?;
    publication.publish(&dest, &stage, job, &child)?;
    Ok(Sealed {
        created: true,
        leaf: leaf.into(),
        pin: child.pin,
    })
}
