//! Connected inventory and optional full inspection. No profile or trust decisions.
use super::*;
mod engines;
pub use engines::{EngineSnapshot, engine_folders};

#[cfg(unix)]
type Location = (crate::fsx::Object, crate::fsx::Object);
#[cfg(windows)]
type Location = Vec<crate::fsx::windows_read::Id>;

fn location(group: &Directory, dir: &Directory) -> Location {
    #[cfg(unix)]
    {
        (group.identity(), dir.identity())
    }
    #[cfg(windows)]
    {
        // The Windows identity already includes every ancestor.
        let _ = group;
        dir.identity().to_vec()
    }
}

#[derive(PartialEq, Eq)]
pub struct ListedRecord {
    pub pin: Pin,
    pub summary: records::FileSummary,
    pub slug: String,
    pub bytes: u64,
    pub location: String,
    pub altered: bool,
    observed: Location,
    metadata: Vec<Option<Stamp>>,
}

/// Only parsed header facts leave the read-only tree. These are not proof of integrity.
pub struct HeaderView<'a>(&'a Tree<'a>);

impl HeaderView<'_> {
    pub fn gguf(&self, path: &str, size: u64) -> Result<(rlq_model::Facts, BTreeSet<String>)> {
        ensure(path.starts_with("files/") && path.to_ascii_lowercase().ends_with(".gguf"))?;
        let expected = self.0.files.get(path).ok_or(BAD)?;
        ensure(expected.len == size)?;
        let file = self.0.dir.read_path(path)?;
        ensure(Stamp::read(&file)? == *expected)?;
        let header =
            rlq_model::gguf_named(&file).map_err(|_| Failure::io(io::ErrorKind::Unsupported))?;
        ensure(Stamp::read(&file)? == *expected)?;
        Ok(header)
    }
}

/// Authenticated bytes only. No claim about installation or execution.
pub struct KitContents {
    pub targets: Vec<String>,
    pub archive_sha256: String,
    pub archive_bytes: u64,
}

struct Drive {
    path: std::path::PathBuf,
    root: Directory,
    control: Directory,
    descriptor: (Stamp, Vec<u8>),
    writer: Option<(Stamp, Vec<u8>)>,
    journal: Option<Directory>,
    activity: Vec<(String, Stamp)>,
    public_key: String,
    id: uuid::Uuid,
}

/// Only immediate counts leave the portable reader. A staging name
/// provides no evidence of who created it or whether a retry is safe.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct StagingReport {
    pub folders: usize,
    pub files: usize,
    pub incomplete: bool,
}

pub struct Connected {
    drive: Drive,
    models: Directory,
    groups: Vec<(String, bool)>,
    signer: String,
    records: Vec<ListedRecord>,
}

/// Inspect recovery media even when the models subtree is unusable.
pub struct RecoveryInventory {
    drive: Drive,
    recovery: Directory,
    ids: Vec<String>,
}

fn writer(control: &Directory) -> Result<Option<(Stamp, Vec<u8>)>> {
    let Some(file) = maybe(control.read("lock"))? else {
        return Ok(None);
    };
    let stamp = Stamp::read(&file)?;
    ensure(stamp.len > 0)?;
    Ok(Some((
        stamp,
        crate::proof::read_bounded(&file, stamp, 4096)?,
    )))
}

fn activity(journal: Option<&Directory>) -> Result<Vec<(String, Stamp)>> {
    let Some(dir) = journal else {
        return Ok(Vec::new());
    };
    let names = dir.entries()?;
    ensure(names.len() <= 1024)?;
    names
        .into_iter()
        .map(|(name, is_dir)| {
            ensure(!is_dir)?;
            let stamp = Stamp::read(&dir.read(&name)?)?;
            Ok((name, stamp))
        })
        .collect()
}

