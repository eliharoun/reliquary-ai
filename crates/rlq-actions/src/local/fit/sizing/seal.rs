//! Only a checked result from the approved producer can become a sibling.
use super::*;
use rlq_engine::archive::stored::QuantizedCandidate;

// The disposable writer is still subject to the quantizer's RLIMIT_FSIZE.
// Journal replay reserves room for new lines within this bound. It also
// covers the bounded manifests, signatures, pending records and local pins.
pub(super) const MIN_TARGET: u64 = 64 << 20;

pub(super) fn file_limit(target: u64, bytes: u64, retained: &[(&str, u64)]) -> Result<()> {
    if target < MIN_TARGET || bytes == 0 || bytes > target {
        return Err(Fault::Unsupported);
    }
    let mut sizes = vec![bytes];
    // Same per-file metadata allowance as disk::archive_cost, including
    // the new weight's path and all retained licence and card names.
    let mut metadata = 65536u64 + 2048 + 4 * "model.gguf".len() as u64;
    for &(name, size) in retained {
        if size > target {
            return Err(Fault::Unsupported);
        }
        sizes.push(size);
        metadata = (name.len() as u64)
            .checked_mul(4)
            .and_then(|n| n.checked_add(2048))
            .and_then(|n| metadata.checked_add(n))
            .ok_or(Fault::Unsupported)?;
    }
    let (recovery, both_indices) = rlq_vault::protection(&sizes)?;
    if metadata > target || recovery > target || both_indices / 2 > target {
        return Err(Fault::Unsupported);
    }
    Ok(())
}

fn fits(bytes: u64, facts: &rlq_model::Facts, context: u64, on: Option<&str>) -> Result<()> {
    if rlq_model::role("model.gguf", Some(facts)) != Role::Weights
        || facts.context.is_none_or(|max| context > max)
    {
        return Err(Fault::Unsupported);
    }
    let host = match Context::shrink_host(on)? {
        ShrinkHost::Local => Hardware::detect().map_err(|_| Fault::Unsupported)?,
        ShrinkHost::Hypothetical(host) => host,
        ShrinkHost::Inventory => return Err(Fault::Restricted),
    };
    let result =
        estimate(bytes, 0, Some(facts), Some(context), &host).map_err(|_| Fault::Unsupported)?;
    if result.context != context
        || result.kv_bytes.is_none()
        || result.qualified
        || result.rating == rlq_fit::Rating::TooLarge
    {
        return Err(Fault::Unsupported);
    }
    Ok(())
}

pub(super) fn publish(
    live: &Live,
    plan: &SizingPlan,
    build: &str,
    candidate: &QuantizedCandidate,
    active: &dyn Fn() -> Result<()>,
) -> Result<ConversionReceipt> {
    publish_checked(
        live,
        plan,
        build,
        candidate.parent(),
        disk::DerivedSeal {
            output: candidate.output(),
            build: candidate.build(),
            executable: candidate.executable_sha256(),
            target: candidate.target_bytes(),
        },
        active,
    )
}

#[cfg(test)]
pub(super) fn publish_fixture(
    live: &Live,
    plan: &SizingPlan,
    output: &disk::CalibratedOutput,
    active: &dyn Fn() -> Result<()>,
) -> Result<ConversionReceipt> {
    publish_checked(
        live,
        plan,
        "b1234",
        &live.observed.check.pin,
        disk::DerivedSeal {
            output,
            build: "b1234",
            executable: &plan.executable_sha256,
            target: plan.target_bytes,
        },
        active,
    )
}

