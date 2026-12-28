//! Internal transaction building blocks. Callers supply the approved parent
//! and keep the writer lock for the full interval from intent through completion.
use crate::{
    fsx::{Directory, Event, Failure, Phase, Writer},
    paths,
    records::{self, Identity},
};
use std::io::{self, Read};
use uuid::Uuid;
mod generation;
pub use generation::Generation;
type Result<T> = std::result::Result<T, Failure>;
const INVALID: Failure = Failure::io(io::ErrorKind::InvalidData);

pub struct Vault {
    pub id: Uuid,
    pub label: Option<String>,
    reader_version: u64,
    record_digest: String,
    pub root: Directory,
    pub models: Directory,
    pub recovery: Directory,
    pub control: Directory,
    pub staging: Directory,
    pub trash: Directory,
    pub state: Directory,
    pub journal: Directory,
    pub public_key: String,
}

impl Vault {
    /// Bootstrap exclusively under an existing approved parent. A failed bootstrap
    /// is never resumed just because a directory of the same name already exists.
    pub fn create(
        parent: &Directory,
        leaf: &str,
        name: &str,
        identity: &Identity,
        start_here: &[u8],
    ) -> Result<Self> {
        if !paths::component(leaf) || !paths::component(name) || start_here.is_empty() {
            return Err(INVALID);
        }
        parent.require_vault_mount()?;
        let _guard = parent.creation_lock()?;
        let root = parent.mkdir(leaf)?.into_vault();
        root.controlled()?;
        let control = root.mkdir(".reliquary")?;
        control.controlled()?;
        for dir in ["state", "journal", "staging", "trash"] {
            control.mkdir(dir)?.controlled()?;
        }
        for dir in ["models", "recovery", "reliquary"] {
            root.mkdir(dir)?.controlled()?;
        }
        let data = serde_json::json!({"format":1,"vault_id":Uuid::now_v7(),"name":name,
 "created_at":jiff::Timestamp::now().to_string(),"public_key":identity.public_key(),
 "also_trusted":[],"min_reader":1});
        let recovery = root.child("recovery")?;
        recovery.put_new(
            "README.txt",
            include_bytes!("../../../locales/en/recovery.txt"),
        )?;
        recovery.put_new(
            "VERIFY-WINDOWS.txt",
            include_bytes!("../../../locales/en/verify-windows.txt"),
        )?;
        root.put_new("START-HERE.txt", start_here)?;
        control.put_new("vault.json", data.to_string().as_bytes())?;
        Self::open(root)
    }

    pub fn open(root: Directory) -> Result<Self> {
        let root = root.into_vault();
        let control = root.child(".reliquary")?;
        let mut buf = Vec::new();
        control
            .read("vault.json")?
            .take(65537)
            .read_to_end(&mut buf)?;
        if buf.len() > 65536 {
            return Err(INVALID);
        }
        let raw = records::parse(&buf).map_err(|_| INVALID)?;
        let reader_version = raw
            .get("min_reader")
            .and_then(serde_json::Value::as_u64)
            .ok_or(INVALID)?;
        let v = if reader_version > 1 {
            raw
        } else {
            records::vault(&buf).map_err(|_| INVALID)?
        };
        let field = |name: &str| {
            v.get(name)
                .and_then(serde_json::Value::as_str)
                .ok_or(INVALID)
        };
        let id = records::id(field("vault_id")?).map_err(|_| INVALID)?;
        Ok(Self {
            id,
            reader_version,
            label: v.get("name").and_then(|s| s.as_str()).map(str::to_owned),
            record_digest: records::digest(&buf),
            public_key: field("public_key")?.into(),
            models: root.child("models")?,
            recovery: root.child("recovery")?,
            root,
            staging: control.child("staging")?,
            trash: control.child("trash")?,
            state: control.child("state")?,
            journal: control.child("journal")?,
            control,
        })
    }

