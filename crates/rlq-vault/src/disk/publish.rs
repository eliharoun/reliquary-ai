//! Private publication evidence. Journal strings never select a path or pin.
use super::*;
use crate::layout::{Location, Transaction};

pub(super) struct Target<'a> {
    pub vault: &'a Vault,
    pub local: &'a Directory,
    pub tx: &'a Transaction<'a>,
    pub action: &'static str,
    pub leaf: &'a str,
    pub slot: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prepared {
    slot: String,
    pub(super) job: Uuid,
    inode: u64,
    parent: u64,
    pub pin: Pin,
}

pub(super) fn slot(v: &Vault, identity: impl serde::Serialize) -> Result<String> {
    let root = v.root.identity();
    let data = serde_json::to_vec(&(
        v.id,
        v.descriptor_digest(),
        root.device,
        root.inode,
        identity,
    ))
    .map_err(|_| BAD)?;
    Ok(format!("{}.pending", records::digest(&data)))
}

pub(super) struct Work {
    pub job: Uuid,
    pub stage: Directory,
    pub verified: Resume,
}

#[derive(Default, serde::Serialize)]
pub(super) struct Resume {
    pub complete: BTreeMap<String, Stamp>,
    pub prefixes: BTreeMap<String, Stamp>,
    pub sparse: BTreeMap<String, Sparse>,
}

#[derive(serde::Serialize)]
pub(super) struct Sparse {
    pub stamp: Stamp,
    // For a block containing a hole, record how many initial bytes matched.
    pub gaps: BTreeMap<u64, usize>,
}

fn matches_prefix(
    mut staged: File,
    stamp: Stamp,
    mut source: File,
    verify: &dyn Fn() -> Result<()>,
) -> Result<bool> {
    let source_stamp = Stamp::read(&source)?;
    ensure(Stamp::read(&staged)? == stamp && source_stamp.len >= stamp.len)?;
    let mut left = stamp.len;
    let mut a = [0; 65536];
    let mut b = [0; 65536];
    while left > 0 {
        if (stamp.len - left).is_multiple_of(8 << 20) {
            verify()?;
        }
        let n = left.min(a.len() as u64) as usize;
        let x = a.get_mut(..n).ok_or(BAD)?;
        let y = b.get_mut(..n).ok_or(BAD)?;
        staged.read_exact(x)?;
        source.read_exact(y)?;
        if x != y {
            return Ok(false);
        }
        left -= n as u64;
    }
    ensure(Stamp::read(&staged)? == stamp && Stamp::read(&source)? == source_stamp)?;
    Ok(true)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkRecord {
    action: String,
    root: u64,
    device: u64,
    slot: String,
    job: Uuid,
    inode: Option<u64>,
}

/// Local hint only. It cannot select a URL, a credential, or checkpoint
/// bytes. The action holds the host lock through the approved attempt.
pub struct DownloadHint<'a> {
    local: &'a Directory,
    key: String,
    data: Vec<u8>,
}
impl<'a> DownloadHint<'a> {
    /// A cancelled review can precede staging. Bind its optional picker to
    /// the exact slot state without granting access to any transfer bytes.
    pub fn observation(
        vault: &Vault,
        local: &Directory,
        selection: &str,
    ) -> Result<Option<String>> {
        vault.unchanged()?;
        local.controlled()?;
        let slot = slot(vault, ("download", selection))?;
        let key = format!("work-{}-{slot}", vault.id);
        let Some(file) = maybe(local.read(&key))? else {
            return Ok(None);
        };
        let stamp = Stamp::read(&file)?;
        let data = crate::proof::read_bounded(&file, stamp, 4096)?;
        ensure(Stamp::read(&local.read(&key)?)? == stamp)?;
        let bytes = serde_json::to_vec(&(stamp, records::digest(&data))).map_err(|_| BAD)?;
        Ok(Some(records::digest(&bytes)))
    }

    pub fn begin(vault: &Vault, local: &'a Directory, job: Uuid, selection: &str) -> Result<Self> {
        vault.unchanged()?;
        local.controlled()?;
        ensure(records::id(&job.to_string()).is_ok())?;
        let slot = slot(vault, ("download", selection))?;
        let key = format!("work-{}-{slot}", vault.id);
        let data = serde_json::to_vec(&WorkRecord {
            action: "download".into(),
            root: vault.root.identity().inode,
            device: vault.root.identity().device,
            slot,
            job,
            inode: None,
        })
        .map_err(|_| BAD)?;
        local.publication(&key, &data)?;
        Ok(Self { local, key, data })
    }

    pub fn complete(self) -> Result<()> {
        ensure(limited(self.local, &self.key, 4096)?.as_ref() == Some(&self.data))?;
        self.local.publication(&self.key, b"done")
    }
}

/// Hints are private metadata only. A new approved operation must rederive
/// its slot and authenticate the actual bytes before any reuse.
pub fn unfinished(vault: &Vault, local: Option<&Directory>) -> Result<Vec<(Uuid, String)>> {
    vault.unchanged()?;
    let mut jobs = BTreeMap::new();
    let mut registered = BTreeMap::new();
    if let Some(local) = local {
        local.controlled()?;
        let prefix = format!("work-{}-", vault.id);
        let discard = format!("discard-{}-", vault.id);
        for (file, is_dir) in local.entries()? {
            if let Some(job) = file
                .strip_prefix(&discard)
                .and_then(|s| s.strip_suffix(".pending"))
            {
                ensure(!is_dir)?;
                if limited(local, &file, 4096)?.ok_or(BAD)? != b"done" {
                    ensure(
                        jobs.insert(records::id(job).map_err(|_| BAD)?, "staging".into())
                            .is_none(),
                    )?;
                }
                continue;
            }
            if !file.starts_with(&prefix) || !file.ends_with(".pending") {
                continue;
            }
            ensure(!is_dir)?;
            let bytes = limited(local, &file, 4096)?.ok_or(BAD)?;
            if bytes == b"done" {
                continue;
            }
            let item: WorkRecord = serde_json::from_value(records::parse(&bytes).map_err(|_| BAD)?)
                .map_err(|_| BAD)?;
            ensure(
                file == format!("{prefix}{}", item.slot)
                    && records::id(&item.job.to_string()).is_ok()
                    && (matches!(item.action.as_str(), "save" | "copy")
                        || (item.action == "download" && item.inode.is_none())),
            )?;
            if item.root == vault.root.identity().inode
                && item.device == vault.root.identity().device
            {
                if let Some(inode) = item.inode {
                    registered.insert(item.job, inode);
                }
                ensure(jobs.insert(item.job, item.action).is_none())?;
            }
        }
    }
    // Crashes before work registration and abandoned retries leave UUID
    // directories. A name alone never authorises opening or reusing them.
    // Transfer caches have separate names and can survive successful saves.
    for (name, directory) in vault.staging.entries()? {
        if let Some(suffix) = name.strip_prefix("delete-") {
            let (op, rest) = suffix.split_at_checked(36).ok_or(BAD)?;
            let model = rest.strip_prefix('-').ok_or(BAD)?;
            ensure(directory && records::id(model).is_ok())?;
            ensure(
                jobs.insert(records::id(op).map_err(|_| BAD)?, "delete".into())
                    .is_none(),
            )?;
        } else if let Ok(id) = records::id(&name) {
            ensure(directory)?;
            let action = jobs.entry(id).or_insert_with(|| "staging".into());
            ensure(action != "delete")?;
            let matches = match registered.get(&id) {
                Some(&inode) => vault.staging.matches_child_inode(&name, inode)?,
                None => false,
            };
            if !matches {
                *action = "staging".into();
            }
        }
    }
    vault.unchanged()?;
    Ok(jobs.into_iter().collect())
}

const ROOT_FILES: [&str; 4] = ["README.txt", "SHA256SUMS", "model.json", "model.json.sig"];
const REPAIR_FILES: [&str; 5] = [
    "model.json.copy",
    "model.json.sig.copy",
    "index.bin",
    "index.copy.bin",
    "recovery.bin",
];

// The record signatures cover payload and protection. The generated guide
// and surrounding directory entries also have to match before promotion.
pub(super) fn shape(dir: &Directory) -> Result<()> {
    let expected = |files: &[&str], dirs: &[&str]| {
        files
            .iter()
            .map(|s| (s.to_string(), false))
            .chain(dirs.iter().map(|s| (s.to_string(), true)))
            .collect::<BTreeSet<_>>()
    };
    ensure(
        dir.entries()?.into_iter().collect::<BTreeSet<_>>()
            == expected(&ROOT_FILES, &["files", "repair"]),
    )?;
    ensure(
        dir.child("repair")?
            .entries()?
            .into_iter()
            .collect::<BTreeSet<_>>()
            == expected(&REPAIR_FILES, &[]),
    )?;
    ensure(limited(dir, "README.txt", 65536)?.as_deref() == Some(archive_text()?.as_bytes()))
}

// The file and depth limits apply below files/. Include every fixed record
// in the later whole-tree identity check without spending the payload budget.
pub(super) fn disposal_files(dir: &Directory, files: &mut BTreeMap<String, Stamp>) -> Result<()> {
    shape(dir)?;
    walk(
        &dir.child("files")?,
        "files/",
        files,
        crate::paths::PAYLOAD_DEPTH,
    )?;
    let repair = dir.child("repair")?;
    for (folder, prefix, names) in [
        (dir, "", ROOT_FILES.as_slice()),
        (&repair, "repair/", REPAIR_FILES.as_slice()),
    ] {
        for name in names {
            let stamp = Stamp::read(&folder.read(name)?)?;
            ensure(files.insert(format!("{prefix}{name}"), stamp).is_none())?;
        }
    }
    Ok(())
}

fn work_record(
    v: &Vault,
    local: &Directory,
    action: &str,
    slot: &str,
) -> Result<Option<WorkRecord>> {
    local.controlled()?;
    let key = format!("work-{}-{slot}", v.id);
    let Some(bytes) = limited(local, &key, 4096)? else {
        return Ok(None);
    };
    if bytes == b"done" {
        return Ok(None);
    }
    let hint: WorkRecord =
        serde_json::from_value(records::parse(&bytes).map_err(|_| BAD)?).map_err(|_| BAD)?;
    ensure(
        hint.action == action
            && hint.slot == slot
            && hint.root == v.root.identity().inode
            && hint.device == v.root.identity().device
            && records::id(&hint.job.to_string()).is_ok(),
    )?;
    Ok(Some(hint))
}

