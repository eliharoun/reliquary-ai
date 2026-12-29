use super::*;
use rlq_vault::fsx::DiskObservation;
use std::collections::BTreeSet;

fn loss(volume: &VolumeBudget, mode: &CopyMode) -> VolumeLoss {
    if volume.same_volume {
        VolumeLoss::SharedVolume
    } else if volume.shared_backing_detected {
        VolumeLoss::SharedBacking
    } else if *mode != CopyMode::Verified {
        VolumeLoss::SourceOnly
    } else if volume.independence_confirmed {
        VolumeLoss::EitherVolume
    } else {
        VolumeLoss::UnknownBacking
    }
}

fn can_reserve(volume: Option<&VolumeBudget>) -> bool {
    volume.is_none_or(|v| v.independence_confirmed && !v.same_volume && !v.shared_backing_detected)
}
const GB: u64 = 1_000_000_000;
const RESERVE: u64 = 2 << 30;
#[cfg(test)]
mod presence_tests;
pub(crate) mod ratings;

fn fresh_candidate(item: &CopyEstimate) -> bool {
    !item.proposed
        && item
            .target_mode
            .as_ref()
            .is_none_or(|mode| *mode == CopyMode::Create)
}

// Each missing priority copy has equal value. Taking the smallest first
// maximises their count, then minimises bytes before choosing new material.
fn reserve_priority(items: &mut [CopyEstimate], remaining: &mut u64) -> Result<()> {
    if items.len() > 128 {
        return Err(Fault::Unsupported);
    }
    let mut candidates = items
        .iter_mut()
        .filter(|r| r.high_priority && fresh_candidate(r))
        .collect::<Vec<_>>();
    candidates.sort_by(|a, b| (a.peak_bytes, &a.content_id).cmp(&(b.peak_bytes, &b.content_id)));
    for item in candidates {
        if item.peak_bytes == 0 {
            return Err(Fault::Invalid);
        }
        let Some(left) = remaining.checked_sub(item.peak_bytes) else {
            break;
        };
        item.proposed = true;
        *remaining = left;
    }
    Ok(())
}

// Select a bounded set of unique backup candidates. The caller sorts by
// canonical content ID. Rounded costs can never understate actual bytes.
fn choose(items: &[CopyEstimate], bytes: u64, protection: bool) -> Result<Vec<usize>> {
    if items.len() > 128 {
        return Err(Fault::Unsupported);
    }
    let values = items
        .iter()
        .map(|item| {
            if !fresh_candidate(item) {
                None
            } else {
                Some((
                    item.peak_bytes,
                    if item.high_priority && protection {
                        129
                    } else {
                        1
                    },
                ))
            }
        })
        .collect::<Vec<_>>();
    fill(&values, bytes)
}

fn fill(values: &[Option<(u64, u32)>], bytes: u64) -> Result<Vec<usize>> {
    if values.len() > 140 {
        return Err(Fault::Unsupported);
    }
    let cap = (bytes / GB).min(4096) as usize;
    let mut dp = vec![(0u32, 0u64, Vec::<usize>::new()); cap + 1];
    for (i, value) in values.iter().enumerate() {
        let Some((peak, points)) = *value else {
            continue;
        };
        let cost = usize::try_from(peak.div_ceil(GB)).map_err(|_| Fault::Invalid)?;
        if cost == 0 {
            return Err(Fault::Invalid);
        }
        for k in (cost..=cap).rev() {
            let (score, used, mut picked) = dp.get(k - cost).ok_or(Fault::Invalid)?.clone();
            let utility = score.checked_add(points).ok_or(Fault::Invalid)?;
            let size = used.checked_add(peak).ok_or(Fault::Invalid)?;
            picked.push(i);
            let best = dp.get_mut(k).ok_or(Fault::Invalid)?;
            if utility > best.0 || (utility == best.0 && (size, &picked) < (best.1, &best.2)) {
                *best = (utility, size, picked);
            }
        }
    }
    Ok(dp.pop().ok_or(Fault::Invalid)?.2)
}
// Charge every file separately at the destination allocation unit. Include
// a directory unit for each traversed directory. Reject unbounded trees.
fn allocated(dir: &Directory, unit: u64, depth: u8, left: &mut usize) -> Result<u64> {
    if depth > 64 || unit == 0 {
        return Err(Fault::Unsupported);
    }
    let mut bytes = unit;
    for (leaf, child) in dir.entries()? {
        *left = left.checked_sub(1).ok_or(Fault::Unsupported)?;
        let cost = if child {
            allocated(&dir.child(&leaf)?, unit, depth + 1, left)?
        } else {
            let file = dir.read(&leaf)?;
            rlq_vault::fsx::Stamp::read(&file)?
                .len
                .checked_next_multiple_of(unit)
                .ok_or(Fault::Invalid)?
        };
        bytes = bytes.checked_add(cost).ok_or(Fault::Invalid)?;
    }
    dir.verify()?;
    Ok(bytes)
}
impl Context {
    pub fn space_plan(&self, size: &str, uses: &str, broad: bool) -> Result<SpacePlan> {
        self.space_plan_for(size, uses, broad, None, None)
    }
    pub fn space_plan_for(
        &self,
        size: &str,
        uses: &str,
        broad: bool,
        to: Option<&str>,
        request: Option<EngineRequest>,
    ) -> Result<SpacePlan> {
        if request.is_some() && self.caller != "cli" {
            return Err(Fault::Invalid);
        }
        self.plan_from_guide(size, uses, broad, to, request, ratings::Guide::load()?)
    }

