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
    select(observed, plan, Some(plan.target_bytes)).map(|(_, space)| space)
}

pub(super) fn select(
    observed: &Observation,
    plan: &SizingPlan,
    approved: Option<u64>,
) -> Result<(u64, Space)> {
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
    let minimum = input.minimum_layout_bytes.ok_or(Fault::Changed)?;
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
        || plan.target_bytes < minimum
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
    // Every candidate uses the same allocation units and free space snapshots.
    let staged = plan.temporary_bytes.ok_or(Fault::Changed)?;
    let local_space = local.available()?;
    let vault_space = v.staging.available()?;
    let shared = local.identity().device == v.staging.identity().device;
    let cost = choose(plan.target_bytes, minimum, approved, |target| {
        calculate(
            target,
            staged,
            retained.sizes(),
            local_space,
            vault_space,
            shared,
        )
    })?;
    check
        .verify_snapshot(v, local, dir)
        .map_err(|_| Fault::Changed)?;
    matrix.verify().map_err(|_| Fault::Changed)?;
    Ok(cost)
}

fn choose(
    ceiling: u64,
    minimum: u64,
    approved: Option<u64>,
    cost: impl Fn(u64) -> Result<Space>,
) -> Result<(u64, Space)> {
    let floor = minimum.max(seal::MIN_TARGET);
    if let Some(target) = approved {
        if !(floor..=ceiling).contains(&target) {
            return Err(Fault::Changed);
        }
        let exact = cost(target)?;
        if !exact.sufficient {
            return Err(Fault::Changed);
        }
        return Ok((target, exact));
    }
    let full = cost(ceiling)?;
    if full.sufficient || floor >= ceiling {
        return Ok((ceiling, full));
    }
    let mut best = cost(floor)?;
    if !best.sufficient {
        return Ok((ceiling, full));
    }
    // Rounded allocations and protection costs never decrease as the weight
    // grows. Only the initial review may select a smaller target.
    let (mut low, mut high) = (floor, ceiling);
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        let candidate = cost(mid)?;
        if candidate.sufficient {
            low = mid;
            best = candidate;
        } else {
            high = mid;
        }
    }
    Ok((low, best))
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
    fn largest_shared_target_includes_retained_evidence_and_parity() -> Result<()> {
        // Three evidence blocks leave this many weight blocks before a new window.
        let target = (4096 - 3) * 65536;
        let ceiling = target + 1234567;
        let price = |n, available| {
            calculate(
                n,
                16384,
                EVIDENCE,
                (4096, available),
                (4096, u64::MAX),
                true,
            )
        };
        let at_limit = price(target, u64::MAX)?;
        let free = at_limit.temporary + at_limit.vault;
        let expected = (target, at_limit);
        assert!(!price(target + 1, free)?.sufficient);
        assert_eq!(choose(ceiling, 1, None, |n| price(n, free))?, expected);
        assert_eq!(choose(ceiling, 1, None, |n| price(n, u64::MAX))?.0, ceiling);
        assert_eq!(
            choose(ceiling, 1, Some(target), |n| price(n, u64::MAX))?,
            expected
        );
        assert_eq!(
            choose(ceiling, 1, Some(target), |n| price(n, free - 1)),
            Err(Fault::Changed)
        );
        Ok(())
    }

    #[test]
    fn separate_target_preserves_floor_and_exact_approval() -> Result<()> {
        let target = seal::MIN_TARGET + 65536;
        let ceiling = target + 65536;
        let price = |n, a, b| calculate(n, 16384, EVIDENCE, (4096, a), (65536, b), false);
        let at_limit = price(target, u64::MAX, u64::MAX)?;
        for (local, vault) in [
            (at_limit.temporary + RESERVE, u64::MAX),
            (u64::MAX, at_limit.vault),
        ] {
            let cost = |n| price(n, local, vault);
            assert!(!cost(target + 1)?.sufficient);
            assert_eq!(
                choose(ceiling, target, None, cost)?,
                (target, cost(target)?)
            );
            assert_eq!(
                choose(ceiling, target + 1, None, cost)?,
                (ceiling, cost(ceiling)?)
            );
            for (max, min, agreed) in [
                (ceiling, target + 1, target),
                (target - 1, 1, target),
                (ceiling, 1, seal::MIN_TARGET - 1),
            ] {
                assert_eq!(choose(max, min, Some(agreed), cost), Err(Fault::Changed));
            }
        }
        let below = seal::MIN_TARGET - 1;
        let cost = |n| price(n, u64::MAX, u64::MAX);
        assert_eq!(choose(below, 1, None, cost)?, (below, cost(below)?));
        Ok(())
    }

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