impl Drive {
    fn open(path: &std::path::Path) -> Result<Self> {
        let root = Directory::absolute(path)?;
        let control = root.child(".reliquary")?;

        let writer = writer(&control)?;
        let journal = maybe(control.child("journal"))?;
        let activity = activity(journal.as_ref())?;
        let descriptor = control.read("vault.json")?;
        let stamp = Stamp::read(&descriptor)?;
        let raw = crate::proof::read_bounded(&descriptor, stamp, 65536)?;
        let vault = records::vault(&raw).map_err(|fault| match fault {
            records::Fault::Incompatible => Failure::io(io::ErrorKind::Unsupported),
            _ => BAD,
        })?;
        let field = |name: &str| vault.get(name).and_then(|v| v.as_str()).ok_or(BAD);
        let id = records::id(field("vault_id")?).map_err(|_| BAD)?;
        let key = field("public_key")?;
        ensure(Stamp::read(&descriptor)? == stamp)?;
        Ok(Self {
            path: path.into(),
            root,
            control,
            descriptor: (stamp, raw),
            writer,
            journal,
            activity,
            id,
            public_key: key.into(),
        })
    }

    fn verify(&self) -> Result<()> {
        let root = Directory::absolute(&self.path)?;
        let control = root.child(".reliquary")?;
        ensure(
            root.identity() == self.root.identity()
                && control.identity() == self.control.identity(),
        )?;
        let journal = maybe(control.child("journal"))?;
        ensure(
            self.journal.as_ref().map(Directory::identity)
                == journal.as_ref().map(Directory::identity)
                && activity(journal.as_ref())? == self.activity
                && writer(&control)? == self.writer,
        )?;
        let descriptor = control.read("vault.json")?;
        let stamp = Stamp::read(&descriptor)?;
        ensure(
            stamp == self.descriptor.0
                && crate::proof::read_bounded(&descriptor, stamp, 65536)? == self.descriptor.1,
        )
    }
}

impl RecoveryInventory {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let drive = Drive::open(path)?;
        let recovery = drive.root.child("recovery")?;
        let ids = crate::kit::installed_ids(&recovery)?;
        let inventory = Self {
            drive,
            recovery,
            ids,
        };
        inventory.verify()?;
        Ok(inventory)
    }
    pub fn ids(&self) -> &[String] {
        &self.ids
    }
    fn verify(&self) -> Result<()> {
        self.drive.verify()?;
        let current = self.drive.root.child("recovery")?;
        ensure(
            current.identity() == self.recovery.identity()
                && crate::kit::installed_ids(&current)? == self.ids,
        )
    }
    pub fn verify_kit(&self, id: &str, key: &str) -> Result<KitContents> {
        ensure(self.ids.iter().any(|listed| listed == id))?;
        self.verify()?;
        let media = crate::kit::Media::verify_installed(&self.recovery, id, key)?;
        self.verify()?;
        media.recheck_installed(&self.recovery)?;
        Ok(KitContents {
            targets: media.targets().to_vec(),
            archive_sha256: media.archive_sha256().to_owned(),
            archive_bytes: media.archive_bytes(),
        })
    }
}

impl Connected {
    /// Read-only evidence about a CLI transaction in this captured inventory.
    /// An absent operation differs from a missing or inconsistent journal.
    /// A reported phase never establishes a seal or authorises a write.
    pub fn review_phase(
        &self,
        host: uuid::Uuid,
        job: uuid::Uuid,
        action: &str,
    ) -> Result<Option<crate::fsx::Phase>> {
        let mut review = crate::fsx::TransactionReview::new(self.drive.id, host, job, action, None);
        self.visit_journal(|name, event| review.visit(name, event))?;
        review.finish()
    }

    fn visit_journal(
        &self,
        visit: impl FnMut(&str, crate::fsx::Event) -> Result<()>,
    ) -> Result<()> {
        self.verify()?;
        let journal = self.drive.journal.as_ref().ok_or(BAD)?;
        journal.replay_captured(&self.drive.activity, visit, || self.verify())
    }

    /// Visit one model or the complete inventory with a single pair of
    /// generation checks. Discard all estimates if the visit fails.
    pub fn visit_headers<E: From<Failure>>(
        &self,
        selected: Option<&str>,
        visit: impl FnMut(
            &ListedRecord,
            &records::Manifest,
            HeaderView<'_>,
        ) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.visit_headers_checked(selected, visit, || Ok(()))
    }