    pub(super) fn plan_from_guide(
        &self,
        size: &str,
        uses: &str,
        broad: bool,
        to: Option<&str>,
        request: Option<EngineRequest>,
        guide: ratings::Guide,
    ) -> Result<SpacePlan> {
        let capacity_bytes = size
            .strip_suffix("GB")
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|n| (1..=4096).contains(n))
            .ok_or(Fault::Invalid)?
            * GB;
        let uses = guide.goals(uses)?;
        let observed_utc = guide.observed_utc.clone();
        let source = self.open()?;
        let source_generation = source.generation(&self.vault)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let models = self.list()?;
        let catalogue = self.catalogue()?;
        let destination = to
            .map(|path| -> Result<_> {
                let cx = self.other(path)?;
                let dst = cx.open()?;
                if dst.id == source.id || dst.public_key != source.public_key {
                    return Err(Fault::Invalid);
                }
                let registration = catalogue
                    .drives
                    .get(&dst.id.to_string())
                    .ok_or(Fault::UnknownIdentity)?;
                if registration.descriptor.as_deref() != Some(dst.descriptor_digest())
                    || registration.key != dst.public_key
                    || Path::new(&registration.path) != cx.vault
                {
                    return Err(Fault::Changed);
                }
                if dst.root.fat_file_limit()? {
                    return Err(Fault::FatWrite);
                }
                let (unit, free) = dst.root.available()?;
                Ok((dst, unit, free, path))
            })
            .transpose()?;
        let observation = destination
            .as_ref()
            .map(|(dst, _, _, path)| -> Result<_> {
                Ok((
                    dst.generation(&self.other(path)?.vault)?,
                    DiskObservation::read(&source.root, &dst.root)?,
                ))
            })
            .transpose()?;
        let (engine_vault, path) = destination
            .as_ref()
            .map_or((&source, self.vault.as_path()), |(v, _, _, p)| {
                (v, Path::new(p))
            });
        let engine_input = request
            .map(|req| self.engine_budget(path, req))
            .transpose()?;
        let engine_review = engine_input
            .as_ref()
            .map(|input| input.review(engine_vault))
            .transpose()?;
        let shared = match &destination {
            Some((dst, ..)) => shared_backing(&source.root, &dst.root)?,
            None => false,
        };
        let mut recommendations =
            guide.estimates(destination.as_ref().map_or(1, |(_, unit, ..)| *unit))?;
        let protection = self.protection(&models, &catalogue)?;
        let mut copies = vec![];
        let mut costs = std::collections::BTreeMap::new();
        let mut snapshots = vec![];
        let mut protected = BTreeSet::new();
        for group in protection {
            if !group.at_risk {
                protected.insert(group.content_id);
                continue;
            }
            let id = &group.current_models.first().ok_or(Fault::Damage)?.model_id;
            let (v, dir, m, check) = self.scan(id)?;
            if !check.intact() || !m.confirmed || m.content_id != group.content_id {
                return Err(Fault::Damage);
            }
            let (reference, _) = disk::metadata(&v, &dir)?;
            if *reference.pin() != check.pin {
                return Err(Fault::Changed);
            }
            ratings::mark_checked(&mut recommendations, &reference.manifest().data);
            let layout = reference.manifest().layout;
            let index = layout.index_bytes();
            let repair = layout
                .recovery_bytes()
                .checked_add(index.checked_mul(2).ok_or(Fault::Invalid)?)
                .ok_or(Fault::Invalid)?;
            if v.id != source.id || v.root.identity() != source.root.identity() {
                return Err(Fault::Changed);
            }
            let location = m.location.clone();
            let mut target_mode = None;
            let mut allocated_bytes = None;
            let data_bytes = m.total_bytes;
            let unit = destination.as_ref().map_or(1, |(_, unit, ..)| *unit);
            let rounded = allocated(&dir, unit, 0, &mut 100_000)?;
            let history = disk::GenerationCopy::source_summary(&v, &local, &check.pin)?;
            let history_bytes = history.as_ref().map_or(0, |(size, _)| *size);
            let copy_bytes = data_bytes
                .checked_add(history_bytes)
                .ok_or(Fault::Invalid)?;
            let separate_cost = rounded
                .checked_add(index.checked_next_multiple_of(unit).ok_or(Fault::Invalid)?)
                .and_then(|n| n.checked_add(history_bytes.checked_next_multiple_of(unit)?))
                .and_then(|n| n.checked_add(64 << 20))
                .ok_or(Fault::Invalid)?
                .max(reference.copy_peak(unit, history_bytes)?)
                .max(fresh_copy_peak(copy_bytes)?);
            let mut peak = separate_cost;
            let mut peer = None;
            let source_check;
            if let Some((dst, _, _, path)) = &destination {
                allocated_bytes = Some(rounded);
                let backup = self.backup_from((v, dir, m, check), path, &[])?;
                if backup.dst.id != dst.id
                    || backup.dst.root.identity() != dst.root.identity()
                    || backup.dst.descriptor_digest() != dst.descriptor_digest()
                {
                    return Err(Fault::Changed);
                }
                let item = backup.summary(shared)?;
                // Only the named destination can reuse a verified private stage.
                // Keep separate_cost for hypothetical independent drives.
                peak = item.peak_bytes;
                if item.backup.mode == CopyMode::Verified {
                    peer = Some(backup.existing.ok_or(Fault::Changed)?.0);
                }
                source_check = backup.check;
                target_mode = Some(item.backup.mode);
            } else {
                source_check = check;
            }
            snapshots.push((location, source_check, peer, history));
            if group.high_priority {
                costs.insert(group.content_id.clone(), separate_cost);
            }
            copies.push(CopyEstimate {
                content_id: group.content_id,
                high_priority: group.high_priority,
                data_bytes,
                target_mode,
                volume_loss: None,
                allocated_bytes,
                repair_bytes: repair,
                temporary_bytes: index,
                peak_bytes: peak,
                proposed: false,
            });
        }
        copies.sort_by(|a, b| a.content_id.cmp(&b.content_id));
        // The backup pass already checked one source seal per at-risk content
        // ID. Also consider protected source models and the selected target,
        // which can hold unrelated seals absent from the source inventory.
        let source_matches = ratings::Matches::scan(
            &source,
            &local,
            models.iter().filter(|m| protected.contains(&m.content_id)),
            &mut recommendations,
        )?;
        let target_matches = if let Some((dst, _, _, path)) = &destination
            && recommendations.iter().any(|r| !r.present)
        {
            let catalogue = self.other(path)?.list()?;
            Some((
                dst,
                ratings::Matches::scan(dst, &local, catalogue.iter(), &mut recommendations)?,
            ))
        } else {
            None
        };
        for (location, check, peer, history) in snapshots {
            if disk::GenerationCopy::source_summary(&source, &local, &check.pin)? != history {
                return Err(Fault::Changed);
            }
            let (group, leaf) = location.split_once('/').ok_or(Fault::Changed)?;
            check
                .verify_snapshot(&source, &local, &source.models.child(group)?.child(leaf)?)
                .map_err(|_| Fault::Changed)?;
            if let Some(c) = peer {
                let dst = &destination.as_ref().ok_or(Fault::Changed)?.0;
                c.verify_snapshot(dst, &local, &dst.models.child(group)?.child(leaf)?)
                    .map_err(|_| Fault::Changed)?;
                disk::recovery_acceptance(dst, &c.pin)?.ok_or(Fault::Changed)?;
            }
        }
        source_matches.verify(&source, &local)?;
        if let Some((dst, matches)) = target_matches {
            matches.verify(dst, &local)?;
        }
        let (engine_bytes, engine) = engine_review
            .map(|review| review.finish())
            .transpose()?
            .unzip();
        let mut volume = if let Some((dst, unit, free, _)) = destination {
            let (generation, before) = observation.ok_or(Fault::Changed)?;
            let same_volume = source.root.identity().device == dst.root.identity().device;
            let shared = shared || shared_backing(&source.root, &dst.root)?;
            let independence_confirmed =
                !same_volume && !shared && before.confirm(&source.root, &dst.root)?;
            generation.verify().map_err(|_| Fault::Changed)?;
            let key = dst.id.to_string();
            let current = self.raw_catalogue()?;
            let registered = current.drives.get(&key).ok_or(Fault::Changed)?;
            if registered.key != dst.public_key
                || registered.descriptor.as_deref() != Some(dst.descriptor_digest())
                || catalogue
                    .drives
                    .get(&key)
                    .is_none_or(|v| v.path != registered.path)
            {
                return Err(Fault::Changed);
            }
            dst.unchanged()?;
            let (current, remaining) = dst.root.available()?;
            if current != unit {
                return Err(Fault::Changed);
            }
            let available_bytes = free.min(remaining);
            Some(VolumeBudget {
                vault_id: dst.id.to_string(),
                shared_backing_detected: shared,
                same_volume,
                independence_confirmed,
                allocation_unit: unit,
                available_bytes,
                budget_bytes: available_bytes.min(capacity_bytes).saturating_sub(RESERVE),
                proposed_bytes: 0,
            })
        } else {
            None
        };
        source.unchanged()?;
        source_generation.verify().map_err(|_| Fault::Changed)?;
        if Directory::absolute(&self.home)?.identity() != local.identity() {
            return Err(Fault::Changed);
        }
        let reserve_copies = can_reserve(volume.as_ref());
        if let Some(vol) = &volume {
            for row in &mut copies {
                let state = loss(vol, row.target_mode.as_ref().ok_or(Fault::Changed)?);
                if matches!(state, VolumeLoss::EitherVolume) {
                    costs.remove(&row.content_id);
                }
                row.volume_loss = Some(state);
            }
        }
        let extra = costs
            .values()
            .try_fold(0u64, |a, b| a.checked_add(*b).ok_or(Fault::Invalid))?;
        let budget = volume
            .as_ref()
            .map_or(capacity_bytes.saturating_sub(RESERVE), |v| v.budget_bytes);
        let cost = engine_bytes.unwrap_or_default();
        let engine_shortfall_bytes = cost.saturating_sub(budget);
        let budget = budget.saturating_sub(cost);
        let mut remaining = budget;
        if reserve_copies && !broad {
            reserve_priority(&mut copies, &mut remaining)?;
        }
        let (mut new_peak_bytes, uncovered) =
            ratings::select(&mut recommendations, &uses, remaining)?;
        remaining = remaining
            .checked_sub(new_peak_bytes)
            .ok_or(Fault::Invalid)?;
        if reserve_copies {
            for i in choose(&copies, remaining, !broad)? {
                let item = copies.get_mut(i).ok_or(Fault::Invalid)?;
                item.proposed = true;
                remaining = remaining
                    .checked_sub(item.peak_bytes)
                    .ok_or(Fault::Invalid)?;
            }
        }
        // Additional alternatives never double-count the requested uses.
        let values = recommendations
            .iter()
            .map(|row| {
                let score = uses
                    .iter()
                    .filter_map(|g| row.ratings.get(g))
                    .map(|r| u32::from(*r))
                    .sum::<u32>();
                (!row.present && row.covers.is_empty() && score > 0)
                    .then_some((row.peak_bytes, score))
            })
            .collect::<Vec<_>>();
        for i in fill(&values, remaining)? {
            let row = recommendations.get_mut(i).ok_or(Fault::Invalid)?;
            row.additional = true;
            new_peak_bytes = new_peak_bytes
                .checked_add(row.peak_bytes)
                .ok_or(Fault::Invalid)?;
            remaining = remaining
                .checked_sub(row.peak_bytes)
                .ok_or(Fault::Invalid)?;
        }
        if let Some(vol) = &mut volume {
            vol.proposed_bytes = budget - remaining - new_peak_bytes;
        }
        Ok(SpacePlan {
            observed_utc,
            recommendations,
            new_peak_bytes,
            uncovered,
            volume,
            capacity_bytes,
            reserve_bytes: RESERVE,
            uses,
            copies,
            extra_device_bytes: if extra == 0 {
                0
            } else {
                extra.checked_add(RESERVE).ok_or(Fault::Invalid)?
            },
            refresh_required: true,
            engine_bytes,
            engine,
            engine_shortfall_bytes,
            destination_verified: false,
        })
    }
}
#[test]
fn protection_and_rounding() -> Result<()> {
    let item = |size, high| CopyEstimate {
        target_mode: None,
        volume_loss: None,
        allocated_bytes: None,
        content_id: String::new(),
        high_priority: high,
        data_bytes: size,
        repair_bytes: 0,
        temporary_bytes: 0,
        peak_bytes: size,
        proposed: false,
    };
    let mut small = [
        item(25, true),
        item(31, true),
        item(25, true),
        item(1, false),
        item(25, true),
    ];
    for (row, id) in small.iter_mut().zip(["c", "d", "a", "e", "b"]) {
        row.content_id = id.into();
    }
    let mut remaining = 50;
    reserve_priority(&mut small, &mut remaining)?;
    assert_eq!(remaining, 0);
    assert_eq!(small.map(|r| r.proposed), [false, false, true, false, true]);
    let rows = [item(GB + 1, true), item(1, false), item(1, false)];
    assert_eq!(choose(&rows, 2 * GB, true)?, vec![0]);
    assert_eq!(choose(&rows, 2 * GB, false)?, vec![1, 2]);
    assert_eq!(choose(&rows, GB, true)?, vec![1]);
    let mut existing = item(0, true);
    existing.target_mode = Some(CopyMode::Verified);
    let mut damaged = item(1, true);
    damaged.target_mode = Some(CopyMode::Repair);
    let mut new = item(GB, false);
    new.target_mode = Some(CopyMode::Create);
    assert_eq!(choose(&[existing, damaged, new], GB, true)?, vec![2]);
    let guide = ratings::Guide::load()?;
    assert_eq!(guide.goals("code,coding,write")?, ["coding", "writing"]);
    assert!(guide.goals("shell").is_err());
    Ok(())
}