    pub fn descriptor_digest(&self) -> &str {
        &self.record_digest
    }
    pub fn needs_upgrade(&self) -> bool {
        self.reader_version > 1
    }
    pub fn unchanged(&self) -> Result<()> {
        let mut buf = Vec::new();
        self.control
            .read("vault.json")?
            .take(65537)
            .read_to_end(&mut buf)?;
        if records::digest(&buf) != self.record_digest {
            return Err(INVALID);
        }
        Ok(())
    }
    fn check_writer_layout(&self) -> Result<()> {
        self.root.require_vault_mount()?;
        for dir in [
            &self.root,
            &self.control,
            &self.models,
            &self.recovery,
            &self.staging,
            &self.trash,
            &self.state,
            &self.journal,
        ] {
            dir.writer_folder()?;
        }
        self.unchanged()
    }
    /// Read-only preflight. Neither creates files nor attempts to acquire a lock.
    pub fn preflight_writer(&self) -> Result<()> {
        if self.needs_upgrade() {
            return Err(Failure::io(io::ErrorKind::Unsupported));
        }
        self.check_writer_layout()?;
        self.control.existing_writer_file("lock")?;
        let now = jiff::Timestamp::now().to_string();
        let month = now.get(..7).ok_or(INVALID)?;
        self.journal
            .existing_writer_file(&format!("{month}.jsonl"))?;
        self.unchanged()
    }
    pub fn writer(&self, host: Uuid) -> Result<Transaction<'_>> {
        self.guarded_writer(host, &|| Ok(()))
    }
    pub fn guarded_writer<'a>(
        &'a self,
        host: Uuid,
        authority: &'a dyn Fn() -> Result<()>,
    ) -> Result<Transaction<'a>> {
        self.preflight_writer()?;
        authority()?;
        let guard = self.control.vault_lock(host)?;
        self.check_writer_layout()?;
        authority()?;
        Ok(Transaction {
            authority,
            vault: self,
            guard,
            host,
        })
    }
}

pub struct Transaction<'a> {
    authority: &'a dyn Fn() -> Result<()>,
    vault: &'a Vault,
    guard: Writer<'a>,
    host: Uuid,
}

impl Transaction<'_> {
    pub(crate) fn vault(&self) -> &Vault {
        self.vault
    }
    pub(crate) fn staging_identity(&self) -> crate::fsx::Object {
        self.vault.staging.identity()
    }
    pub(crate) fn runtime_staging(&self, root: &Directory) -> Result<&Directory> {
        self.verify()?;
        let versions = self.vault.root.child("engines")?.child("llama.cpp")?;
        if root.identity() == versions.identity() {
            return Err(INVALID);
        }
        root.belongs_to(&versions)?;
        self.vault.staging.require_local_write()?;
        Ok(&self.vault.staging)
    }
    pub fn event(&self, operation: Uuid, phase: Phase) -> Result<()> {
        self.record(operation, phase, "save")
    }
    pub fn record(&self, operation: Uuid, phase: Phase, action: &str) -> Result<()> {
        self.vault.check_writer_layout()?;
        (self.authority)()?;
        self.guard.append(
            &self.vault.journal,
            &Event {
                time: jiff::Timestamp::now().to_string(),
                operation,
                host: self.host,
                phase,
                action: action.into(),
                summary: action.into(),
                caller: "cli".into(),
                inputs: vec![self.vault.id],
                result: if phase == Phase::Completed {
                    "complete"
                } else {
                    "pending"
                }
                .into(),
                undo: None,
            },
        )
    }
    /// Detect already recorded facts on publication retry only. The caller
    /// must independently verify the private receipt, location and seal.
    /// A clock adjustment can put adjacent events in different months.
    pub(crate) fn publication_phase(&self, job: Uuid, action: &str) -> Result<Option<Phase>> {
        self.verify()?;
        let phase = self.vault.review_phase(self.host, job, action)?;
        self.verify()?;
        Ok(phase)
    }
}
impl Vault {
    pub(crate) fn review_phase(
        &self,
        host: Uuid,
        job: Uuid,
        action: &str,
    ) -> Result<Option<Phase>> {
        self.operation_phase(host, job, action, None)
    }
    pub(crate) fn discard_phase(
        &self,
        host: Uuid,
        operation: Uuid,
        staging: Uuid,
    ) -> Result<Option<Phase>> {
        self.operation_phase(host, operation, "discard_repair", Some(staging))
    }
    fn operation_phase(
        &self,
        host: Uuid,
        job: Uuid,
        action: &str,
        retained: Option<Uuid>,
    ) -> Result<Option<Phase>> {
        use crate::fsx::{Stamp, replay};
        self.unchanged()?;
        let journal = &self.journal;
        journal.controlled()?;
        let files = journal.entries()?;
        let order: &[Phase] = if retained.is_some() {
            &[Phase::Intent, Phase::Completed]
        } else {
            &[
                Phase::Intent,
                Phase::Prepared,
                Phase::Promoted,
                Phase::Completed,
            ]
        };
        let mut seen = std::collections::BTreeSet::new();
        for (name, directory) in &files {
            if !name.ends_with(".jsonl") {
                continue;
            }
            if *directory {
                return Err(INVALID);
            }
            let file = journal.read(name)?;
            let stamp = Stamp::read(&file)?;
            let mut previous = None;
            let torn = replay(io::BufReader::new((&file).take(stamp.len)), |e| {
                if e.month()? != *name {
                    return Err(INVALID);
                }
                if e.operation != job {
                    return Ok(());
                }
                let valid_result = match (e.phase, retained) {
                    (Phase::Completed, Some(_)) => {
                        matches!(e.result.as_str(), "discarded" | "absent")
                    }
                    (Phase::Completed, None) => e.result == "complete",
                    _ => e.result == "pending",
                };
                let index = order.iter().position(|p| *p == e.phase).ok_or(INVALID)?;
                if e.host != host
                    || e.action != action
                    || e.inputs != [retained.unwrap_or(self.id)]
                    || e.summary != action
                    || !valid_result
                    || e.undo.is_some()
                    || e.caller != "cli"
                    || previous.is_some_and(|prev| prev >= index)
                    || !seen.insert(index)
                {
                    return Err(INVALID);
                }
                previous = Some(index);
                Ok(())
            })?;
            // Ignore an incomplete final line as evidence. Never promote
            // into a journal month that cannot safely accept another line.
            if torn && jiff::Timestamp::now().to_string().get(..7) == name.get(..7) {
                return Err(INVALID);
            }
            if Stamp::read(&file)? != stamp || Stamp::read(&journal.read(name)?)? != stamp {
                return Err(INVALID);
            }
        }
        self.unchanged()?;
        if files != journal.entries()? {
            return Err(INVALID);
        }
        if !seen.iter().copied().eq(0..seen.len()) {
            return Err(INVALID);
        }
        Ok(seen.last().and_then(|i| order.get(*i)).copied())
    }
}
impl Transaction<'_> {
    pub fn begin(&self) -> Result<(Uuid, Directory)> {
        let job = Uuid::now_v7();
        self.event(job, Phase::Intent)?;
        let stage = self.vault.staging.mkdir(&job.to_string())?;
        Ok((job, stage))
    }
    /// Reconciliation consults actual identities, never strings in the journal.
    pub fn locate(&self, job: Uuid, dest: &Directory, leaf: &str) -> Result<Location> {
        self.guard.verify()?;
        fn exists(result: Result<Directory>) -> Result<bool> {
            match result {
                Ok(_) => Ok(true),
                Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(false),
                Err(e) => Err(e),
            }
        }
        match (
            exists(self.vault.staging.child(&job.to_string()))?,
            exists(dest.child(leaf))?,
        ) {
            (true, false) => Ok(Location::Staged),
            (false, true) => Ok(Location::NeedsAuthentication),
            _ => Err(INVALID),
        }
    }
}
#[derive(Debug, PartialEq)]
pub enum Location {
    Staged,
    NeedsAuthentication,
}