    /// Revalidate additional evidence after every header has been visited
    /// and before rechecking the held payload fingerprints, even on an empty drive.
    pub fn visit_headers_checked<E: From<Failure>>(
        &self,
        selected: Option<&str>,
        mut visit: impl FnMut(
            &ListedRecord,
            &records::Manifest,
            HeaderView<'_>,
        ) -> std::result::Result<(), E>,
        recheck: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.verify()?;
        let mut snapshots = Vec::new();
        for entry in &self.records {
            if selected.is_some_and(|id| id != entry.pin.model.to_string()) {
                continue;
            }
            let (slug, leaf) = entry.location.split_once('/').ok_or(BAD)?;
            let group = self.models.child(slug)?;
            let dir = group.child(leaf)?;
            ensure(location(&group, &dir) == entry.observed)?;
            let (reference, replicas) =
                read_reference(&dir, entry.pin.vault, &self.drive.public_key, None)?;
            ensure(
                !entry.altered
                    && !replicas.contains(&Replica::Altered)
                    && reference.pin() == &entry.pin
                    && observations(&dir)? == entry.metadata,
            )?;
            let tree = Tree::open(&dir)?;
            snapshots.push((entry, tree.fingerprint(&entry.metadata)?));
            visit(entry, reference.manifest(), HeaderView(&tree))?;
            tree.stable()?;
            ensure(observations(&dir)? == entry.metadata)?;
        }
        ensure(selected.is_none() || !snapshots.is_empty())?;
        recheck()?;
        // Inventory verification alone covers the records and directories.
        // Recheck payload stamps too, including models visited before the
        // last callback. No weight contents are read by this pass.
        for (entry, expected) in snapshots {
            ensure(self.fingerprint(entry)? == expected)?;
        }
        self.verify()?;
        Ok(())
    }
    pub fn records(&self) -> &[ListedRecord] {
        &self.records
    }
    pub fn signer(&self) -> &str {
        &self.signer
    }
    // Selection by name and duplicate-ID refusal depend on all records,
    // including siblings whose payloads are never opened by this check.
    fn verify_inventory(&self) -> Result<()> {
        ensure(self.models.entries()? == self.groups)?;
        let mut records = self.records.iter();
        for (name, _) in &self.groups {
            let group = self.models.child(name)?;
            let leaves = group.entries()?;
            for (leaf, folder) in &leaves {
                let entry = records.next().ok_or(BAD)?;
                ensure(*folder && entry.location == format!("{name}/{leaf}"))?;
                let dir = group.child(leaf)?;
                ensure(
                    location(&group, &dir) == entry.observed
                        && observations(&dir)? == entry.metadata
                        && group.child(leaf)?.identity() == dir.identity(),
                )?;
            }
            ensure(
                self.models.child(name)?.identity() == group.identity()
                    && group.entries()? == leaves,
            )?;
        }
        ensure(records.next().is_none() && self.models.entries()? == self.groups)
    }
    pub fn verify(&self) -> Result<()> {
        self.verify_inventory()?;
        self.drive.verify()?;
        ensure(self.drive.root.child("models")?.identity() == self.models.identity())
    }
    pub fn staging_report(&self) -> Result<StagingReport> {
        self.inspect_staging(|| Ok(()))
    }

    fn inspect_staging(
        &self,
        before_recheck: impl FnOnce() -> Result<()>,
    ) -> Result<StagingReport> {
        self.drive.verify()?;
        let open = || maybe(self.drive.control.child("staging"));
        let staging = open()?;
        let members = staging
            .as_ref()
            .map(Directory::staging_members)
            .transpose()?;
        before_recheck()?;
        let current = open()?;
        ensure(
            staging.as_ref().map(Directory::identity) == current.as_ref().map(Directory::identity),
        )?;
        ensure(
            members
                == current
                    .as_ref()
                    .map(Directory::staging_members)
                    .transpose()?,
        )?;
        self.verify()?;
        let incomplete = members.is_none();
        let members = members.unwrap_or_default();
        let folders = members.iter().filter(|(_, folder, _)| *folder).count();
        Ok(StagingReport {
            folders,
            files: members.len() - folders,
            incomplete,
        })
    }