fn publish_checked(
    live: &Live,
    plan: &SizingPlan,
    build: &str,
    parent: &records::Pin,
    candidate: disk::DerivedSeal<'_>,
    active: &dyn Fn() -> Result<()>,
) -> Result<ConversionReceipt> {
    active()?;
    live.verify()?;
    let obs = &live.observed;
    let matrix = obs.matrix.as_ref().ok_or(Fault::Changed)?;
    let pin = &obs.check.pin;
    let output = candidate.output;
    if plan.status != "ready"
        || plan.target != "macos-arm64-metal"
        || parent != pin
        || pin.vault != obs.v.id
        || pin.vault.to_string() != plan.drive
        || pin.model.to_string() != plan.model
        || pin.content != plan.content_id
        || !matrix.matches(&plan.model_sha256, &plan.imatrix_sha256)
        || matrix.private_sha256() != plan.private_sha256
        || matrix.private_bytes() != plan.private_bytes
        || candidate.build != build
        || candidate.executable != plan.executable_sha256
        || candidate.target != plan.target_bytes
    {
        return Err(Fault::Changed);
    }
    output.verify()?;
    let input = obs.check.sizing_input(&obs.v, &obs.local, &obs.dir)?;
    let (record, _) = disk::metadata(&obs.v, &obs.dir)?;
    if record.pin() != pin || input.digest != plan.model_sha256 || input.size <= plan.target_bytes {
        return Err(Fault::Changed);
    }
    let evidence = record
        .manifest()
        .quantization_evidence()
        .map_err(|_| Fault::Unsupported)?;
    let content = evidence
        .projected_content_id(output.sha256())
        .map_err(|_| Fault::Unsupported)?;
    let bytes = output.bytes();
    file_limit(plan.target_bytes, bytes, evidence.sizes())?;
    fits(bytes, output.facts(), plan.context, live.on.as_deref())?;
    let (unit, free) = obs.v.staging.available()?;
    if disk::shrink_budget(bytes, evidence.sizes(), unit, free)?.0 != bytes {
        return Err(Fault::InsufficientSpace);
    }

    // Take locks in the same order as every ordinary archive. Neither
    // the private publication receipt nor the catalogue can race a save.
    let host = obs.local.local_id(false)?;
    let profile_lock = obs.local.lock(host)?;
    live.verify()?;
    let scope = || live.profile.verify(&live.cx, &live.binding);
    let records = CatalogueWriter::capture(&obs.local, &profile_lock, &scope)?;
    let mut catalogue = live.cx.catalogue()?;
    records.verify()?;
    // The writer changes its own marker. After the guarded claim, recheck
    // paths and held inputs without comparing the old writer generation.
    let guard = || -> Result<()> {
        active()?;
        profile_lock.verify()?;
        live.profile.verify(&live.cx, &live.binding)?;
        if obs.local.pin(pin.vault, pin.model)?.as_ref() != Some(pin)
            || obs.local.identity_key(false)?.public_key() != obs.v.public_key
        {
            return Err(Fault::Changed);
        }
        outside_remembered(&live.cx.raw_catalogue()?, &live.folder)?;
        if Directory::absolute(&live.cx.vault)?.identity() != obs.v.root.identity()
            || Directory::absolute(&live.cx.vault.join("models").join(&obs.location))?.identity()
                != obs.dir.identity()
        {
            return Err(Fault::Changed);
        }
        matrix.verify().map_err(|_| Fault::Changed)?;
        output.verify().map_err(|_| Fault::Changed)?;
        active()
    };
    let refusal = std::cell::Cell::new(None);
    let denied = |reason| {
        refusal.set(Some(reason));
        Failure::io(ErrorKind::InvalidData)
    };
    let authority = || guard().map_err(denied);
    let checked = |error: Failure| refusal.take().unwrap_or_else(|| Fault::from(error));
    let tx = obs
        .generation
        .claim_guarded(&obs.v, &live.cx.vault, host, &authority)
        .map_err(&checked)?;
    let sealed = disk::archive_derived(&tx, &obs.local, &obs.dir, &obs.check, candidate, &|_| {
        active().map_err(denied)
    })
    .map_err(&checked)?;
    tx.verify().map_err(&checked)?;
    if sealed.pin.content != content
        || sealed.pin.vault != pin.vault
        || sealed.pin.model == pin.model
    {
        return Err(Fault::Changed);
    }
    live.cx.remember(&mut catalogue)?;
    if sealed.created {
        catalogue.inverse.insert(
            plan.drive.clone(),
            Inverse::Added {
                model: sealed.pin.model.to_string(),
                record: sealed.pin.record.clone(),
            },
        );
    }
    catalogue
        .history
        .push((plan.id.clone(), "shrink.convert".into(), plan.drive.clone()));
    tx.verify().map_err(checked)?;
    records.save(&catalogue)?;
    Ok(ConversionReceipt {
        id: plan.id.clone(),
        drive: plan.drive.clone(),
        parent: plan.model.clone(),
        model: sealed.pin.model.to_string(),
        content_id: content,
        sha256: output.sha256().to_owned(),
        bytes,
        created: sealed.created,
    })
}

#[test]
fn writer_limit_covers_retained_files_and_combined_repair() -> Result<()> {
    let limit = MIN_TARGET;
    file_limit(limit, limit, &[("LICENSE", limit)])?;
    assert_eq!(file_limit(limit - 1, 1, &[]), Err(Fault::Unsupported));
    assert_eq!(file_limit(limit, limit + 1, &[]), Err(Fault::Unsupported));
    assert_eq!(
        file_limit(limit, 1, &[("README", limit + 1)]),
        Err(Fault::Unsupported)
    );
    assert_eq!(
        file_limit(limit, limit, &[("card", limit); 32]),
        Err(Fault::Unsupported)
    );
    Ok(())
}

#[test]
fn checked_output_requires_exact_context_and_unqualified_fit() -> Result<()> {
    let mut facts = rlq_model::Facts {
        architecture: Some("llama".into()),
        layers: Some(2),
        context: Some(4096),
        tensors: 2,
        ..Default::default()
    };
    facts
        .dimensions
        .insert("embedding_length".into(), vec![4096]);
    facts
        .dimensions
        .insert("attention.head_count".into(), vec![32]);
    facts
        .dimensions
        .insert("attention.head_count_kv".into(), vec![8, 4]);
    let on = Some("16GB Mac");
    fits(1 << 30, &facts, 4096, on)?;
    assert_eq!(fits(1 << 30, &facts, 4097, on), Err(Fault::Unsupported));
    assert_eq!(fits(20 << 30, &facts, 4096, on), Err(Fault::Unsupported));
    facts
        .dimensions
        .insert("attention.value_length".into(), vec![96]);
    assert_eq!(fits(1 << 30, &facts, 4096, on), Err(Fault::Unsupported));
    Ok(())
}
