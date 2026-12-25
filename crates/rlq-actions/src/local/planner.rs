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
impl Context {
    pub fn space_plan(&self, size: &str, uses: &str, broad: bool) -> Result<SpacePlan> {
        let capacity_bytes = size
            .strip_suffix("GB")
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|n| (1..=4096).contains(n))
            .ok_or(Fault::Invalid)?
            * GB;
        let uses = goals(uses)?;
        let models = self.list()?;
        let protection = self.protection(&models, &self.catalogue()?)?;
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
            let peak = m
                .total_bytes
                .checked_add(repair)
                .and_then(|n| n.checked_add(index))
                .ok_or(Fault::Invalid)?;
            if group.high_priority {
                extra = extra.checked_add(peak).ok_or(Fault::Invalid)?
            }
            copies.push(CopyEstimate {
                content_id: group.content_id,
                high_priority: group.high_priority,
                data_bytes: m.total_bytes,
                repair_bytes: repair,
                temporary_bytes: index,
                peak_bytes: peak,
                proposed: false,
            });
        }
        copies.sort_by(|a, b| a.content_id.cmp(&b.content_id));
        for i in choose(&copies, capacity_bytes.saturating_sub(RESERVE), !broad)? {
            copies.get_mut(i).ok_or(Fault::Invalid)?.proposed = true;
        }
        Ok(SpacePlan {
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
    assert_eq!(goals("code,coding,write")?, ["coding", "writing"]);
    assert!(goals("shell").is_err());
    Ok(())
}