    pub fn journal_health(&self) -> Result<crate::fsx::JournalHealth> {
        let report = match &self.drive.journal {
            Some(dir) => dir.journal_health(),
            None => crate::fsx::JournalHealth {
                incomplete: true,
                ..Default::default()
            },
        };
        self.verify()?;
        Ok(report)
    }
    pub fn inspect(&self, id: &str) -> Result<Check> {
        self.selected(id, |entry, _, path| Self::read_check(entry, path))
    }
    /// Use an independent, digest-pinned export for one exact signed record.
    /// The vault supplies the location only and never grants trust.
    pub fn verify_evidence(
        &self,
        id: &str,
        evidence: &std::path::Path,
        expected: &str,
        donors: &[&std::path::Path],
        trial: bool,
    ) -> Result<donors::RecoveryTest> {
        self.verify_evidence_with_vaults(id, evidence, expected, donors, &[], trial)
    }

    /// Resolve the same signed UUID independently in each donor inventory.
    /// Keep all descriptors and selections alive until the last recheck.
    pub fn verify_evidence_with_vaults(
        &self,
        id: &str,
        evidence: &std::path::Path,
        expected: &str,
        donors: &[&std::path::Path],
        vaults: &[Connected],
        trial: bool,
    ) -> Result<donors::RecoveryTest> {
        ensure(donors.len().saturating_add(vaults.len()) <= 32)?;
        self.selected(id, |entry, dir, path| {
            let recheck = || {
                for vault in vaults {
                    vault.verify()?;
                }
                self.verify()
            };
            let mut held = Vec::new();
            for vault in vaults {
                vault.verify()?;
                let peer = vault
                    .records
                    .iter()
                    .find(|e| e.pin.model.to_string() == id)
                    .ok_or(Failure::io(io::ErrorKind::NotFound))?;
                let (folder, name) = vault.read_entry(peer, |_, dir, path| {
                    let held = Directory::absolute(path)?;
                    ensure(held.identity() == dir.identity())?;
                    Ok((held, path.to_owned()))
                })?;
                held.push((&vault.drive.root, &peer.pin, folder, name));
            }
            let mut selected = vec![donors::Selected {
                vault: &self.drive.root,
                model: dir,
                pin: &entry.pin,
            }];
            let mut paths = Vec::new();
            for (vault, pin, model, name) in &held {
                selected.push(donors::Selected { vault, model, pin });
                paths.push(name.as_path());
            }
            paths.extend_from_slice(donors);
            let report =
                donors::verify_group(path, evidence, expected, &paths, trial, &selected, recheck)?;
            for vault in vaults {
                vault.verify()?;
            }
            Ok(report)
        })
    }
    fn read_check(entry: &ListedRecord, path: &std::path::Path) -> Result<Check> {
        let check = inspect_model(path)?;
        ensure(check.pin == entry.pin)?;
        Ok(check)
    }
    /// Callbacks are provisional. Only the returned IDs passed integrity and
    /// the final file stamp check. Individual read errors exclude one ID.
    /// An inventory or vault generation change invalidates the entire visit.
    pub fn visit_checks(
        &self,
        mut visit: impl FnMut(&ListedRecord, Result<Check>),
    ) -> Result<BTreeSet<String>> {
        self.verify()?;
        let mut candidates = Vec::new();
        for entry in &self.records {
            let result = self.fingerprint(entry).and_then(|expected| {
                let check = self.bound_check(entry, expected)?;
                if !entry.altered && check.integrity_matches() {
                    candidates.push((entry, expected));
                }
                Ok(check)
            });
            visit(entry, result);
        }
        let mut matches = BTreeSet::new();
        for (entry, expected) in candidates {
            if self
                .fingerprint(entry)
                .is_ok_and(|current| current == expected)
            {
                matches.insert(entry.pin.model.to_string());
            }
        }
        self.verify()?;
        Ok(matches)
    }
    fn bound_check(&self, entry: &ListedRecord, expected: blake3::Hash) -> Result<Check> {
        let check = self.read_entry(entry, |_, _, path| {
            inspect_model_inner(path, Some(expected))
        })?;
        ensure(check.pin == entry.pin && !check.report.identity_confirmed)?;
        Ok(check)
    }
    fn fingerprint(&self, entry: &ListedRecord) -> Result<blake3::Hash> {
        self.read_entry(entry, |entry, dir, _| {
            ensure(observations(dir)? == entry.metadata)?;
            let tree = Tree::open(dir)?;
            let digest = tree.fingerprint(&entry.metadata)?;
            tree.stable()?;
            ensure(observations(dir)? == entry.metadata)?;
            Ok(digest)
        })
    }
    /// Bind every full read to the same file stamps before and after the entire
    /// visit. Discard all provisional results if any read or recheck fails.
    pub fn visit_stable_checks(&self, mut visit: impl FnMut(&ListedRecord, Check)) -> Result<()> {
        self.verify()?;
        let snapshots = self
            .records
            .iter()
            .map(|entry| self.fingerprint(entry))
            .collect::<Result<Vec<_>>>()?;
        self.verify()?;
        for (entry, &expected) in self.records.iter().zip(&snapshots) {
            visit(entry, self.bound_check(entry, expected)?);
        }
        for (entry, expected) in self.records.iter().zip(snapshots) {
            ensure(self.fingerprint(entry)? == expected)?;
        }
        self.verify()
    }
    /// List only the bounded recovery kit identifiers, never archive contents.
    pub fn recovery_ids(&self) -> Result<Vec<String>> {
        crate::kit::installed_ids(&self.drive.root.child("recovery")?)
    }
    /// Check file presence and lengths only. There is no trusted baseline.
    pub fn quick_complete(&self, id: &str) -> Result<bool> {
        self.selected(id, |entry, dir, _| {
            let (reference, replicas) =
                read_reference(dir, entry.pin.vault, &self.drive.public_key, None)?;
            ensure(reference.pin() == &entry.pin)?;
            let tree = Tree::open(dir)?;
            let complete = quick_complete(dir, &entry.metadata, &reference, replicas, &tree)?;
            tree.stable()?;
            Ok(complete)
        })
    }
    fn selected<T>(
        &self,
        id: &str,
        read: impl FnOnce(&ListedRecord, &Directory, &std::path::Path) -> Result<T>,
    ) -> Result<T> {
        self.verify()?;
        let entry = self
            .records
            .iter()
            .find(|r| r.pin.model.to_string() == id)
            .ok_or(BAD)?;
        let result = self.read_entry(entry, read)?;
        self.verify()?;
        Ok(result)
    }
    fn read_entry<T>(
        &self,
        entry: &ListedRecord,
        read: impl FnOnce(&ListedRecord, &Directory, &std::path::Path) -> Result<T>,
    ) -> Result<T> {
        let (slug, leaf) = entry.location.split_once('/').ok_or(BAD)?;
        let group = self.models.child(slug)?;
        let dir = group.child(leaf)?;
        ensure(location(&group, &dir) == entry.observed)?;
        let path = self.drive.path.join("models").join(slug).join(leaf);
        ensure(Directory::absolute(&path)?.identity() == dir.identity())?;
        let check = read(entry, &dir, &path)?;
        let current = self.models.child(slug)?;
        ensure(
            Directory::absolute(&path)?.identity() == dir.identity()
                && location(&current, &current.child(leaf)?) == entry.observed,
        )?;
        Ok(check)
    }
}