impl Transaction<'_> {
    pub fn verify(&self) -> Result<()> {
        self.guard.verify()?;
        self.vault.unchanged()?;
        (self.authority)()
    }
    pub(crate) fn repair_event(&self, operation: Uuid, phase: Phase, model: Uuid) -> Result<()> {
        self.model_event(operation, phase, model, ("check", "repair", "repaired"))
    }
    pub(crate) fn discard_event(&self, operation: Uuid, phase: Phase, model: Uuid) -> Result<()> {
        self.model_event(
            operation,
            phase,
            model,
            ("discard_tails", "discard_tails", "discarded"),
        )
    }
    pub(crate) fn retained_event(
        &self,
        operation: Uuid,
        phase: Phase,
        staging: Uuid,
        absent: bool,
    ) -> Result<()> {
        self.model_event(
            operation,
            phase,
            staging,
            (
                "discard_repair",
                "discard_repair",
                if absent { "absent" } else { "discarded" },
            ),
        )
    }
    fn model_event(
        &self,
        operation: Uuid,
        phase: Phase,
        model: Uuid,
        (action, summary, completed): (&str, &str, &str),
    ) -> Result<()> {
        self.verify()?;
        self.guard.append(
            &self.vault.journal,
            &Event {
                time: jiff::Timestamp::now().to_string(),
                operation,
                host: self.host,
                phase,
                action: action.into(),
                summary: summary.into(),
                caller: "cli".into(),
                inputs: vec![model],
                result: if phase == Phase::Completed {
                    completed
                } else {
                    "pending"
                }
                .into(),
                undo: None,
            },
        )
    }
}