pub(super) fn preview_stage(
    v: &Vault,
    local: &Directory,
    action: &str,
    slot: &str,
) -> Result<Option<(Uuid, Directory)>> {
    let Some(hint) = work_record(v, local, action, slot)? else {
        return Ok(None);
    };
    let Some(inode) = hint.inode else {
        return Ok(None);
    };
    if v.review_phase(local.local_id(false)?, hint.job, action)? != Some(Phase::Intent) {
        return Ok(None);
    }
    let stage = v.staging.child(&hint.job.to_string())?;
    stage.controlled()?;
    ensure(stage.identity().inode == inode)?;
    Ok(Some((hint.job, stage)))
}

type BudgetCheck<'a> = dyn Fn(Option<(Uuid, &Resume)>) -> Result<()> + 'a;

impl Resume {
    fn stable(&self, stage: &Directory) -> Result<()> {
        let payload = stage.child("files")?;
        payload.controlled()?;
        let files = self
            .complete
            .iter()
            .chain(&self.prefixes)
            .chain(self.sparse.iter().map(|(k, v)| (k, &v.stamp)))
            .map(|(k, v)| Ok((k.strip_prefix("files/").ok_or(BAD)?.to_owned(), *v)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        if files.is_empty() {
            ensure(payload.entries()?.is_empty())
        } else {
            payload.checked_data_tree(&files)
        }
    }
}

pub(super) fn review_data(
    stage: &Directory,
    expected: &BTreeMap<String, (u64, String)>,
    source: impl Fn(&str) -> Result<Option<File>>,
    action: &str,
    verify: &dyn Fn() -> Result<()>,
) -> Result<Option<Resume>> {
    let entries = stage.entries()?;
    let absent = entries == [("files".into(), true)];
    if !absent && entries != [("files".into(), true), ("repair".into(), true)] {
        return Ok(None);
    }
    let payload = stage.child("files")?;
    payload.controlled()?;
    let mut stamps = BTreeMap::new();
    crate::reader::walk(&payload, "", &mut stamps, crate::paths::PAYLOAD_DEPTH)?;
    let mut verified = Resume::default();
    for (path, stamp) in &stamps {
        verify()?;
        let name = format!("files/{path}");
        let (size, hash) = expected.get(&name).ok_or(BAD)?;
        if stamp.len > *size {
            return Ok(None);
        }
        if stamp.len == *size && hex_digest(sha(payload.read_path(path)?)?) == *hash {
            verified.complete.insert(name, *stamp);
        } else if let Some(file) = source(path)? {
            if stamp.len == *size
                || !matches_prefix(payload.read_path(path)?, *stamp, file, verify)?
            {
                return Ok(None);
            }
            verified.prefixes.insert(name, *stamp);
        } else {
            ensure(action == "copy")?;
            verified.sparse.insert(
                name,
                Sparse {
                    stamp: *stamp,
                    gaps: BTreeMap::new(),
                },
            );
        }
    }
    verify()?;
    payload.verify()?;
    verified.stable(stage)?;
    Ok(Some(verified))
}

impl Target<'_> {
    fn work_key(&self) -> String {
        format!("work-{}-{}", self.vault.id, self.slot)
    }

    /// Only the inode-bound Intent stage can be reused. No staged protection
    /// bytes are trusted. A missing repair directory is the crash boundary
    /// between retaining an unfinished encoder output and creating its replacement.
    fn resume_payload(
        &self,
        job: Uuid,
        budget: &BudgetCheck<'_>,
        stage: &Directory,
        expected: &BTreeMap<String, (u64, String)>,
        source: impl Fn(&str) -> Result<Option<File>>,
        verify_sparse: impl FnOnce(&Directory, &mut Resume) -> Result<bool>,
    ) -> Result<Option<Resume>> {
        let Some(mut verified) =
            review_data(stage, expected, source, self.action, &|| self.tx.verify())?
        else {
            return Ok(None);
        };
        if !verified.sparse.is_empty() && !verify_sparse(stage, &mut verified)? {
            return Ok(None);
        }
        let absent = maybe(stage.child("repair"))?.is_none();
        let stable = || {
            self.tx.verify()?;
            verified.stable(stage)
        };
        budget(Some((job, &verified)))?;
        stable()?;
        if !absent {
            let repair = stage.child("repair")?;
            repair.controlled()?;
            let items = repair.entries()?;
            if items.is_empty() {
                return Ok(Some(verified));
            }
            ensure(verified.complete.len() == expected.len())?;
            let sizes: Vec<_> = expected.values().map(|(size, _)| *size).collect();
            let layout = rlq_repair::Layout::new(&sizes).map_err(|_| BAD)?;
            let mut streams = BTreeMap::new();
            for (name, folder) in items {
                ensure(!folder)?;
                let limit = match name.as_str() {
                    "recovery.bin" => layout.recovery_bytes(),
                    "index.bin" | "index.copy.bin" => layout.index_bytes(),
                    _ => return Err(BAD),
                };
                let stamp = Stamp::read(&repair.read(&name)?)?;
                ensure(stamp.len <= limit)?;
                streams.insert(name, stamp);
            }
            repair.checked_data_tree(&streams)?;
            let retained =
                RetainedRepair::register(self.tx, self.local, job, stage, &repair, &streams)?
                    .to_string();
            stable()?;
            stage.promote_observed(
                "repair",
                repair.identity(),
                &self.vault.staging,
                &retained,
                || {
                    stable()?;
                    repair.checked_data_tree(&streams)
                },
                #[cfg(test)]
                || {
                    crash(self.action, "retained-before-sync");
                    Ok(())
                },
            )?;
            #[cfg(test)]
            crash(self.action, "retained");
            let moved = self.vault.staging.child(&retained)?;
            ensure(moved.identity() == repair.identity())?;
            moved.checked_data_tree(&streams)?;
        }
        ensure(verified.complete.len() == expected.len())?;
        if absent {
            // The retained bytes may already be visible without either
            // parent sync. Reconcile before reusing the vacated name.
            self.vault
                .staging
                .recover_retention_parent(stage, &job.to_string(), stable)?;
            #[cfg(test)]
            crash(self.action, "retention-recovered");
        }
        stable()?;
        stage.mkdir("repair")?;
        stable()?;
        Ok(Some(verified))
    }

    pub fn work(
        &self,
        expected: &BTreeMap<String, (u64, String)>,
        source: impl Fn(&str) -> Result<Option<File>>,
        verify_sparse: impl FnOnce(&Directory, &mut Resume) -> Result<bool>,
        budget: &BudgetCheck<'_>,
    ) -> Result<Work> {
        self.tx.verify()?;
        if let Some(WorkRecord { job, inode, .. }) =
            work_record(self.vault, self.local, self.action, &self.slot)?
        {
            let phase = self.tx.publication_phase(job, self.action)?;
            self.vault
                .journal
                .require_replay_space(if phase.is_some() { 3 } else { 4 })?;
            if let Some(inode) = inode {
                ensure(phase == Some(Phase::Intent))?;
                let stage = self.vault.staging.child(&job.to_string())?;
                stage.controlled()?;
                ensure(stage.identity().inode == inode)?;
                if let Some(verified) =
                    self.resume_payload(job, budget, &stage, expected, source, verify_sparse)?
                {
                    self.tx.verify()?;
                    return Ok(Work {
                        job,
                        stage,
                        verified,
                    });
                }
            } else {
                ensure(matches!(phase, None | Some(Phase::Intent)))?;
                // The private record precedes creation. Never adopt a folder
                // that appeared before its identity could be bound.
                let reserved = job.to_string();
                if !self
                    .vault
                    .staging
                    .entries()?
                    .iter()
                    .any(|(name, _)| name == &reserved)
                {
                    budget(None)?;
                    return self.create_work(job, phase.is_some());
                }
            }
        }
        self.vault.journal.require_replay_space(4)?;
        budget(None)?;
        let job = Uuid::now_v7();
        self.register(job, None)?;
        #[cfg(test)]
        crash(self.action, "registered");
        self.create_work(job, false)
    }

    fn create_work(&self, job: Uuid, recorded: bool) -> Result<Work> {
        self.tx.verify()?;
        if !recorded {
            self.tx.record(job, Phase::Intent, self.action)?;
        }
        #[cfg(test)]
        crash(self.action, "durable");
        let stage = self.vault.staging.mkdir(&job.to_string())?;
        #[cfg(test)]
        crash(self.action, "staging");
        stage.mkdir("files")?;
        stage.mkdir("repair")?;
        self.register(job, Some(stage.identity().inode))?;
        #[cfg(test)]
        crash(self.action, "intent");
        Ok(Work {
            job,
            stage,
            verified: Resume::default(),
        })
    }

    fn register(&self, job: Uuid, inode: Option<u64>) -> Result<()> {
        let data = serde_json::to_vec(&WorkRecord {
            action: self.action.into(),
            root: self.vault.root.identity().inode,
            device: self.vault.root.identity().device,
            slot: self.slot.clone(),
            job,
            inode,
        })
        .map_err(|_| BAD)?;
        self.tx.verify()?;
        self.local.publication(&self.work_key(), &data)
    }

    pub fn pending(&self) -> Result<Option<Prepared>> {
        self.local.controlled()?;
        let Some(bytes) = limited(self.local, &self.slot, 4096)? else {
            return Ok(None);
        };
        if bytes == b"done" {
            return Ok(None);
        }
        let value = records::parse(&bytes).map_err(|_| BAD)?;
        let prepared: Prepared = serde_json::from_value(value).map_err(|_| BAD)?;
        ensure(prepared.slot == self.slot && prepared.pin.vault == self.vault.id)?;
        Ok(Some(prepared))
    }

    pub fn publish(
        &self,
        dest: &Directory,
        stage: &Directory,
        job: Uuid,
        checked: &Check,
    ) -> Result<()> {
        self.tx.verify()?;
        ensure(checked.intact())?;
        ensure(self.pending()?.is_none())?;
        let state = Prepared {
            slot: self.slot.clone(),
            job,
            inode: stage.identity().inode,
            parent: dest.identity().inode,
            pin: checked.pin.clone(),
        };
        let bytes = serde_json::to_vec(&state).map_err(|_| BAD)?;
        self.local.publication(&self.slot, &bytes)?;
        #[cfg(test)]
        crash(self.action, "receipt");
        self.tx.record(job, Phase::Prepared, self.action)?;
        #[cfg(test)]
        crash(self.action, "prepared");
        self.finish(dest, &state, Some(checked))
    }

    pub fn finish(
        &self,
        dest: &Directory,
        state: &Prepared,
        current: Option<&Check>,
    ) -> Result<()> {
        let replay = current.is_none();
        dest.controlled()?;
        self.tx.verify()?;
        ensure(dest.identity().inode == state.parent)?;
        let pin = &state.pin;
        let known = self.local.pin(self.vault.id, pin.model)?;
        ensure(known.as_ref().is_none_or(|old| old == pin))?;
        let phase = if replay {
            self.tx
                .publication_phase(state.job, self.action)?
                .ok_or(BAD)?
        } else {
            Phase::Prepared
        };
        if replay {
            self.vault.journal.require_replay_space(match phase {
                Phase::Intent => 3,
                Phase::Prepared => 2,
                Phase::Promoted => 1,
                Phase::Completed => 0,
            })?;
        }
        let location = self.tx.locate(state.job, dest, self.leaf)?;
        let mut staged = None;
        if location == Location::Staged {
            ensure(matches!(phase, Phase::Intent | Phase::Prepared))?;
            let name = state.job.to_string();
            let stage = self.vault.staging.child(&name)?;
            stage.controlled()?;
            ensure(stage.identity().inode == state.inode)?;
            // A saved receipt cannot supply fresh observations after a restart.
            let rescanned;
            let check = if let Some(current) = current {
                current
            } else {
                rescanned = examine(self.vault, &stage, Some(pin))?;
                &rescanned
            };
            ensure(check.pin == *pin)?;
            check_output_tree(&stage, check, stamp_digest)?;
            staged = Some(check.snapshot.clone());
            if phase == Phase::Intent {
                self.tx.record(state.job, Phase::Prepared, self.action)?;
            }
            self.tx.verify()?;
            self.vault.staging.promote_observed(
                &name,
                stage.identity(),
                dest,
                self.leaf,
                || self.tx.verify(),
                #[cfg(test)]
                || {
                    crash(self.action, "before-sync");
                    Ok(())
                },
            )?;
            #[cfg(test)]
            crash(self.action, "renamed");
        } else {
            ensure(replay && location == Location::NeedsAuthentication && phase != Phase::Intent)?;
            ensure(phase != Phase::Completed || known.is_some())?;
        }
        let visible = dest.child(self.leaf)?;
        ensure(visible.identity().inode == state.inode)?;
        let check = examine(self.vault, &visible, Some(pin))?;
        ensure(check.pin == *pin && check.intact())?;
        ensure(staged.is_none_or(|snapshot| snapshot == check.snapshot))?;
        check_output_tree(&visible, &check, stamp_digest)?;
        visible.verify()?;
        self.tx.verify()?;
        if location == Location::NeedsAuthentication {
            #[cfg(test)]
            let mut pass = 0;
            self.vault.staging.recover_promotion(
                &state.job.to_string(),
                visible.identity(),
                dest,
                self.leaf,
                || {
                    #[cfg(test)]
                    {
                        pass += 1;
                        if pass == 2 {
                            crash(self.action, "destination-synced");
                        }
                    }
                    self.tx.verify()
                },
            )?;
            check_output_tree(&visible, &check, stamp_digest)?;
            visible.verify()?;
            self.tx.verify()?;
            #[cfg(test)]
            crash(self.action, "reconciled");
        }
        if matches!(phase, Phase::Intent | Phase::Prepared) {
            self.tx.record(state.job, Phase::Promoted, self.action)?;
        }
        #[cfg(test)]
        crash(self.action, "promoted");
        if known.is_none() {
            self.tx.verify()?;
            self.local.remember_new_guarded(pin, || {
                check_output_tree(&visible, &check, stamp_digest)?;
                self.tx.verify()
            })?;
        }
        self.tx.verify()?;
        check.record_pass(self.local)?;
        if phase != Phase::Completed {
            self.tx.record(state.job, Phase::Completed, self.action)?;
        }
        #[cfg(test)]
        crash(self.action, "completed");
        self.tx.verify()?;
        self.local.publication(&self.work_key(), b"done")?;
        self.tx.verify()?;
        self.local.publication(&self.slot, b"done")
    }
}

#[cfg(test)]
pub(super) fn crash(action: &str, phase: &str) {
    if std::env::var("RLQ_TEST_PUBLISH").ok() == Some(format!("{action}-{phase}")) {
        std::process::exit(77);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::DirBuilderExt, process::Command};

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    fn run(root: &Directory, copy: bool) -> Result<Pin> {
        let local = root.child("local")?;
        let host = local.local_id(false)?;
        let src = root.child("input")?;
        let vault = Vault::open(root.child("a")?)?;
        let sealed = archive(&vault, &local, host, &src, &Inventory::scan(&src)?, "demo")?;
        if !copy {
            return Ok(sealed.pin);
        }
        let dst = Vault::open(root.child("b")?)?;
        let dir = vault.models.child("demo")?.child(&sealed.leaf)?;
        let check = inspect(&vault, &local, &dir)?;
        if let Some(existing) = replica_status(
            &dst,
            &local,
            &check,
            &vault.public_key,
            ("demo", &sealed.leaf),
        )? {
            refresh_replica(
                &dst.writer(host)?,
                &local,
                (&check, &vault.public_key),
                ("demo", &sealed.leaf),
                &existing,
            )?;
        } else {
            replicate(
                (&vault, &dir),
                &[],
                &dst,
                &local,
                host,
                &check,
                ("demo", &sealed.leaf),
            )?;
        }
        let rep = dst.models.child("demo")?.child(&sealed.leaf)?;
        let verified = inspect(&dst, &local, &rep)?;
        ensure(verified.intact())?;
        Ok(verified.pin)
    }

    #[test]
    fn resume_sparse_rescue() -> Test {
        use std::cell::Cell;
        let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
        fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let root = Directory::trusted(File::open(&tmp)?)?;
        let local = root.mkdir("local")?;
        let key = local.identity_key(true)?;
        let host = local.local_id(true)?;
        let a = Vault::create(&root, "a", "First", &key, b"test")?;
        let b = Vault::create(&root, "b", "Second", &key, b"test")?;
        let c = Vault::create(&root, "c", "Third", &key, b"test")?;
        let input = root.mkdir("input")?;
        let block = rlq_repair::BLOCK;
        let bytes = vec![7u8; 32 * block];
        input.put_new("weights", &bytes)?;
        let seal = archive(&a, &local, host, &input, &Inventory::scan(&input)?, "demo")?;
        let dir = a.models.child("demo")?.child(&seal.leaf)?;
        let check = inspect(&a, &local, &dir)?;
        replicate(
            (&a, &dir),
            &[],
            &b,
            &local,
            host,
            &check,
            ("demo", &seal.leaf),
        )?;
        let donor = b.models.child("demo")?.child(&seal.leaf)?;
        for (name, count) in [("a", 3), ("b", 1)] {
            let path = tmp
                .join(name)
                .join("models/demo")
                .join(&seal.leaf)
                .join("files/weights");
            let f = fs::OpenOptions::new().write(true).open(path)?;
            f.write_all_at(
                &vec![0; count * block],
                if name == "a" { 0 } else { block as u64 },
            )?;
        }
        let check = inspect(&a, &local, &dir)?;
        let peers = [(&b, &donor)];
        let (binding, shortage) = preflight_replica((&a, &dir), &local, &check, &peers)?;
        assert!(shortage.is_empty());
        let copy_to = |target: &Vault, transfer: Transfer<'_>| {
            replicate_tracked(
                (&a, &dir),
                &peers,
                &target.writer(host)?,
                &local,
                (&check, None, Some(&binding), None),
                ("demo", &seal.leaf),
                transfer,
            )
        };
        let meter = Cell::new(0u64);
        let limit = Cell::new((29 * block) as u64);
        let step = |part| {
            if let TransferStep::Payload(n) = part {
                ensure(meter.get() + n <= limit.get())?;
                meter.set(meter.get() + n);
            }
            Ok(())
        };
        let copy = |transfer: Transfer<'_>| copy_to(&c, transfer);
        assert!(copy(&step).is_err());
        let job = c.staging.entries()?.first().ok_or(BAD)?.0.clone();
        let staged = c.staging.child(&job)?.read_path("files/weights")?;
        let original = Stamp::read(&staged)?;
        assert_eq!(original.len, bytes.len() as u64);
        let budget = replica_budget(
            (&a, &dir),
            &c,
            &local,
            &check,
            &peers,
            ("demo", &seal.leaf),
            0,
        )?;
        assert_eq!(budget.copy_bytes, (3 * block) as u64);
        assert!(budget.peak_bytes < (64 << 20) + 2 * original.len);
        let mut first = [1u8; 1];
        staged.read_exact_at(&mut first, 0)?;
        assert_eq!(first, [0]);
        meter.set(0);
        limit.set(u64::MAX);
        staged.try_lock()?;
        assert!(copy(&step).is_err());
        staged.unlock()?;
        assert_eq!(Stamp::read(&staged)?, original);
        let path = tmp
            .join("c/.reliquary/staging")
            .join(&job)
            .join("files/weights");
        let writer = fs::OpenOptions::new().write(true).open(&path)?;
        let changed = Cell::new(false);
        assert!(
            copy(&|part| {
                if matches!(part, TransferStep::Payload(_)) && !changed.replace(true) {
                    writer.write_all_at(b"foreign", 0)?;
                }
                Ok(())
            })
            .is_err()
        );
        let mut marker = [0; 7];
        staged.read_exact_at(&mut marker, 0)?;
        assert_eq!(&marker, b"foreign");
        assert!(c.models.entries()?.is_empty());
        // Simulate a crash partway through filling the donor block.
        writer.write_all_at(&[7; 19], 0)?;
        drop(writer);
        meter.set(0);
        let result = copy(&step)?;
        assert_eq!(meter.get(), (3 * block) as u64 - 19);
        assert_eq!(result.reconstructed, 2);
        assert!(result.donor_bytes > 0);
        let saved = c.models.child("demo")?.child(&seal.leaf)?;
        let file = saved.read_path("files/weights")?;
        assert_eq!(Stamp::read(&file)?.inode, original.inode);
        assert_eq!(sha(file)?, <[u8; 32]>::from(Sha256::digest(&bytes)));
        assert!(inspect(&c, &local, &saved)?.intact());
        assert_eq!(inspect(&a, &local, &dir)?, check);
        assert!(c.staging.entries()?.is_empty());
        let d = Vault::create(&root, "d", "Fourth", &key, b"test")?;
        meter.set(0);
        limit.set((29 * block) as u64);
        assert!(copy_to(&d, &step).is_err());
        let old = d.staging.entries()?.first().ok_or(BAD)?.0.clone();
        let conflict = tmp
            .join("d/.reliquary/staging")
            .join(&old)
            .join("files/weights");
        fs::OpenOptions::new()
            .write(true)
            .open(&conflict)?
            .write_all_at(b"unrelated", 0)?;
        let retained = sha(File::open(&conflict)?)?;
        meter.set(0);
        limit.set(u64::MAX);
        copy_to(&d, &step)?;
        assert_eq!(meter.get(), bytes.len() as u64);
        assert_eq!(sha(File::open(conflict)?)?, retained);
        assert!(inspect(&d, &local, &d.models.child("demo")?.child(&seal.leaf)?)?.intact());
        fs::remove_dir_all(tmp)?;
        Ok(())
    }

