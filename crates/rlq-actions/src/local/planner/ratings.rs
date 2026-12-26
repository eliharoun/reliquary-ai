//! Embedded editorial estimates are read-only. Only a new source plan can
//! check current access, observed hashes, costs and approval.
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Guide {
    format: u32,
    pub observed_utc: String,
    uses: BTreeMap<String, Vec<String>>,
    models: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    repo: String,
    revision: String,
    licence: String,
    reason: String,
    ratings: BTreeMap<String, u8>,
    files: Vec<RemoteItem>,
}

impl Guide {
    pub fn load() -> Result<Self> {
        let guide: Self = toml::from_str(include_str!("../../../../../data/models.toml"))
            .map_err(|_| Fault::Invalid)?;
        let mut names = BTreeSet::new();
        if guide.format != 1
            || guide.observed_utc.parse::<jiff::civil::Date>().is_err()
            || !(1..=12).contains(&guide.models.len())
            || guide.uses.len() != 5
            || guide.uses.iter().any(|(use_name, aliases)| {
                std::iter::once(use_name).chain(aliases).any(|s| {
                    s.is_empty()
                        || !s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                        || !names.insert(s)
                })
            })
        {
            return Err(Fault::Invalid);
        }
        Ok(guide)
    }

    pub fn goals(&self, input: &str) -> Result<Vec<String>> {
        let mut goals = BTreeSet::new();
        for term in input.split(',') {
            let term = term.trim().to_ascii_lowercase();
            let (name, _) = self
                .uses
                .iter()
                .find(|(key, aliases)| **key == term || aliases.contains(&term))
                .ok_or(Fault::Invalid)?;
            goals.insert(name.clone());
        }
        Ok(goals.into_iter().collect())
    }

