use super::*;
use std::collections::BTreeSet;
const GB: u64 = 1_000_000_000;
const RESERVE: u64 = 2 << 30;
const USES: [(&str, &[&str]); 5] = [
    ("coding", &["code", "programming"]),
    ("writing", &["write"]),
    ("vision", &["images"]),
    ("translation", &["translate"]),
    ("small-laptop", &["laptop"]),
];
fn goals(input: &str) -> Result<Vec<String>> {
    let mut goals = BTreeSet::new();
    for term in input.split(',') {
        let t = term.trim().to_ascii_lowercase();
        goals.insert(
            USES.iter()
                .find(|(key, aliases)| *key == t || aliases.contains(&t.as_str()))
                .ok_or(Fault::Invalid)?
                .0
                .to_owned(),
        );
    }
    Ok(goals.into_iter().collect())
}

// Select a bounded set of unique backup candidates. The caller sorts by
// canonical content ID. Rounded costs can never understate actual bytes.
fn choose(items: &[CopyEstimate], bytes: u64, protection: bool) -> Result<Vec<usize>> {
    if items.len() > 128 {
        return Err(Fault::Unsupported);
    }
    let cap = (bytes / GB).min(4096) as usize;
    let mut dp = vec![(0u32, 0u64, Vec::<usize>::new()); cap + 1];
    for (i, item) in items.iter().enumerate() {
        if item
            .target_mode
            .as_ref()
            .is_some_and(|mode| *mode != CopyMode::Create)
        {
            continue;
        }
        let cost = usize::try_from(item.peak_bytes.div_ceil(GB)).map_err(|_| Fault::Invalid)?;
        if cost == 0 {
            return Err(Fault::Invalid);
        }
        for k in (cost..=cap).rev() {
            let (score, used, mut picked) = dp.get(k - cost).ok_or(Fault::Invalid)?.clone();
            let utility = score
                + if item.high_priority && protection {
                    129
                } else {
                    1
                };
            let size = used.checked_add(item.peak_bytes).ok_or(Fault::Invalid)?;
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
        self.space_plan_for(size, uses, broad, None)
    }
    pub fn space_plan_for(
        &self,
        size: &str,
        uses: &str,
        broad: bool,
        to: Option<&str>,
    ) -> Result<SpacePlan> {
        let capacity_bytes = size
            .strip_suffix("GB")
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|n| (1..=4096).contains(n))
            .ok_or(Fault::Invalid)?
            * GB;
        let uses = goals(uses)?;
        let models = self.list()?;
        let catalogue = self.catalogue()?;
        let source = self.open()?;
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
                let (unit, free) = dst.root.available()?;
                Ok((dst, unit, free, path))
            })
            .transpose()?;
        let shared = match &destination {
            Some((dst, ..)) => shared_backing(&source.root, &dst.root)?,
            None => false,
        };
        let protection = self.protection(&models, &catalogue)?;
        let mut copies = vec![];
        let mut extra = 0u64;
        for group in protection {
            if !group.at_risk {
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
            let layout = reference.manifest().layout;
            let index = layout.index_bytes();
            let repair = layout
                .recovery_bytes()
                .checked_add(index.checked_mul(2).ok_or(Fault::Invalid)?)
                .ok_or(Fault::Invalid)?;
            let mut peak = m
                .total_bytes
                .checked_add(repair)
                .and_then(|n| n.checked_add(index))
                .ok_or(Fault::Invalid)?;
            if v.id != source.id || v.root.identity() != source.root.identity() {
                return Err(Fault::Changed);
            }
            let mut volume_loss = None;
            let mut target_mode = None;
            let mut allocated_bytes = None;
            let data_bytes = m.total_bytes;
            let mut separate_cost = peak;
            if let Some((dst, unit, _, path)) = &destination {
                let rounded = allocated(&dir, *unit, 0, &mut 100_000)?;
                allocated_bytes = Some(rounded);
                separate_cost = rounded
                    .checked_add(
                        index
                            .checked_next_multiple_of(*unit)
                            .ok_or(Fault::Invalid)?,
                    )
                    .and_then(|n| n.checked_add(64 << 20))
                    .ok_or(Fault::Invalid)?;
                let backup = self.backup_from((v, dir, m, check), path, &[])?;
                if backup.dst.id != dst.id
                    || backup.dst.root.identity() != dst.root.identity()
                    || backup.dst.descriptor_digest() != dst.descriptor_digest()
                {
                    return Err(Fault::Changed);
                }
                let item = backup.summary(shared)?;
                peak = if item.backup.mode == CopyMode::Create {
                    separate_cost.max(item.peak_bytes)
                } else {
                    item.peak_bytes
                };
                volume_loss = Some(if item.backup.same_volume {
                    VolumeLoss::SharedVolume
                } else if shared {
                    VolumeLoss::SharedBacking
                } else if item.backup.mode == CopyMode::Verified {
                    VolumeLoss::EitherVolume
                } else {
                    VolumeLoss::SourceOnly
                });
                target_mode = Some(item.backup.mode);
            }
            if group.high_priority {
                extra = extra.checked_add(separate_cost).ok_or(Fault::Invalid)?;
            }
            copies.push(CopyEstimate {
                content_id: group.content_id,
                high_priority: group.high_priority,
                data_bytes,
                target_mode,
                volume_loss,
                allocated_bytes,
                repair_bytes: repair,
                temporary_bytes: index,
                peak_bytes: peak,
                proposed: false,
            });
        }
        copies.sort_by(|a, b| a.content_id.cmp(&b.content_id));
        let mut volume = if let Some((dst, unit, free, _)) = destination {
            dst.unchanged()?;
            let (current, remaining) = dst.root.available()?;
            if current != unit {
                return Err(Fault::Changed);
            }
            let available_bytes = free.min(remaining);
            Some(VolumeBudget {
                vault_id: dst.id.to_string(),
                shared_backing_detected: shared,
                same_volume: source.root.identity().device == dst.root.identity().device,
                allocation_unit: unit,
                available_bytes,
                budget_bytes: available_bytes.min(capacity_bytes).saturating_sub(RESERVE),
                proposed_bytes: 0,
            })
        } else {
            None
        };
        source.unchanged()?;
        let budget = volume
            .as_ref()
            .map_or(capacity_bytes.saturating_sub(RESERVE), |v| v.budget_bytes);
        if !shared {
            for i in choose(&copies, budget, !broad)? {
                let item = copies.get_mut(i).ok_or(Fault::Invalid)?;
                item.proposed = true;
                if let Some(vol) = &mut volume {
                    vol.proposed_bytes = vol
                        .proposed_bytes
                        .checked_add(item.peak_bytes)
                        .filter(|n| *n <= budget)
                        .ok_or(Fault::Invalid)?;
                }
            }
        }
        Ok(SpacePlan {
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
            engine_bytes: None,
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
    assert_eq!(goals("code,coding,write")?, ["coding", "writing"]);
    assert!(goals("shell").is_err());
    Ok(())
}
