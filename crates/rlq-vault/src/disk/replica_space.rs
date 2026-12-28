//! Remaining managed copy writes. Never deduct protection or history.
use super::*;

pub(super) fn original(check: &Check, dir: &Directory, path: &str) -> Result<Option<File>> {
    // A reconstructed stage may contain holes before its final byte.
    if !check.intact() {
        return Ok(None);
    }
    Ok(Some(dir.read_path(&format!("files/{path}"))?))
}

impl ReplicaInputs<'_> {
    pub(super) fn review(
        &mut self,
        stage: &Directory,
        resume: &mut publish::Resume,
        reference: &Reference,
        dir: &Directory,
        verify: &dyn Fn() -> Result<()>,
    ) -> Result<bool> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(false);
        };
        resume.review_sparse(stage, reference, dir, &self.sources, reader, verify)
    }
}

// Credit only allocation units wholly inside matching runs. A write to a
// single missing byte can still need the entire surrounding allocation unit.
fn sparse_credit(len: u64, gaps: &BTreeMap<u64, usize>, unit: u64) -> Result<(u64, u64)> {
    ensure(unit != 0)?;
    let mut bytes = len;
    let mut allocated = 0u64;
    let mut cursor = 0u64;
    for (&offset, &matched) in gaps {
        let start = offset.checked_add(matched as u64).ok_or(BAD)?;
        let end = offset
            .checked_add(rlq_repair::BLOCK as u64)
            .ok_or(BAD)?
            .min(len);
        ensure(cursor <= offset && start < end)?;
        bytes = bytes.checked_sub(end - start).ok_or(BAD)?;
        allocated = allocated
            .checked_add(
                (start - start % unit)
                    .saturating_sub(cursor.checked_next_multiple_of(unit).ok_or(BAD)?),
            )
            .ok_or(BAD)?;
        cursor = end;
    }
    allocated = allocated
        .checked_add(
            (len - len % unit).saturating_sub(cursor.checked_next_multiple_of(unit).ok_or(BAD)?),
        )
        .ok_or(BAD)?;
    Ok((bytes, allocated))
}

impl Reference {
    pub(super) fn expected_payload(&self) -> BTreeMap<String, (u64, String)> {
        self.payload_hashes()
            .map(|(name, len, hash)| (name.to_owned(), (len, hex_digest(hash))))
            .collect()
    }
    pub(super) fn replica_space(
        &self,
        unit: u64,
        history: u64,
        prior: Option<(Uuid, &publish::Resume)>,
    ) -> Result<ArchiveBudget> {
        let mut peak = self.copy_peak(unit, history)?;
        let mut bytes = self
            .payload_hashes()
            .try_fold(history, |n, (_, size, _)| n.checked_add(size).ok_or(BAD))?;
        let mut evidence = None;
        if let Some((job, verified)) = prior {
            let mut deduct = |len, allocated| -> Result<()> {
                bytes = bytes.checked_sub(len).ok_or(BAD)?;
                peak = peak.checked_sub(allocated).ok_or(BAD)?;
                Ok(())
            };
            for file in verified.complete.values() {
                deduct(
                    file.len,
                    file.len.checked_next_multiple_of(unit).ok_or(BAD)?,
                )?;
            }
            for file in verified.prefixes.values() {
                deduct(file.len, file.len - file.len % unit)?;
            }
            for row in verified.sparse.values() {
                let (len, allocated) = sparse_credit(row.stamp.len, &row.gaps, unit)?;
                deduct(len, allocated)?;
            }
            evidence = Some(records::digest(
                &serde_json::to_vec(&(job, verified)).map_err(|_| BAD)?,
            ));
        }
        let floor = bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(64 << 20))
            .ok_or(BAD)?;
        Ok(ArchiveBudget {
            peak_bytes: peak.max(floor),
            copy_bytes: bytes,
            unit,
            evidence,
        })
    }
}

pub fn replica_budget(
    (src, dir): Origin<'_>,
    dst: &Vault,
    local: &Directory,
    check: &Check,
    donors: &[Origin<'_>],
    (group, leaf): (&str, &str),
    history: u64,
) -> Result<ArchiveBudget> {
    let (reference, status) = auth(src, dir, Some(&check.pin))?;
    ensure(status == check.replicas)?;
    let pin = Pin {
        vault: dst.id,
        ..check.pin.clone()
    };
    let slot = publish::slot(dst, ("copy", group, leaf, &pin))?;
    let calculate = |prior| reference.replica_space(dst.staging.available()?.0, history, prior);
    let Some((job, stage)) = publish::preview_stage(dst, local, "copy", &slot)? else {
        return calculate(None);
    };
    let verify = || {
        src.unchanged()?;
        dst.unchanged()
    };
    let Some(mut resume) = publish::review_data(
        &stage,
        &reference.expected_payload(),
        |path| original(check, dir, path),
        "copy",
        &verify,
    )?
    else {
        return calculate(None);
    };
    if !resume.sparse.is_empty()
        && !replica_inputs(&reference, dir, check, donors, local)?.review(
            &stage,
            &mut resume,
            &reference,
            dir,
            &verify,
        )?
    {
        return calculate(None);
    }
    verify()?;
    calculate(Some((job, &resume)))
}

#[test]
fn partial_gaps_and_shared_units() -> Result<()> {
    let block = rlq_repair::BLOCK as u64;
    let gaps = BTreeMap::from([(0, 4100), (block, 10)]);
    assert_eq!(sparse_credit(block + 20, &gaps, 4096)?, (4110, 4096));
    assert_eq!(
        sparse_credit(4 * block, &gaps, 2 * block)?,
        (2 * block + 4110, 2 * block)
    );
    assert!(sparse_credit(block + 10, &gaps, 4096).is_err());
    Ok(())
}