pub fn inventory_unconfirmed(path: &std::path::Path) -> Result<Connected> {
    let drive = Drive::open(path)?;
    let models = drive.root.child("models")?;
    let id = drive.id;
    let key = &drive.public_key;
    let signer = records::digest(records::public(key).map_err(|_| BAD)?.as_bytes());
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    let groups = models.entries()?;
    for (name, folder) in &groups {
        ensure(*folder)?;
        let group = models.child(name)?;
        let leaves = group.entries()?;
        for (leaf, is_dir) in &leaves {
            ensure(*is_dir && out.len() < 100_000)?;
            let dir = group.child(leaf)?;
            let before = observations(&dir)?;
            let (reference, replicas) = read_reference(&dir, id, key, None)?;
            ensure(ids.insert(reference.pin().model))?;
            let manifest = &reference.manifest().data;
            let slug = manifest.get("slug").and_then(|v| v.as_str()).ok_or(BAD)?;
            let bytes = manifest
                .get("total_bytes")
                .and_then(|v| v.as_u64())
                .ok_or(BAD)?;
            let current = group.child(leaf)?;
            ensure(current.identity() == dir.identity() && observations(&current)? == before)?;
            out.push(ListedRecord {
                summary: reference.manifest().file_summary().map_err(|_| BAD)?,
                observed: location(&group, &dir),
                metadata: before,
                altered: replicas.contains(&Replica::Altered),
                pin: reference.pin().clone(),
                slug: slug.into(),
                bytes,
                location: format!("{name}/{leaf}"),
            });
        }
        let current = models.child(name)?;
        ensure(current.identity() == group.identity() && current.entries()? == leaves)?;
    }
    let observed = Connected {
        drive,
        models,
        groups,
        signer,
        records: out,
    };
    observed.verify()?;
    Ok(observed)
}

