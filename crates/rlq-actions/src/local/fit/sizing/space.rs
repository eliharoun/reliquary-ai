//! Conversion keeps the private writer output while the vault seals its copy.
//! Budget both at the reviewed ceiling, even if a retry might reuse a file.
use super::*;

const RESERVE: u64 = 2 << 30;

#[derive(serde::Serialize, PartialEq, Eq, Debug)]
pub(super) struct Space {
    pub(super) temporary: u64,
    pub(super) vault: u64,
    pub(super) shared: bool,
    pub(super) sufficient: bool,
}

pub(super) fn review(observed: &Observation, plan: &SizingPlan) -> Result<Space> {
    if plan.status != "ready" {
        return Err(Fault::Restricted);
    }
    let Observation {
        v,
        local,
        dir,
        check,
        ..
    } = observed;
    let matrix = observed.matrix.as_ref().ok_or(Fault::Changed)?;
    let input = check.sizing_input(v, local, dir)?;
    let (parent, _) = disk::metadata(v, dir)?;
    if parent.pin() != &check.pin
        || plan.drive != v.id.to_string()
        || plan.model != check.pin.model.to_string()
        || plan.content_id != check.pin.content
        || plan.model_sha256 != input.digest
        || !matrix.matches(&plan.model_sha256, &plan.imatrix_sha256)
        || matrix.private_bytes() != plan.private_bytes
        || matrix.private_sha256() != plan.private_sha256
        || plan.target_bytes >= input.size
        || input
            .minimum_layout_bytes
            .is_none_or(|n| plan.target_bytes < n)
    {
        return Err(Fault::Changed);
    }
    let retained = parent
        .manifest()
        .quantization_evidence()
        .map_err(|_| Fault::Unsupported)?;
    if v.staging.fat_file_limit()? || local.fat_file_limit()? {
        return Err(Fault::FatWrite);
    }
    let cost = calculate(
        plan.target_bytes,
        plan.temporary_bytes.ok_or(Fault::Changed)?,
        retained.sizes(),
        local.available()?,
        v.staging.available()?,
        local.identity().device == v.staging.identity().device,
    )?;
    check
        .verify_snapshot(v, local, dir)
        .map_err(|_| Fault::Changed)?;
    matrix.verify().map_err(|_| Fault::Changed)?;
    Ok(cost)
}

fn calculate(
    target: u64,
    staged: u64,
    retained: &[(&str, u64)],
    (local_unit, local_free): (u64, u64),
    (vault_unit, vault_free): (u64, u64),
    shared: bool,
) -> Result<Space> {
    if !(1..=1 << 53).contains(&target)
        || local_unit == 0
        || vault_unit == 0
        || staged == 0
        || !staged.is_multiple_of(local_unit)
    {
        return Err(Fault::Invalid);
    }
    // The sizing estimate already includes the private matrix directory.
    // Add the pre-created output and its own directory using the same rounding.
    let temporary = super::temporary(Some(staged), target, local_unit)?.ok_or(Fault::Invalid)?;
    // Use the archive's own protection, metadata, directory and scratch costs.
    // Never quietly lower an agreed target when the available space changes.
    let (ceiling, _, vault) = disk::shrink_budget(target, retained, vault_unit, u64::MAX)?;
    if ceiling != target || vault < RESERVE {
        return Err(Fault::Invalid);
    }
    let sufficient = if shared {
        // The archive peak includes one reserve for this volume. Free space
        // observations may differ because of quotas or concurrent allocations.
        local_free.min(vault_free) >= temporary.checked_add(vault).ok_or(Fault::Invalid)?
    } else {
        local_free >= temporary.checked_add(RESERVE).ok_or(Fault::Invalid)? && vault_free >= vault
    };
    Ok(Space {
        temporary,
        vault,
        shared,
        sufficient,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVIDENCE: &[(&str, u64)] = &[("LICENSE", 12), ("docs/README.md", 65537)];

    #[test]
    fn shared_volume_counts_both_copies_and_one_reserve() -> Result<()> {
        let review = |a, b| calculate(4097, 16384, EVIDENCE, (4096, a), (4096, b), true);
        let cost = review(u64::MAX, u64::MAX)?;
        assert!(cost.shared && cost.sufficient);
        assert_eq!(cost.temporary, 16384 + 3 * 4096);
        assert_eq!(
            cost.vault,
            disk::shrink_budget(4097, EVIDENCE, 4096, u64::MAX)?.2
        );
        let peak = cost.temporary + cost.vault;
        assert_eq!(review(peak, peak)?, cost);
        for (a, b) in [(peak - 1, peak), (peak, peak - 1), (0, 0)] {
            assert_eq!(
                review(a, b)?,
                Space {
                    sufficient: false,
                    ..cost
                }
            );
        }
        Ok(())
    }

    #[test]
    fn separate_volumes_round_independently_and_each_keep_reserve() -> Result<()> {
        let review = |a, b| calculate(65536, 4 * 4096, EVIDENCE, (4096, a), (65536, b), false);
        let cost = review(u64::MAX, u64::MAX)?;
        assert!(!cost.shared && cost.sufficient);
        assert_eq!(cost.temporary, 5 * 4096 + 65536);
        assert_eq!(
            cost.vault,
            disk::shrink_budget(65536, EVIDENCE, 65536, u64::MAX)?.2
        );
        assert!(cost.vault > disk::shrink_budget(65536, &[], 65536, u64::MAX)?.2);
        let local = RESERVE + cost.temporary;
        assert_eq!(review(local, cost.vault)?, cost);
        assert!(!review(local - 1, u64::MAX)?.sufficient);
        assert!(!review(u64::MAX, cost.vault - 1)?.sufficient);
        Ok(())
    }

    #[test]
    fn invalid_caps_units_and_overflows_are_not_space_estimates() {
        let free = u64::MAX;
        for (target, staged, a, b) in [
            (0, 4096, 4096, 4096),
            ((1 << 53) + 1, 4096, 4096, 4096),
            (1, 4096, 0, 4096),
            (1, 4096, 4096, 0),
            (1, 0, 4096, 4096),
            (1, 4095, 4096, 4096),
            (1, u64::MAX, 1, 4096),
            (1, u64::MAX - RESERVE, 1, 4096),
            (1, 4096, 4096, u64::MAX),
        ] {
            for shared in [true, false] {
                assert!(calculate(target, staged, &[], (a, free), (b, free), shared).is_err());
            }
        }
        assert!(
            calculate(
                1,
                4096,
                &[("LICENSE", u64::MAX)],
                (4096, free),
                (4096, free),
                true
            )
            .is_err()
        );
    }
}