    pub fn estimates(self, unit: u64) -> Result<Vec<Recommendation>> {
        let mut rows = Vec::new();
        let mut ids = BTreeSet::new();
        for e in self.models {
            super::super::wishes::validate(&e.repo)?;
            if !ids.insert(e.repo.to_ascii_lowercase())
                || !hex(&e.revision, 40)
                || !matches!(
                    e.reason.as_str(),
                    "coding" | "multilingual" | "general" | "vision"
                )
                || e.ratings.is_empty()
                || e.ratings
                    .iter()
                    .any(|(name, r)| !self.uses.contains_key(name) || !(1..=5).contains(r))
                || !(1..=128).contains(&e.files.len())
                || !rlq_vault::paths::distinct(e.files.iter().map(|f| f.path.as_str()))
            {
                return Err(Fault::Invalid);
            }
            let mut sizes = Vec::new();
            let (mut weights, mut projector, mut data) = (0u64, 0u64, 0u64);
            for f in &e.files {
                let role = rlq_model::role(&f.path, None);
                if f.size == 0
                    || !rlq_vault::paths::valid(&f.path)
                    || role.label() != f.role
                    || !match f.algorithm.as_str() {
                        "sha256" => hex(&f.hash, 64),
                        "git-blob-sha1" => {
                            hex(&f.hash, 40)
                                && matches!(role, rlq_model::Role::Card | rlq_model::Role::Licence)
                        }
                        _ => false,
                    }
                {
                    return Err(Fault::Invalid);
                }
                data = data.checked_add(f.size).ok_or(Fault::Invalid)?;
                sizes.push(f.size);
                match role {
                    rlq_model::Role::Weights => weights += f.size,
                    rlq_model::Role::Projector => projector += f.size,
                    _ => (),
                }
            }
            if weights == 0 || e.ratings.contains_key("vision") != (projector > 0) {
                return Err(Fault::Invalid);
            }
            let (parity, indices) = disk::protection(&sizes)?;
            let repair_bytes = parity.checked_add(indices).ok_or(Fault::Invalid)?;
            let memory_floor_bytes = (weights + projector)
                .checked_add(weights.div_ceil(5))
                .ok_or(Fault::Invalid)?;
            let peak = super::super::pack::transfer_peak(data, data, e.files.len())?;
            // Bound allocation slack for the staged copies, retry and indices.
            let slack = unit
                .checked_sub(1)
                .and_then(|n| n.checked_mul(4 * e.files.len() as u64 + 4))
                .ok_or(Fault::Invalid)?;
            let peak_bytes = peak.checked_add(slack).ok_or(Fault::Invalid)?;
            rows.push(Recommendation {
                repo: e.repo,
                revision: e.revision,
                licence: e.licence,
                reason: e.reason,
                files: e.files,
                ratings: e.ratings,
                covers: Vec::new(),
                additional: false,
                present: false,
                data_bytes: data,
                repair_bytes,
                memory_floor_bytes,
                peak_bytes,
            });
        }
        rows.sort_by(|a, b| a.repo.cmp(&b.repo));
        Ok(rows)
    }
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn mark_checked(rows: &mut [Recommendation], doc: &serde_json::Value) {
    let Some(files) = doc.get("files").and_then(|v| v.as_array()) else {
        return;
    };
    for r in rows {
        // Match verified model inputs as a set within one seal. This conveys
        // neither a runtime capability nor an independent second copy.
        if r.files
            .iter()
            .filter(|f| matches!(f.role.as_str(), "weights" | "projector"))
            .all(|f| {
                files.iter().any(|item| {
                    item.get("sha256").and_then(|v| v.as_str()) == Some(f.hash.as_str())
                        && item.get("size").and_then(|v| v.as_u64()) == Some(f.size)
                })
            })
        {
            r.present = true;
        }
    }
}

// At most 4096 subsets. Maximise covered uses, then total editorial score,
// then prefer lower exact cost and canonical repository order.
pub(super) fn select(
    rows: &mut [Recommendation],
    goals: &[String],
    budget: u64,
) -> Result<(u64, Vec<String>)> {
    if rows.len() > 12 {
        return Err(Fault::Invalid);
    }
    let mut best = None;
    for mask in 0..(1usize << rows.len()) {
        let mut picks = Vec::new();
        let mut cost = 0u64;
        for (i, r) in rows.iter().enumerate() {
            if mask & (1 << i) != 0 {
                picks.push(i);
                if !r.present {
                    cost = cost.checked_add(r.peak_bytes).ok_or(Fault::Invalid)?;
                }
            }
        }
        if cost > budget {
            continue;
        }
        let mut hits = Vec::new();
        let mut score = 0u32;
        for goal in goals {
            if let Some((rating, _, std::cmp::Reverse(i))) = picks
                .iter()
                .filter_map(|&i| {
                    let r = rows.get(i)?;
                    Some((*r.ratings.get(goal)?, r.present, std::cmp::Reverse(i)))
                })
                .max()
            {
                hits.push((i, goal.clone()));
                score += u32::from(rating);
            }
        }
        if picks.iter().any(|i| !hits.iter().any(|(j, _)| i == j)) {
            continue;
        }
        let rank = (hits.len(), score, std::cmp::Reverse((cost, picks)));
        if best.as_ref().is_none_or(|(old, _)| rank > *old) {
            best = Some((rank, hits));
        }
    }
    let ((_, _, std::cmp::Reverse((cost, _))), hits) = best.ok_or(Fault::Invalid)?;
    let mut missing = goals.to_vec();
    for (i, goal) in hits {
        missing.retain(|g| *g != goal);
        rows.get_mut(i).ok_or(Fault::Invalid)?.covers.push(goal);
    }
    Ok((cost, missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_vision_requires_both_inputs_in_one_seal() -> Result<()> {
        let mut rows = Guide::load()?.estimates(1)?;
        let vision = rows
            .iter()
            .find(|r| r.ratings.contains_key("vision"))
            .ok_or(Fault::Invalid)?;
        let files = vision
            .files
            .iter()
            .filter(|f| f.algorithm == "sha256")
            .map(|f| serde_json::json!({"size":f.size,"sha256":f.hash}))
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        for f in &files {
            mark_checked(&mut rows, &serde_json::json!({"files":[f]}));
        }
        assert!(rows.iter().all(|r| !r.present));
        mark_checked(&mut rows, &serde_json::json!({"files":files}));
        assert_eq!(select(&mut rows, &["vision".into()], 0)?, (0, vec![]));
        assert_eq!(
            rows.iter()
                .filter(|r| r.present && !r.covers.is_empty())
                .count(),
            1
        );
        Ok(())
    }
    #[test]
    fn coverage_before_rating_and_conservative_fill() -> Result<()> {
        let mut rows = Guide::load()?.estimates(1)?;
        let uses = ["coding".into(), "translation".into()];
        let (cost, missing) = select(&mut rows, &uses, 6 * GB)?;
        assert_eq!(cost, 5191232748);
        assert!(missing.is_empty());
        assert_eq!(rows.iter().filter(|r| !r.covers.is_empty()).count(), 1);
        let costs = [Some((GB + 1, 5)), Some((GB, 4)), Some((GB, 4))];
        assert_eq!(super::super::fill(&costs, 2 * GB)?, [1, 2]);
        assert_eq!(super::super::fill(&costs, GB)?, [1]);
        Ok(())
    }
}