#[cfg(all(test, unix))]
#[test]
fn portable_replay_rechecks_earlier_months_and_writer() -> Result<()> {
    use crate::fsx::{Event, Phase};
    use uuid::Uuid;
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let key = root.mkdir("profile")?.identity_key(true)?;
    let vault = crate::layout::Vault::create(&root, "drive", "Test", &key, b"fixture")?;
    let mut event = Event {
        time: "2020-01-01T00:00:00Z".into(),
        operation: Uuid::now_v7(),
        phase: Phase::Intent,
        host: Uuid::now_v7(),
        action: "save".into(),
        summary: "save".into(),
        caller: "cli".into(),
        inputs: vec![vault.id],
        result: "pending".into(),
        undo: None,
    };
    let control = root.child("drive")?.child(".reliquary")?;
    let journal = control.child("journal")?;
    let first = event.month()?;
    journal.put_new(&first, event.line()?.as_bytes())?;
    root.put_new("duplicate", event.line()?.as_bytes())?;
    event.time = "2020-02-01T00:00:00Z".into();
    event.phase = Phase::Prepared;
    let second = event.month()?;
    journal.put_new(&second, event.line()?.as_bytes())?;
    let path = tmp.join(name);
    let drive = path.join("drive");
    for replace_month in [true, false] {
        let held = inventory_unconfirmed(&drive)?;
        assert_eq!(
            held.review_phase(event.host, event.operation, "save")?,
            Some(Phase::Prepared)
        );
        let mut changed = false;
        let result = held.visit_journal(|month, _| {
            if month == second {
                if replace_month {
                    std::fs::rename(
                        path.join("duplicate"),
                        drive.join(".reliquary/journal").join(&first),
                    )?;
                } else {
                    control.put_new("lock", b"new writer")?;
                }
                changed = true;
            }
            Ok(())
        });
        assert!(changed && result.is_err());
    }
    std::fs::remove_dir_all(path)?;
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn portable_staging_rechecks_members_and_parent() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = uuid::Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let key = root.mkdir("profile")?.identity_key(true)?;
    crate::layout::Vault::create(&root, "drive", "Test", &key, b"fixture")?;
    let path = tmp.join(name);
    let drive = path.join("drive");
    let staging = drive.join(".reliquary/staging");
    let leaf = staging.join("part");
    std::fs::write(&leaf, b"inert")?;
    let held = inventory_unconfirmed(&drive)?;
    assert_eq!(held.staging_report()?.files, 1);
    assert!(
        held.inspect_staging(|| {
            std::fs::rename(&leaf, path.join("old"))?;
            std::fs::write(&leaf, b"inert")?;
            Ok(())
        })
        .is_err()
    );
    let held = inventory_unconfirmed(&drive)?;
    assert!(
        held.inspect_staging(|| {
            std::fs::rename(&staging, path.join("held"))?;
            std::fs::create_dir(&staging)?;
            std::fs::rename(path.join("held/part"), &leaf)?;
            Ok(())
        })
        .is_err()
    );
    std::fs::remove_dir_all(path)?;
    Ok(())
}
