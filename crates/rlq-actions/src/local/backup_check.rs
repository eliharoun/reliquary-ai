//! Read-only comparison restricted to explicitly selected registered vaults.
use super::*;
use BackupState::*;
use rlq_vault::{fsx::DiskObservation, layout::Generation};
use std::collections::{BTreeMap, BTreeSet};

struct Side {
    vault: Vault,
    generation: Generation,
}

impl Side {
    fn open(cx: &Context) -> Result<Self> {
        let vault = cx.open()?;
        let generation = vault.generation(&cx.vault)?;
        Ok(Self { vault, generation })
    }

    fn inspect(&self, local: &Directory, m: &Model) -> std::result::Result<Check, BackupState> {
        let (group, leaf) = m.location.split_once('/').ok_or(Unconfirmed)?;
        let dir = self
            .vault
            .models
            .child(group)
            .and_then(|d| d.child(leaf))
            .map_err(|e| match e.0 {
                ErrorKind::NotFound => Missing,
                _ => Unavailable,
            })?;
        let id = records::id(&m.id).map_err(|_| Unconfirmed)?;
        let pin = local
            .pin(self.vault.id, id)
            .map_err(|_| Unconfirmed)?
            .ok_or(Unconfirmed)?;
        if pin.content != m.content_id || pin.model != id || pin.vault != self.vault.id {
            return Err(Unconfirmed);
        }
        disk::inspect_reuse(&self.vault, local, &dir, &pin, &|| false).map_err(|e| match e.0 {
            ErrorKind::InvalidData | ErrorKind::NotFound => Damaged,
            _ => Unavailable,
        })
    }
    fn state(
        &self,
        local: &Directory,
        m: &Model,
        check: &std::result::Result<Check, BackupState>,
    ) -> BackupState {
        let check = match check {
            Ok(c) => c,
            Err(reason) => return *reason,
        };
        let Some((group, leaf)) = m.location.split_once('/') else {
            return Unconfirmed;
        };
        if self
            .vault
            .models
            .child(group)
            .and_then(|d| d.child(leaf))
            .and_then(|dir| check.verify_snapshot(&self.vault, local, &dir))
            .is_ok()
        {
            Verified
        } else {
            Unavailable
        }
    }
}

type Peer = std::result::Result<Side, BackupState>;

fn open_peer(cx: &Context, target: &str, registered: &Remembered, source: &Side) -> Peer {
    let other = cx.other(&registered.path).map_err(|_| Unavailable)?;
    let root = optional(Directory::absolute(&other.vault))
        .map_err(|_| Unavailable)?
        .ok_or(Offline)?;
    let side = Side::open(&other).map_err(|_| Unconfirmed)?;
    if side.vault.id.to_string() != target
        || registered.key != side.vault.public_key
        || registered.descriptor.as_deref() != Some(side.vault.descriptor_digest())
        || side.vault.root.identity() != root.identity()
        || root.identity() == source.vault.root.identity()
    {
        return Err(Unconfirmed);
    }
    Ok(side)
}

type Edges = BTreeSet<(usize, usize)>;

// At most nine vaults. Count the largest fully evidenced subset. Two drives
// separate from the source can still be partitions of the same backup disk.
fn independent(verified: &BTreeSet<usize>, separate: &Edges) -> usize {
    fn search(rest: &[usize], chosen: &mut Vec<usize>, edges: &Edges) -> usize {
        let Some((&id, tail)) = rest.split_first() else {
            return chosen.len();
        };
        let without = search(tail, chosen, edges);
        if chosen.iter().any(|&i| !edges.contains(&(i, id))) {
            return without;
        }
        chosen.push(id);
        let with = search(tail, chosen, edges);
        chosen.pop();
        without.max(with)
    }
    search(
        &verified.iter().copied().collect::<Vec<_>>(),
        &mut Vec::new(),
        separate,
    )
}

#[test]
fn counts_require_pairwise_independence() {
    let all = BTreeSet::from([0, 1, 2, 3]);
    let mut edges = Edges::from([(0, 1), (0, 2), (0, 3)]);
    assert_eq!(independent(&all, &edges), 2);
    edges.extend([(1, 2), (2, 3)]);
    assert_eq!(independent(&all, &edges), 3);
    assert_eq!(independent(&BTreeSet::from([1, 3]), &edges), 1);
    assert_eq!(independent(&BTreeSet::new(), &edges), 0);
    edges.insert((1, 3));
    assert_eq!(independent(&all, &edges), 4);
    edges.retain(|&(a, _)| a != 0);
    assert_eq!(independent(&all, &edges), 3);
}

impl Context {
    pub fn verify_backup(&self, selector: Option<&str>, target: &str) -> Result<BackupReport> {
        self.verify_backups(selector, &[target.to_owned()])
    }