#[test]
fn separate_storage_is_required_for_selected_backup_capacity() {
    let mut v = VolumeBudget {
        vault_id: String::new(),
        same_volume: false,
        shared_backing_detected: false,
        independence_confirmed: false,
        allocation_unit: 4096,
        available_bytes: 8 * GB,
        budget_bytes: 5 * GB,
        proposed_bytes: 0,
    };
    assert!(can_reserve(None));
    assert!(!can_reserve(Some(&v)));
    assert!(matches!(
        loss(&v, &CopyMode::Verified),
        VolumeLoss::UnknownBacking
    ));
    v.independence_confirmed = true;
    assert!(can_reserve(Some(&v)));
    assert!(matches!(
        loss(&v, &CopyMode::Verified),
        VolumeLoss::EitherVolume
    ));
    for mode in [CopyMode::Create, CopyMode::Repair, CopyMode::Reconcile] {
        assert!(matches!(loss(&v, &mode), VolumeLoss::SourceOnly));
    }
    v.shared_backing_detected = true;
    assert!(!can_reserve(Some(&v)));
    assert!(matches!(
        loss(&v, &CopyMode::Verified),
        VolumeLoss::SharedBacking
    ));
    v.same_volume = true;
    assert!(!can_reserve(Some(&v)));
    assert!(matches!(
        loss(&v, &CopyMode::Verified),
        VolumeLoss::SharedVolume
    ));
}