    #[test]
    fn resume_short_private_payload() -> Test {
        use std::cell::Cell;
        let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
        fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let root = Directory::trusted(File::open(&tmp)?)?;
        let local = root.mkdir("local")?;
        let key = local.identity_key(true)?;
        let host = local.local_id(true)?;
        let a = Vault::create(&root, "a", "First", &key, b"test")?;
        let b = Vault::create(&root, "b", "Second", &key, b"test")?;
        let src = root.mkdir("input")?;
        let bytes = vec![37u8; (8 << 20) + 53];
        src.mkdir("data")?.put_new("weights.part", &bytes)?;
        let plan = Inventory::scan(&src)?;
        let count = Cell::new(0u64);
        let reject = |step| {
            if let TransferStep::Payload(n) = step {
                ensure(count.get() + n <= 8 << 20)?;
                count.set(count.get() + n);
            }
            Ok(())
        };
        let meter = |step| {
            if let TransferStep::Payload(n) = step {
                count.set(count.get() + n);
            }
            Ok(())
        };
        let partial = |v: &Vault| -> Result<File> {
            let entries = v.staging.entries()?;
            ensure(entries.len() == 1)?;
            v.staging
                .child(&entries.first().ok_or(BAD)?.0)?
                .read_path("files/data/weights.part")
        };
        assert!(archive_tracked(&a, &local, host, &src, &plan, "demo", &reject).is_err());
        let first = partial(&a)?;
        let original = Stamp::read(&first)?;
        assert_eq!(original.len, 8 << 20);
        let job = Uuid::parse_str(&a.staging.entries()?.first().ok_or(BAD)?.0)?;
        let mut resume = Resume::default();
        resume
            .prefixes
            .insert("files/data/weights.part".into(), original);
        let unit = a.staging.available()?.0;
        let need = cost(&plan, unit, u64::MAX)? - original.len;
        let budget = ArchiveBudget::calculate(&plan, unit, need, Some((job, &resume)))?;
        assert_eq!(budget.copy_bytes, 53);
        assert_eq!(budget.peak_bytes + (2 << 30), need);
        assert_eq!(
            archive_budget(&a, Some(&local), &src, &plan, "demo")?,
            budget
        );
        assert!(ArchiveBudget::calculate(&plan, unit, need, None).is_err());
        assert!(ArchiveBudget::calculate(&plan, unit, need - 1, Some((job, &resume))).is_err());
        first.try_lock()?;
        assert!(archive_tracked(&a, &local, host, &src, &plan, "demo", &meter).is_err());
        first.unlock()?;
        assert_eq!(Stamp::read(&first)?, original);
        assert!(a.models.entries()?.is_empty());
        count.set(0);
        let sealed = archive_tracked(&a, &local, host, &src, &plan, "demo", &meter)?;
        assert_eq!(count.get(), 53);
        let dir = a.models.child("demo")?.child(&sealed.leaf)?;
        let file = dir.read_path("files/data/weights.part")?;
        assert_eq!(Stamp::read(&file)?.inode, original.inode);
        let check = inspect(&a, &local, &dir)?;
        assert!(check.intact());
        let copy = |transfer: Transfer<'_>| {
            replicate_tracked(
                (&a, &dir),
                &[],
                &b.writer(host)?,
                &local,
                (&check, None, None, None),
                ("demo", &sealed.leaf),
                transfer,
            )
        };
        count.set(0);
        assert!(copy(&reject).is_err());
        let staged = partial(&b)?;
        let old = Stamp::read(&staged)?;
        assert_eq!(old.len, 8 << 20);
        // A short write can stop inside a block.
        let entry = b.staging.entries()?.first().ok_or(BAD)?.0.clone();
        let path = tmp
            .join("b/.reliquary/staging")
            .join(entry)
            .join("files/data/weights.part");
        fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .set_len(old.len - 19)?;
        let held = tmp.join("held");
        let swap = |step| {
            if let TransferStep::Payload(_) = step
                && !held.exists()
            {
                fs::rename(&path, &held)?;
                fs::write(&path, b"replacement")?;
            }
            Ok(())
        };
        assert!(copy(&swap).is_err());
        assert_eq!(fs::read(&path)?, b"replacement");
        assert_eq!(fs::metadata(&held)?.len(), old.len - 19);
        assert!(b.models.entries()?.is_empty());
        fs::remove_file(&path)?;
        fs::rename(held, &path)?;
        count.set(0);
        copy(&meter)?;
        assert_eq!(count.get(), 72);
        let dest = b.models.child("demo")?.child(&sealed.leaf)?;
        assert_eq!(
            Stamp::read(&dest.read_path("files/data/weights.part")?)?.inode,
            old.inode
        );
        assert!(inspect(&b, &local, &dest)?.intact());
        assert!(a.staging.entries()?.is_empty() && b.staging.entries()?.is_empty());
        // A short mismatched prefix remains untouched in its original job.
        count.set(0);
        assert!(archive_tracked(&a, &local, host, &src, &plan, "other", &reject).is_err());
        let job = a.staging.entries()?.first().ok_or(BAD)?.0.clone();
        let bad = tmp
            .join("a/.reliquary/staging")
            .join(job)
            .join("files/data/weights.part");
        fs::write(&bad, b"unknown")?;
        count.set(0);
        let other = archive_tracked(&a, &local, host, &src, &plan, "other", &meter)?;
        assert_eq!(count.get(), bytes.len() as u64);
        assert_eq!(fs::read(&bad)?, b"unknown");
        assert!(inspect(&a, &local, &a.models.child("other")?.child(&other.leaf)?)?.intact());
        fs::remove_dir_all(tmp)?;
        Ok(())
    }

    #[test]
    fn c09_c10_c17_c18() -> Test {
        if let Some(tmp) = std::env::var_os("RLQ_PUBLISH_FIXTURE") {
            let root = Directory::trusted(File::open(tmp)?)?;
            if let Ok(job) = std::env::var("RLQ_DISCARD_FIXTURE") {
                let dst = Vault::open(root.child("a")?)?;
                let local = root.child("local")?;
                RetainedRepair::review(&dst, &local, Uuid::parse_str(&job)?)?.apply(
                    &dst.writer(local.local_id(false)?)?,
                    &local,
                    Uuid::now_v7(),
                )?;
                panic!("missed cleanup boundary")
            }
            run(
                &root,
                std::env::var("RLQ_TEST_PUBLISH")?.starts_with("copy-"),
            )?;
            panic!("missed crash boundary")
        }
        for scenario in [
            "save-prepared",
            "save-before-sync",
            "copy-before-sync",
            "save-renamed",
            "copy-prepared",
            "copy-renamed",
            "save-receipt",
            "copy-receipt",
            "save-promoted",
            "copy-promoted",
            "save-completed",
            "copy-completed",
        ] {
            let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
            fs::DirBuilder::new().mode(0o700).create(&tmp)?;
            let root = Directory::trusted(File::open(&tmp)?)?;
            let local = root.mkdir("local")?;
            let key = local.identity_key(true)?;
            local.local_id(true)?;
            Vault::create(&root, "a", "First", &key, b"test")?;
            Vault::create(&root, "b", "Second", &key, b"test")?;
            root.mkdir("input")?.put_new("model.bin", b"payload")?;
            let status = Command::new(std::env::current_exe()?)
                .args(["--exact", "disk::publish::tests::c09_c10_c17_c18"])
                .env("RLQ_PUBLISH_FIXTURE", &tmp)
                .env("RLQ_TEST_PUBLISH", scenario)
                .status()?;
            assert_eq!(status.code(), Some(77), "{scenario}");
            let copy = scenario.starts_with("copy");
            let dst = Vault::open(root.child(if copy { "b" } else { "a" })?)?;
            let parent = dst.models.child("demo")?;
            let staged = scenario.ends_with("prepared") || scenario.ends_with("receipt");
            let committed = scenario.ends_with("completed");
            let jobs = unfinished(&dst, Some(&local))?;
            let job = jobs.first().ok_or(BAD)?.0;
            let place = if staged { &dst.staging } else { &parent };
            let entries = place.entries()?;
            assert_eq!(entries.len(), 1);
            let folder = place.child(&entries.first().ok_or(BAD)?.0)?;
            let expected = folder.identity();
            let (reference, _) = auth(&dst, &folder, None)?;
            let pin = reference.pin();
            assert_eq!(local.pin(dst.id, pin.model)?.is_some(), committed);
            assert_eq!(parent.entries()?.is_empty(), staged);
            // Stop a second process after it has confirmed the two directory
            // flushes. Neither a new pin nor a later phase may precede them.
            if scenario.ends_with("-before-sync") || scenario.ends_with("-renamed") {
                for boundary in ["destination-synced", "reconciled"] {
                    let action = if copy { "copy" } else { "save" };
                    let status = Command::new(std::env::current_exe()?)
                        .args(["--exact", "disk::publish::tests::c09_c10_c17_c18"])
                        .env("RLQ_PUBLISH_FIXTURE", &tmp)
                        .env("RLQ_TEST_PUBLISH", format!("{action}-{boundary}"))
                        .status()?;
                    assert_eq!(status.code(), Some(77), "{scenario} restart");
                    assert!(local.pin(dst.id, pin.model)?.is_none());
                    assert_eq!(
                        dst.review_phase(local.local_id(false)?, job, action)?,
                        Some(Phase::Prepared)
                    );
                    assert!(dst.staging.entries()?.is_empty());
                    folder.verify()?;
                }
            }
            // Journal strings can veto replay. They cannot establish a pin or select a location.
            if scenario == "save-prepared" && dst.journal.entries()?.len() == 1 {
                let files = dst.journal.entries()?;
                let name = &files.first().ok_or(BAD)?.0;
                let journal = tmp.join("a/.reliquary/journal").join(name);
                let original = fs::read_to_string(&journal)?;
                let lines = original.lines().collect::<Vec<_>>();
                let [intent, prepared] = lines.as_slice() else {
                    panic!("expected two phases")
                };
                for conflict in [
                    format!("{original}{prepared}\n"),
                    format!("{prepared}\n{intent}\n"),
                    format!("{prepared}\n"),
                    format!("{original}broken\n"),
                    format!("{original}{{"),
                    original.replace("save", "copy"),
                    original.replace(&dst.id.to_string(), &Uuid::now_v7().to_string()),
                    original.replace("prepared", "completed"),
                    original.replace("prepared", "promoted"),
                ] {
                    fs::write(&journal, &conflict)?;
                    assert!(run(&root, copy).is_err());
                    assert!(parent.entries()?.is_empty());
                    assert!(local.pin(dst.id, pin.model)?.is_none());
                    assert_eq!(fs::read_to_string(&journal)?, conflict);
                }
                fs::write(journal, original)?;
            }
            // A modified prepared or visible file must not acquire a pin.
            let file = folder.child("files")?;
            let payload = tmp
                .join(if copy { "b" } else { "a" })
                .join(if staged {
                    ".reliquary/staging"
                } else {
                    "models/demo"
                })
                .join(&entries.first().ok_or(BAD)?.0)
                .join("files/model.bin");
            file.verify()?;
            let mode = fs::metadata(&payload)?.permissions();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&payload, fs::Permissions::from_mode(0o700))?;
            assert!(run(&root, copy).is_err(), "{scenario} executable payload");
            assert_eq!(local.pin(dst.id, pin.model)?.is_some(), committed);
            assert_eq!(parent.entries()?.is_empty(), staged);
            fs::set_permissions(&payload, mode)?;
            let unexpected = payload.with_file_name("unexpected");
            fs::DirBuilder::new().mode(0o700).create(&unexpected)?;
            assert!(run(&root, copy).is_err(), "{scenario} empty directory");
            assert_eq!(local.pin(dst.id, pin.model)?.is_some(), committed);
            assert_eq!(parent.entries()?.is_empty(), staged);
            fs::remove_dir(unexpected)?;
            fs::write(&payload, b"altered")?;
            assert!(run(&root, copy).is_err());
            assert_eq!(local.pin(dst.id, pin.model)?.is_some(), committed);
            assert_eq!(parent.entries()?.is_empty(), staged);
            fs::write(&payload, b"payload")?;
            let guide = payload
                .parent()
                .and_then(|p| p.parent())
                .ok_or(BAD)?
                .join("README.txt");
            let text = fs::read(&guide)?;
            fs::write(&guide, b"untrusted replacement")?;
            assert!(run(&root, copy).is_err());
            assert_eq!(local.pin(dst.id, pin.model)?.is_some(), committed);
            fs::write(&guide, text)?;
            for _ in 0..2 {
                assert_eq!(run(&root, copy)?, *pin);
                assert!(dst.staging.entries()?.is_empty());
                let entries = parent.entries()?;
                assert_eq!(entries.len(), 1);
                assert_eq!(
                    parent.child(&entries.first().ok_or(BAD)?.0)?.identity(),
                    expected
                );
                assert_eq!(local.pin(dst.id, pin.model)?.as_ref(), Some(pin));
            }
            let mut phases = Vec::new();
            for (name, _) in dst.journal.entries()? {
                assert!(!crate::fsx::replay(
                    io::BufReader::new(dst.journal.read(&name)?),
                    |event| {
                        if event.operation == job {
                            phases.push(event.phase);
                        }
                        Ok(())
                    }
                )?);
            }
            assert_eq!(
                phases,
                [
                    Phase::Intent,
                    Phase::Prepared,
                    Phase::Promoted,
                    Phase::Completed
                ],
                "{scenario}"
            );
            assert!(unfinished(&dst, Some(&local))?.is_empty());
            fs::remove_dir_all(tmp)?;
        }
        Ok(())
    }
    fn recheck(root: &Directory) -> Result<Check> {
        let vault = Vault::open(root.child("a")?)?;
        let local = root.child("local")?;
        let group = vault.models.child("demo")?;
        let dir = group.child(&group.entries()?.first().ok_or(BAD)?.0)?;
        let checked = inspect(&vault, &local, &dir)?;
        repair(&vault, &local, local.local_id(false)?, &dir, &checked)
    }

    #[test]
    fn interrupted_discard_requires_reinspection() -> Test {
        if let Some(path) = std::env::var_os("RLQ_DISCARD_FIXTURE") {
            let root = Directory::trusted(File::open(path)?)?;
            let local = root.child("local")?;
            let v = Vault::open(root.child("a")?)?;
            let group = v.models.child("demo")?;
            let dir = group.child(&group.entries()?.first().ok_or(BAD)?.0)?;
            let c = inspect(&v, &local, &dir)?;
            let review = Tails::review(&v, &dir, &local, &c)?;
            review.discard(
                &v.writer(local.local_id(false)?)?,
                &dir,
                &local,
                &c,
                Uuid::now_v7(),
            )?;
            panic!("missed discard boundary");
        }
        for (point, left) in [
            ("intent", 2),
            ("file", 1),
            ("before_verify", 0),
            ("pass", 0),
        ] {
            let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
            fs::DirBuilder::new().mode(0o700).create(&tmp)?;
            let root = Directory::trusted(File::open(&tmp)?)?;
            let local = root.mkdir("local")?;
            let host = local.local_id(true)?;
            let v = Vault::create(&root, "a", "First", &local.identity_key(true)?, b"test")?;
            let input = root.mkdir("input")?;
            let names = ["a.bin", "b.bin"];
            for name in names {
                input.put_new(name, b"original")?;
            }
            let pin = run(&root, false)?;
            let group = v.models.child("demo")?;
            let entries = group.entries()?;
            let leaf = &entries.first().ok_or(BAD)?.0;
            let dir = group.child(leaf)?;
            let files = tmp.join("a/models/demo").join(leaf).join("files");
            for name in names {
                let file = File::options().write(true).open(files.join(name))?;
                file.write_all_at(b"extra", 8)?;
                file.sync_all()?;
            }
            let old = inspect(&v, &local, &dir)?;
            let previous = Tails::review(&v, &dir, &local, &old)?;
            let status = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "disk::publish::tests::interrupted_discard_requires_reinspection",
                ])
                .env("RLQ_DISCARD_FIXTURE", &tmp)
                .env("RLQ_TEST_PUBLISH", format!("discard-{point}"))
                .status()?;
            assert_eq!(status.code(), Some(77), "{point}");
            assert!(quick(&v, Some(&local), &dir, pin.model)?.incomplete_scan);
            let current = inspect(&v, &local, &dir)?;
            assert_eq!(current.report.long_files, left);
            assert_eq!(current.intact(), left == 0);
            assert!(check_history(&local, &pin)?.incomplete_scan);
            for (i, name) in names.iter().enumerate() {
                let expected: &[u8] = if i < 2 - left as usize {
                    b"original"
                } else {
                    b"originalextra"
                };
                assert_eq!(fs::read(files.join(name))?, expected);
            }
            if left != 2 {
                assert!(previous.validate_discard(&v, &dir, &local, &old).is_err());
            }
            if left > 0 {
                let fresh = Tails::review(&v, &dir, &local, &current)?;
                assert_eq!(fresh.items().len() as u64, left);
                fresh.discard(&v.writer(host)?, &dir, &local, &current, Uuid::now_v7())?;
            } else {
                assert!(recheck(&root)?.intact());
            }
            assert!(!quick(&v, Some(&local), &dir, pin.model)?.incomplete_scan);
            assert!(inspect(&v, &local, &dir)?.intact());
            fs::remove_dir_all(tmp)?;
        }
        Ok(())
    }

    #[test]
    fn c13_c14_c15() -> Test {
        if let Some(tmp) = std::env::var_os("RLQ_REPAIR_FIXTURE") {
            let root = Directory::trusted(File::open(tmp)?)?;
            recheck(&root)?;
            panic!("missed repair boundary")
        }
        for scenario in ["repair-block", "repair-length", "repair-parity"] {
            let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
            fs::DirBuilder::new().mode(0o700).create(&tmp)?;
            let root = Directory::trusted(File::open(&tmp)?)?;
            let local = root.mkdir("local")?;
            let key = local.identity_key(true)?;
            local.local_id(true)?;
            let vault = Vault::create(&root, "a", "First", &key, b"test")?;
            let bytes = vec![19; 64 * 65536];
            root.mkdir("input")?.put_new("model.bin", &bytes)?;
            let pin = run(&root, false)?;
            let group = vault.models.child("demo")?;
            let entries = group.entries()?;
            let leaf = &entries.first().ok_or(BAD)?.0;
            let dir = group.child(leaf)?;
            let path = tmp.join("a/models/demo").join(leaf);
            let file = path.join("files/model.bin");
            let parity = path.join("repair/recovery.bin");
            let protection = fs::read(&parity)?;
            match scenario {
                "repair-block" => File::options()
                    .write(true)
                    .open(&file)?
                    .write_all_at(&vec![0; 131072], 0)?,
                "repair-length" => File::options()
                    .write(true)
                    .open(&file)?
                    .set_len((bytes.len() - 65536) as u64)?,
                _ => File::options()
                    .write(true)
                    .open(&parity)?
                    .write_all_at(&[protection.first().ok_or(BAD)? ^ 1], 0)?,
            }
            let stale = inspect(&vault, &local, &dir)?;
            assert!(!stale.intact());
            let status = Command::new(std::env::current_exe()?)
                .args(["--exact", "disk::publish::tests::c13_c14_c15"])
                .env("RLQ_REPAIR_FIXTURE", &tmp)
                .env("RLQ_TEST_PUBLISH", scenario)
                .status()?;
            assert_eq!(status.code(), Some(77), "{scenario}");
            assert!(repair(&vault, &local, local.local_id(false)?, &dir, &stale).is_err());
            let current = inspect(&vault, &local, &dir)?;
            assert_eq!(
                current.report.damaged_blocks,
                u64::from(scenario == "repair-block")
            );
            for _ in 0..2 {
                let after = recheck(&root)?;
                assert!(after.intact() && after.pin == pin);
                assert_eq!(fs::read(&file)?, bytes);
                assert_eq!(fs::read(&parity)?, protection);
            }
            fs::remove_dir_all(tmp)?;
        }
        Ok(())
    }
    #[test]
    fn c01_c06_c07_c08_c16() -> Test {
        if let Some(tmp) = std::env::var_os("RLQ_WORK_FIXTURE") {
            let root = Directory::trusted(File::open(tmp)?)?;
            if let Ok(job) = std::env::var("RLQ_DISCARD_FIXTURE") {
                let dst = Vault::open(root.child("a")?)?;
                let local = root.child("local")?;
                RetainedRepair::review(&dst, &local, Uuid::parse_str(&job)?)?.apply(
                    &dst.writer(local.local_id(false)?)?,
                    &local,
                    Uuid::now_v7(),
                )?;
                panic!("missed cleanup boundary")
            }
            run(
                &root,
                std::env::var("RLQ_TEST_PUBLISH")?.starts_with("copy-"),
            )?;
            panic!("missed work boundary")
        }
        for (scenario, alter) in [
            ("save-durable", false),
            ("copy-durable", false),
            ("save-registered", false),
            ("copy-registered", false),
            ("save-staging", false),
            ("copy-staging", false),
            ("save-intent", false),
            ("save-file", false),
            ("save-file", true),
            ("save-recovery", false),
            ("save-index", false),
            ("copy-index", false),
            ("copy-recovery", false),
            ("save-recovery", true),
            ("copy-file", false),
            ("copy-file", true),
        ] {
            let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
            fs::DirBuilder::new().mode(0o700).create(&tmp)?;
            let root = Directory::trusted(File::open(&tmp)?)?;
            let local = root.mkdir("local")?;
            let key = local.identity_key(true)?;
            local.local_id(true)?;
            Vault::create(&root, "a", "First", &key, b"test")?;
            Vault::create(&root, "b", "Second", &key, b"test")?;
            let input = root.mkdir("input")?;
            input.put_new("first.bin", b"payload")?;
            input.put_new("second.bin", b"other")?;
            let status = Command::new(std::env::current_exe()?)
                .args(["--exact", "disk::publish::tests::c01_c06_c07_c08_c16"])
                .env("RLQ_WORK_FIXTURE", &tmp)
                .env("RLQ_TEST_PUBLISH", scenario)
                .status()?;
            assert_eq!(status.code(), Some(77), "{scenario}");
            let copy = scenario.starts_with("copy");
            let name = if copy { "b" } else { "a" };
            let dst = Vault::open(root.child(name)?)?;
            assert!(dst.models.entries()?.is_empty());
            let entries = dst.staging.entries()?;
            if scenario.ends_with("-durable") || scenario.ends_with("-registered") {
                assert!(entries.is_empty());
                let hints = unfinished(&dst, Some(&local))?;
                assert_eq!(hints.len(), 1, "{scenario}");
                let (job, action) = hints.first().ok_or(BAD)?;
                assert_eq!(action, if copy { "copy" } else { "save" });
                assert_eq!(unfinished(&dst, Some(&local))?, hints);
                assert!(unfinished(&dst, None)?.is_empty());
                let pin = run(&root, copy)?;
                assert_eq!(run(&root, copy)?, pin);
                let mut phases = vec![];
                for (name, _) in dst.journal.entries()? {
                    crate::fsx::replay(io::BufReader::new(dst.journal.read(&name)?), |event| {
                        if event.operation == *job {
                            phases.push(event.phase);
                        }
                        Ok(())
                    })?;
                }
                assert_eq!(
                    phases,
                    [
                        Phase::Intent,
                        Phase::Prepared,
                        Phase::Promoted,
                        Phase::Completed
                    ]
                );
                assert!(unfinished(&dst, Some(&local))?.is_empty());
                fs::remove_dir_all(tmp)?;
                continue;
            }
            assert_eq!(entries.len(), 1);
            let job = &entries.first().ok_or(BAD)?.0;
            let stage = dst.staging.child(job)?;
            let hints = unfinished(&dst, Some(&local))?;
            assert_eq!(hints.len(), 1);
            assert_eq!(hints.first().ok_or(BAD)?.0.to_string(), *job);
            if scenario.ends_with("-staging") {
                assert_eq!(hints.first().ok_or(BAD)?.1, "staging");
                assert_eq!(unfinished(&dst, None)?, hints);
                assert!(stage.entries()?.is_empty());
                // A plausible tree appearing before identity registration
                // must not be attached to the retry, even with correct bytes.
                let injected = stage.mkdir("files")?;
                injected.put_new("first.bin", b"payload")?;
                stage.mkdir("repair")?;
                let before = Stamp::read(&injected.read("first.bin")?)?;
                let pin = run(&root, copy)?;
                assert_eq!(run(&root, copy)?, pin);
                assert_eq!(unfinished(&dst, Some(&local))?, hints);
                stage.verify()?;
                assert_eq!(before, Stamp::read(&injected.read("first.bin")?)?);
                fs::remove_dir_all(tmp)?;
                continue;
            }
            assert_eq!(
                hints.first().ok_or(BAD)?.1,
                if copy { "copy" } else { "save" }
            );
            if scenario.ends_with("-file") && !alter {
                let path = tmp.join(name).join(".reliquary/staging").join(job);
                let held = tmp.join("held");
                fs::rename(&path, &held)?;
                fs::create_dir(&path)?;
                std::os::unix::fs::symlink(&held, path.join("untrusted"))?;
                let expected = vec![(records::id(job).map_err(|_| BAD)?, "staging".to_owned())];
                assert_eq!(unfinished(&dst, Some(&local))?, expected);
                assert_eq!(unfinished(&dst, None)?, expected);
                assert!(run(&root, copy).is_err());
                assert_eq!(fs::read_link(path.join("untrusted"))?, held);
                fs::rename(&path, tmp.join("replacement"))?;
                fs::rename(&held, &path)?;
                assert_eq!(unfinished(&dst, Some(&local))?, hints);
            }
            if scenario == "save-intent" {
                assert!(stage.child("files")?.entries()?.is_empty());
                let pin = run(&root, false)?;
                assert_eq!(run(&root, false)?, pin);
                assert!(unfinished(&dst, Some(&local))?.is_empty());
                assert!(dst.staging.entries()?.is_empty());
                fs::remove_dir_all(tmp)?;
                continue;
            }
            let original = Stamp::read(&stage.read_path("files/first.bin")?)?;
            let interrupted = scenario.ends_with("index") || scenario.ends_with("recovery");
            let old_repair = stage.child("repair")?;
            if scenario == "save-index" {
                let path = tmp
                    .join(name)
                    .join(".reliquary/staging")
                    .join(job)
                    .join("repair");
                old_repair.put_new("unexpected", b"preserve")?;
                assert!(run(&root, copy).is_err());
                assert_eq!(fs::read(path.join("unexpected"))?, b"preserve");
                fs::remove_file(path.join("unexpected"))?;
                let index = path.join("index.bin");
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&index, fs::Permissions::from_mode(0o644))?;
                assert!(run(&root, copy).is_err());
                assert!(dst.models.entries()?.is_empty());
                assert_eq!(stage.child("repair")?.identity(), old_repair.identity());
                assert_eq!(unfinished(&dst, Some(&local))?, hints);
                fs::set_permissions(&index, fs::Permissions::from_mode(0o600))?;
            }
            let saved_inventory = if interrupted {
                Some(Inventory::scan(&old_repair)?)
            } else {
                None
            };
            if matches!(scenario, "copy-index" | "copy-recovery") {
                let boundaries: &[&str] = if scenario == "copy-index" {
                    &["copy-retained"]
                } else {
                    &["copy-retained-before-sync", "copy-retention-recovered"]
                };
                let source = Vault::open(root.child("a")?)?;
                let sealed = Inventory::scan(&source.models)?;
                let initial = Inventory::scan(&input)?;
                let mut previous = None;
                for boundary in boundaries {
                    let status = Command::new(std::env::current_exe()?)
                        .args(["--exact", "disk::publish::tests::c01_c06_c07_c08_c16"])
                        .env("RLQ_WORK_FIXTURE", &tmp)
                        .env("RLQ_TEST_PUBLISH", boundary)
                        .status()?;
                    assert_eq!(status.code(), Some(77), "{boundary}");
                    assert!(dst.models.entries()?.is_empty());
                    assert_eq!(stage.entries()?, [("files".into(), true)]);
                    assert_eq!(Stamp::read(&stage.read_path("files/first.bin")?)?, original);
                    assert_eq!(Inventory::scan(&input)?, initial);
                    assert_eq!(Inventory::scan(&source.models)?, sealed);
                    let hints = unfinished(&dst, Some(&local))?;
                    assert_eq!(hints.len(), 2);
                    let (id, _) = hints
                        .iter()
                        .find(|(_, kind)| kind == "staging")
                        .ok_or(BAD)?;
                    let retained = dst.staging.child(&id.to_string())?;
                    assert_eq!(retained.identity(), old_repair.identity());
                    assert_eq!(Some(Inventory::scan(&retained)?), saved_inventory);
                    if let Some(first) = &previous {
                        assert_eq!(first, &hints);
                    }
                    previous = Some(hints);
                }
            }
            if alter {
                fs::write(
                    tmp.join(name)
                        .join(".reliquary/staging")
                        .join(job)
                        .join("files/first.bin"),
                    b"changed",
                )?;
            }
            let pin = run(&root, copy)?;
            let group = dst.models.child("demo")?;
            let entries = group.entries()?;
            assert_eq!(entries.len(), 1);
            let dir = group.child(&entries.first().ok_or(BAD)?.0)?;
            let file = dir.read_path("files/first.bin")?;
            let reused = !alter;
            assert_eq!(Stamp::read(&file)? == original, reused);
            assert_eq!(sha(file)?, <[u8; 32]>::from(Sha256::digest(b"payload")));
            assert_eq!(run(&root, copy)?, pin);
            assert!(inspect(&dst, &local, &dir)?.intact());
            let remaining = unfinished(&dst, Some(&local))?;
            if interrupted && reused {
                assert_eq!(dir.identity(), stage.identity());
                assert_eq!(remaining.len(), 1);
                let (id, kind) = remaining.first().ok_or(BAD)?;
                assert_eq!(kind, "staging");
                let retained = dst.staging.child(&id.to_string())?;
                assert_eq!(retained.identity(), old_repair.identity());
                assert_eq!(Some(Inventory::scan(&retained)?), saved_inventory);
                assert_ne!(dir.child("repair")?.identity(), retained.identity());
                let review = || RetainedRepair::review(&dst, &local, *id);
                assert!(RetainedRepair::review(&dst, &local, Uuid::parse_str(job)?).is_err());
                let original = review()?;
                assert_eq!(original.files().len(), 2);
                if scenario == "save-index" {
                    let path = tmp
                        .join(name)
                        .join(".reliquary/staging")
                        .join(id.to_string());
                    let receipt = tmp.join("local").join(format!("retained-{id}.receipt"));
                    let signed = fs::read(&receipt)?;
                    fs::write(&receipt, b"wrong")?;
                    assert!(review().is_err());
                    fs::write(&receipt, signed)?;
                    assert_eq!(review()?.binding()?, original.binding()?);
                    retained.put_new("foreign", b"keep")?;
                    let host = local.local_id(false)?;
                    let tx = dst.writer(host)?;
                    assert!(original.apply(&tx, &local, Uuid::now_v7()).is_err());
                    assert_eq!(fs::read(path.join("foreign"))?, b"keep");
                    fs::remove_file(path.join("foreign"))?;
                    let stale = review()?;
                    fs::remove_file(path.join("index.bin"))?;
                    assert!(stale.apply(&tx, &local, Uuid::now_v7()).is_err());
                    let fresh = review()?;
                    assert_eq!(fresh.files().len(), 1);
                    let oversized = tmp.join(name).join(".reliquary/journal/2001-01.jsonl");
                    let file = fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&oversized)?;
                    file.set_len(64 << 20)?;
                    assert!(review()?.apply(&tx, &local, Uuid::now_v7()).is_err());
                    assert_eq!(review()?.binding()?, fresh.binding()?);
                    fs::remove_file(oversized)?;
                    drop(tx);
                    let mut prior = fresh.binding()?;
                    for phase in ["empty", "absent", "logged"] {
                        let status = Command::new(std::env::current_exe()?)
                            .args(["--exact", "disk::publish::tests::c01_c06_c07_c08_c16"])
                            .env("RLQ_WORK_FIXTURE", &tmp)
                            .env("RLQ_TEST_PUBLISH", format!("discard-{phase}"))
                            .env("RLQ_DISCARD_FIXTURE", id.to_string())
                            .status()?;
                        assert_eq!(status.code(), Some(77), "{phase}");
                        assert_eq!(path.exists(), phase == "empty");
                        assert_eq!(unfinished(&dst, Some(&local))?, remaining);
                        let next = review()?;
                        assert!(next.files().is_empty());
                        assert_ne!(next.binding()?, prior);
                        prior = next.binding()?;
                        if phase == "absent" {
                            assert!(unfinished(&dst, None)?.is_empty());
                            fs::create_dir(&path)?;
                            assert!(review().is_err());
                            fs::remove_dir(&path)?;
                            let marker = tmp
                                .join("local")
                                .join(format!("discard-{}-{id}.pending", dst.id));
                            let raw = fs::read(&marker)?;
                            fs::write(&marker, b"wrong")?;
                            assert!(review().is_err());
                            fs::write(&marker, raw)?;
                            assert!(
                                next.apply(&dst.writer(host)?, &local, Uuid::now_v7())
                                    .is_err()
                            );
                            prior = review()?.binding()?;
                        }
                    }
                    if std::env::var_os("RLQ_RETAINED_CLI_TEST").is_some() {
                        let root_path = tmp.canonicalize()?;
                        let cli = |args: &[&str]| {
                            Command::new(
                                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                    .join("../../target/debug/rlq"),
                            )
                            .env_clear()
                            .env("HOME", &root_path)
                            .env("RELIQUARY_HOME", root_path.join("local"))
                            .env("RELIQUARY_OFFLINE", "1")
                            .args(["--json", "--vault"])
                            .arg(root_path.join(name))
                            .args(args)
                            .args(["recovery", "discard-repair", &id.to_string()])
                            .stdin(std::process::Stdio::null())
                            .output()
                        };
                        let preview = cli(&["--dry-run"])?;
                        assert!(
                            preview.status.success(),
                            "{}",
                            String::from_utf8_lossy(&preview.stdout)
                        );
                        let plan: serde_json::Value = serde_json::from_slice(&preview.stdout)?;
                        assert_eq!(
                            plan.pointer("/data/files")
                                .and_then(|v| v.as_array())
                                .map(Vec::len),
                            Some(0)
                        );
                        assert_eq!(cli(&["--yes"])?.status.code(), Some(4));
                        assert!(cli(&["--yes", "--permanently"])?.status.success());
                    } else {
                        review()?.apply(&dst.writer(host)?, &local, Uuid::now_v7())?;
                    }
                    let mut phases = vec![];
                    for (month, _) in dst.journal.entries()? {
                        crate::fsx::replay(
                            io::BufReader::new(dst.journal.read(&month)?),
                            |event| {
                                if event.action == "discard_repair" && event.inputs == [*id] {
                                    if event.phase == Phase::Completed {
                                        assert_eq!(event.result, "absent");
                                    }
                                    phases.push((event.operation, event.phase));
                                }
                                Ok(())
                            },
                        )?;
                    }
                    let operation = phases.first().ok_or(BAD)?.0;
                    phases.sort_by_key(|(_, phase)| *phase == Phase::Completed);
                    assert_eq!(
                        phases,
                        [(operation, Phase::Intent), (operation, Phase::Completed)]
                    );
                    assert!(review().is_err());
                    assert!(unfinished(&dst, Some(&local))?.is_empty());
                } else if scenario == "copy-index"
                    && std::env::var("RLQ_RETAINED_GALLERY_TEST").as_deref() == Ok("1")
                {
                    let status = Command::new("python3")
                        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
                        .args(["-B", "tests/gallery_retained.py"])
                        .arg(tmp.canonicalize()?)
                        .args([name, &id.to_string()])
                        .status()?;
                    assert!(status.success());
                    assert!(unfinished(&dst, Some(&local))?.is_empty());
                } else if scenario == "copy-index"
                    && std::env::var_os("RLQ_RETAINED_CLI_TEST").is_some()
                {
                    let root_path = tmp.canonicalize()?;
                    let saved = root_path.join("review.json");
                    let binary =
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug");
                    let cli = |alias: &str,
                               mode: &str,
                               args: &[&str],
                               code: i32|
                     -> io::Result<Vec<u8>> {
                        let result = Command::new(binary.join(alias))
                            .env_clear()
                            .env("HOME", &root_path)
                            .env("RELIQUARY_HOME", root_path.join("local"))
                            .env("RELIQUARY_OFFLINE", "1")
                            .arg(mode)
                            .arg("--vault")
                            .arg(root_path.join(name))
                            .args(args)
                            .args(["recovery", "discard-repair", &id.to_string()])
                            .stdin(std::process::Stdio::null())
                            .output()?;
                        assert_eq!(
                            result.status.code(),
                            Some(code),
                            "{:?} {} {}",
                            args,
                            String::from_utf8_lossy(&result.stdout),
                            String::from_utf8_lossy(&result.stderr)
                        );
                        Ok(result.stdout)
                    };
                    let raw = cli("rlq", "--json", &["--dry-run"], 0)?;
                    let doc: serde_json::Value = serde_json::from_slice(&raw)?;
                    let plan = doc.get("data").ok_or(BAD)?;
                    assert_eq!(plan.get("permanent"), Some(&json!(true)));
                    assert_eq!(
                        plan.get("files").and_then(|v| v.as_array()).map(Vec::len),
                        Some(2)
                    );
                    let plain = String::from_utf8(cli("reliquary", "--plain", &["--dry-run"], 0)?)?;
                    assert!(plain.contains("recovery.bin") && plain.contains(&id.to_string()));
                    fs::write(&saved, serde_json::to_vec(plan)?)?;
                    cli("rlq", "--json", &["--yes"], 4)?;
                    cli("rlq", "--json", &["--permanently"], 4)?;
                    assert_eq!(Some(Inventory::scan(&retained)?), saved_inventory);
                    let apply = [
                        "--apply-plan",
                        saved.to_str().ok_or(BAD)?,
                        "--yes",
                        "--permanently",
                    ];
                    cli("reliquary", "--json", &apply, 0)?;
                    cli("rlq", "--json", &apply, 4)?;
                    assert!(unfinished(&dst, Some(&local))?.is_empty());
                }
                assert!(inspect(&dst, &local, &dir)?.intact());
            } else if reused {
                assert!(remaining.is_empty());
            } else {
                assert_eq!(
                    remaining,
                    [(records::id(job).map_err(|_| BAD)?, "staging".into())]
                );
            }
            fs::remove_dir_all(tmp)?;
        }
        Ok(())
    }
    #[test]
    #[ignore = "two-window encoder crash and independent reference require 4 GiB free"]
    fn c07_first_window() -> Test {
        use std::io::Write;
        if let Some(path) = std::env::var_os("RLQ_WINDOW_FIXTURE") {
            let root = Directory::trusted(File::open(path)?)?;
            run(&root, false)?;
            panic!("missed first recovery window")
        }
        let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
        fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let root = Directory::trusted(File::open(&tmp)?)?;
        ensure(root.available()?.1 >= 4 << 30)?;
        let local = root.mkdir("local")?;
        let key = local.identity_key(true)?;
        let host = local.local_id(true)?;
        let vault = Vault::create(&root, "a", "First", &key, b"test")?;
        let other = Vault::create(&root, "reference", "Reference", &key, b"test")?;
        let input = root.mkdir("input")?;
        let mut source = input.fresh("model.bin")?;
        for block in 0..4096 {
            source.write_all(&[(block % 251) as u8; rlq_repair::BLOCK])?;
        }
        source.write_all(b"second window with a short tail")?;
        input.finish("model.bin", source)?;
        let expected = Inventory::scan(&input)?;
        let status = Command::new(std::env::current_exe()?)
            .args([
                "--include-ignored",
                "--exact",
                "disk::publish::tests::c07_first_window",
            ])
            .env("RLQ_WINDOW_FIXTURE", &tmp)
            .env("RLQ_TEST_PUBLISH", "save-first-window")
            .status()?;
        assert_eq!(status.code(), Some(77));
        assert!(vault.models.entries()?.is_empty());
        let entries = vault.staging.entries()?;
        assert_eq!(entries.len(), 1);
        let job = &entries.first().ok_or(BAD)?.0;
        let abandoned = vault.staging.child(job)?;
        let repair = abandoned.child("repair")?;
        let prefix = repair.read("recovery.bin")?;
        let bytes = 205 * rlq_repair::BLOCK as u64;
        assert_eq!(prefix.metadata()?.len(), bytes);
        assert_eq!(repair.read("index.bin")?.metadata()?.len(), 40 + 4096 * 32);
        assert!(maybe(abandoned.read("model.json"))?.is_none());
        let old = Inventory::scan(&repair)?;
        let pin = run(&root, false)?;
        assert_eq!(run(&root, false)?, pin);
        let leftovers = unfinished(&vault, Some(&local))?;
        assert_eq!(leftovers.len(), 1);
        let (id, kind) = leftovers.first().ok_or(BAD)?;
        assert_eq!(kind, "staging");
        let retained = vault.staging.child(&id.to_string())?;
        assert_eq!(retained.identity(), repair.identity());
        let parent = vault.models.child("demo")?;
        let sealed = parent.entries()?;
        assert_eq!(sealed.len(), 1);
        let dir = parent.child(&sealed.first().ok_or(BAD)?.0)?;
        assert!(inspect(&vault, &local, &dir)?.intact());
        let reference = archive(&other, &local, host, &input, &expected, "demo")?;
        let uninterrupted = other.models.child("demo")?.child(&reference.leaf)?;
        assert_eq!(pin.content, reference.pin.content);
        for path in [
            "files/model.bin",
            "repair/recovery.bin",
            "repair/index.bin",
            "repair/index.copy.bin",
        ] {
            assert_eq!(
                sha(dir.read_path(path)?)?,
                sha(uninterrupted.read_path(path)?)?
            );
        }
        let full = dir.read_path("repair/recovery.bin")?;
        assert_eq!(full.metadata()?.len(), bytes + 2 * rlq_repair::BLOCK as u64);
        let mut first = [0; rlq_repair::BLOCK];
        let mut second = [0; rlq_repair::BLOCK];
        for offset in (0..bytes).step_by(rlq_repair::BLOCK) {
            prefix.read_exact_at(&mut first, offset)?;
            full.read_exact_at(&mut second, offset)?;
            assert!(first == second);
        }
        assert_eq!(dir.identity(), abandoned.identity());
        assert_eq!(Inventory::scan(&retained)?, old);
        assert_eq!(Inventory::scan(&input)?, expected);
        fs::remove_dir_all(tmp)?;
        Ok(())
    }

    fn stop_scan(test: &str, point: &str, wide: bool) -> Test {
        use std::io::Write;
        if let Some(path) = std::env::var_os("RLQ_SCAN_FIXTURE") {
            let root = Directory::trusted(File::open(path)?)?;
            recheck(&root)?;
            panic!("missed scan boundary");
        }
        let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
        fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let root = Directory::trusted(File::open(&tmp)?)?;
        let local = root.mkdir("local")?;
        let key = local.identity_key(true)?;
        local.local_id(true)?;
        let vault = Vault::create(&root, "a", "First", &key, b"test")?;
        let input = root.mkdir("input")?;
        let mut source = input.fresh("model.bin")?;
        for _ in 0..if wide { 4800 } else { 64 } {
            source.write_all(&[93; 65536])?;
        }
        input.finish("model.bin", source)?;
        let pin = run(&root, false)?;
        let group = vault.models.child("demo")?;
        let entries = group.entries()?;
        let leaf = &entries.first().ok_or(BAD)?.0;
        let dir = group.child(leaf)?;
        let payload = tmp.join("a/models/demo").join(leaf).join("files/model.bin");
        let file = File::options().write(true).open(&payload)?;
        file.write_all_at(&[0; 65536], 0)?;
        if wide {
            for i in 4096..4133 {
                file.write_all_at(&[0; 65536], i * 65536)?;
            }
        }
        file.sync_all()?;
        let snapshot = Inventory::scan(&dir)?;
        let name = format!("{}-{}.scan", vault.id, pin.model);
        assert!(limited(&local, &name, 4096)?.is_none());
        let status = Command::new(std::env::current_exe()?)
            .args(["--include-ignored", "--exact", test])
            .env("RLQ_SCAN_FIXTURE", &tmp)
            .env("RLQ_TEST_PUBLISH", point)
            .status()?;
        assert_eq!(status.code(), Some(77));
        assert_eq!(Inventory::scan(&dir)?, snapshot);
        let raw = limited(&local, &name, 4096)?.ok_or(BAD)?;
        let note = records::parse(&raw).map_err(|_| BAD)?;
        assert_eq!(
            note.get("scanned_windows"),
            Some(&json!(if wide { 2 } else { 1 }))
        );
        assert_eq!(note.get("full_pass"), Some(&json!(false)));
        assert_eq!(note.get("record"), Some(&json!(pin.record)));
        let check = inspect(&vault, &local, &dir)?;
        assert_eq!(check.report.damaged_blocks, if wide { 38 } else { 1 });
        assert_eq!(limited(&local, &name, 4096)?.as_ref(), Some(&raw));
        if wide {
            assert_eq!(check.report.deficit, 1);
            for _ in 0..2 {
                assert!(recheck(&root).is_err());
                assert_eq!(Inventory::scan(&dir)?, snapshot);
            }
        } else {
            let time = file.metadata()?.modified()?;
            file.write_all_at(&[0; 65536], 65536)?;
            file.set_modified(time)?;
            file.sync_all()?;
            assert!(repair(&vault, &local, local.local_id(false)?, &dir, &check).is_err());
            assert_eq!(inspect(&vault, &local, &dir)?.report.damaged_blocks, 2);
            for _ in 0..2 {
                assert!(recheck(&root)?.intact());
            }
            assert_eq!(
                limited(&local, &name, 4096)?.as_deref(),
                Some(b"done".as_slice())
            );
            assert_eq!(sha(File::open(payload)?)?, sha(input.read("model.bin")?)?);
        }
        fs::remove_dir_all(tmp)?;
        Ok(())
    }
    #[test]
    fn interrupted_scan_supersedes_an_unchanged_pass() -> Test {
        if let Some(path) = std::env::var_os("RLQ_INTERRUPTED_CHECK") {
            recheck(&Directory::trusted(File::open(path)?)?)?;
            panic!("missed scan start");
        }
        let tmp = std::env::temp_dir().join(Uuid::now_v7().to_string());
        fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let root = Directory::trusted(File::open(&tmp)?)?;
        let local = root.mkdir("local")?;
        let key = local.identity_key(true)?;
        local.local_id(true)?;
        let vault = Vault::create(&root, "a", "First", &key, b"test")?;
        root.mkdir("input")?
            .put_new("model.bin", b"still the same")?;
        let pin = run(&root, false)?;
        let group = vault.models.child("demo")?;
        let dir = group.child(&group.entries()?.first().ok_or(BAD)?.0)?;
        let status = || quick(&vault, Some(&local), &dir, pin.model);
        let before = status()?;
        assert_eq!(before.unchanged, Some(true));
        for point in ["check-start", "check-progress"] {
            let child = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "disk::publish::tests::interrupted_scan_supersedes_an_unchanged_pass",
                ])
                .env("RLQ_INTERRUPTED_CHECK", &tmp)
                .env("RLQ_TEST_PUBLISH", point)
                .status()?;
            assert_eq!(child.code(), Some(77));
            let snapshot = Inventory::scan(&local)?;
            for _ in 0..2 {
                let after = status()?;
                assert!(after.incomplete_scan);
                assert_eq!(after.unchanged, None);
                assert_eq!(after.last_full, before.last_full);
                assert!(inspect(&vault, &local, &dir)?.intact());
            }
            assert_eq!(snapshot, Inventory::scan(&local)?);
        }
        assert!(recheck(&root)?.intact());
        assert!(!status()?.incomplete_scan);
        assert_eq!(status()?.unchanged, Some(true));
        fs::remove_dir_all(tmp)?;
        Ok(())
    }

    #[test]
    fn c11_progress() -> Test {
        stop_scan(
            "disk::publish::tests::c11_progress",
            "check-progress",
            false,
        )
    }
    #[test]
    #[ignore = "release disk preflight, 300 MiB and a second window"]
    fn c12_last_window() -> Test {
        stop_scan(
            "disk::publish::tests::c12_last_window",
            "check-deficit",
            true,
        )
    }
}