    pub fn verify_backups(
        &self,
        selector: Option<&str>,
        targets: &[String],
    ) -> Result<BackupReport> {
        if !matches!(self.caller.as_str(), "cli" | "desktop") || !(1..=8).contains(&targets.len()) {
            return Err(Fault::Invalid);
        }
        let source = Side::open(self)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let catalogue = self.raw_catalogue()?;
        let mut ids = BTreeSet::from([source.vault.id]);
        for target in targets {
            if !ids.insert(records::id(target).map_err(|_| Fault::Invalid)?) {
                return Err(Fault::Invalid);
            }
            if !catalogue.drives.contains_key(target) {
                return Err(Fault::Missing);
            }
        }
        let mut models = self.list()?;
        if let Some(name) = selector {
            let id = select_model(&models, name)?;
            models.retain(|m| m.id == id);
        }
        if models.is_empty() {
            return Err(Fault::Missing);
        }
        let mut peers = Vec::new();
        for target in targets {
            let registered = catalogue.drives.get(target).ok_or(Fault::Missing)?;
            peers.push(open_peer(self, target, registered, &source));
        }
        let sides = std::iter::once(Some(&source))
            .chain(peers.iter().map(|p| p.as_ref().ok()))
            .enumerate()
            .filter_map(|(i, s)| s.map(|side| (i, side)))
            .collect::<Vec<_>>();
        let mut observations = Vec::new();
        for &(i, a) in &sides {
            for &(j, b) in &sides {
                if i < j {
                    let x = &a.vault.root;
                    let y = &b.vault.root;
                    observations.push((i, j, x, y, DiskObservation::read(x, y)?));
                }
            }
        }
        // Keep the snapshots until all selected payloads have been inspected.
        let originals = models
            .iter()
            .map(|m| source.inspect(&local, m))
            .collect::<Vec<_>>();
        let copies = peers
            .iter()
            .map(|peer| {
                models
                    .iter()
                    .map(|m| match peer {
                        Ok(p) => p.inspect(&local, m),
                        Err(reason) => Err(*reason),
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut separate = Edges::new();
        let mut shared = Edges::new();
        for (i, j, x, y, before) in observations {
            if shared_backing(x, y)? {
                shared.insert((i, j));
            } else if x.identity().device != y.identity().device && before.confirm(x, y)? {
                separate.insert((i, j));
            }
        }
        let mut groups = BTreeMap::<String, (Vec<String>, BTreeSet<usize>)>::new();
        let states = models
            .iter()
            .zip(&originals)
            .map(|(m, check)| {
                let status = source.state(&local, m, check);
                let (ids, group) = groups.entry(m.content_id.clone()).or_default();
                ids.push(m.id.clone());
                if status == Verified {
                    group.insert(0);
                }
                status
            })
            .collect::<Vec<_>>();
        let mut reports = Vec::new();
        for (i, ((target, peer), checks)) in targets.iter().zip(&peers).zip(&copies).enumerate() {
            let index = i + 1;
            let mut backup_checks = Vec::new();
            for ((m, &original), check) in models.iter().zip(&states).zip(checks) {
                let backup = match (peer, check) {
                    (_, Err(reason)) | (Err(reason), _) => *reason,
                    (Ok(p), Ok(b)) => {
                        if !matches!(disk::recovery_acceptance(&p.vault, &b.pin), Ok(Some(_)))
                            || !local.pin(source.vault.id, b.pin.model)?.is_some_and(|pin| {
                                pin.record == b.pin.record
                                    && pin.fingerprint == b.pin.fingerprint
                                    && pin.content == m.content_id
                            })
                        {
                            Unconfirmed
                        } else {
                            p.state(&local, m, check)
                        }
                    }
                };
                if backup == Verified {
                    groups
                        .get_mut(&m.content_id)
                        .ok_or(Fault::Changed)?
                        .1
                        .insert(index);
                }
                backup_checks.push(BackupRow {
                    model_id: m.id.clone(),
                    source: original,
                    backup,
                });
            }
            reports.push(BackupPeer {
                backup_vault: target.clone(),
                same_volume: peer.as_ref().is_ok_and(|p| {
                    p.vault.root.identity().device == source.vault.root.identity().device
                }),
                shared_backing_detected: shared.contains(&(0, index)),
                independence_confirmed: separate.contains(&(0, index)),
                backup_checks,
            });
        }
        let copy_counts = groups
            .into_iter()
            .map(|(content_id, (model_ids, verified))| {
                let independent_copies = independent(&verified, &separate);
                let copy_goal = catalogue.goals.get(&content_id).copied();
                CopyCount {
                    model_ids,
                    goal_shortfall: copy_goal
                        .map(|goal| goal.saturating_sub(independent_copies as u32)),
                    copy_goal,
                    content_id,
                    verified_vaults: verified.len(),
                    independent_copies,
                    at_risk: independent_copies <= 1,
                }
            })
            .collect();
        for (_, side) in sides {
            side.generation.verify().map_err(|_| Fault::Changed)?;
        }
        if Directory::absolute(&self.home)?.identity() != local.identity()
            || digest(&self.raw_catalogue()?)? != digest(&catalogue)?
        {
            return Err(Fault::Changed);
        }
        let mut reports = reports.into_iter();
        Ok(BackupReport {
            source_vault: source.vault.id.to_string(),
            primary: reports.next().ok_or(Fault::Invalid)?,
            additional_backups: reports.collect(),
            copy_counts,
        })
    }
}
