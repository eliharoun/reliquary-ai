//! Host-owned, create-only audit trail. Never used as a source of grants.
//! A partial directory is evidence of an incomplete campaign, not a checkpoint.
use super::*;
use crate::local::helper_evidence::read;
use rlq_vault::fsx::Stamp;

const NAME: &str = "cpu-campaign";
const LIMIT: u64 = 4 << 20;

#[derive(Clone)]
struct Entry {
    name: String,
    stamp: Stamp,
    digest: String,
}

impl Entry {
    fn verify(&self, dir: &Directory) -> Result<()> {
        let (stamp, bytes) = read(dir, &self.name, self.stamp.len)?;
        if stamp != self.stamp || records::digest(&bytes) != self.digest {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

pub(super) struct Reservation {
    dir: Directory,
    entry: Entry,
}

impl Reservation {
    pub(super) fn verify(&self) -> Result<()> {
        self.dir.require_local_write()?;
        self.entry.verify(&self.dir)
    }
}

#[derive(PartialEq)]
enum Phase {
    Next(usize),
    Recording(usize),
    Closed,
}

pub(super) struct Journal<'a> {
    parent: &'a Directory,
    dir: Directory,
    entries: Vec<Entry>,
    phase: Phase,
    rows: usize,
}

impl<'a> Journal<'a> {
    pub(super) fn create(parent: &'a Directory) -> Result<Self> {
        parent.require_local_write()?;
        let dir = parent.mkdir(NAME)?;
        dir.require_local_write()?;
        Ok(Self {
            parent,
            dir,
            entries: vec![],
            phase: Phase::Next(1),
            rows: 0,
        })
    }

    fn write(&mut self, name: String, value: &Value) -> Result<()> {
        let bytes = serde_json::to_vec(value).map_err(|_| Fault::Invalid)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Fault::Invalid);
        }
        self.parent.require_local_write()?;
        self.dir.require_local_write()?;
        self.dir.put_new(&name, &bytes)?;
        let (stamp, saved) = read(&self.dir, &name, bytes.len() as u64)?;
        if saved != bytes {
            return Err(Fault::Changed);
        }
        self.entries.push(Entry {
            name,
            stamp,
            digest: records::digest(&saved),
        });
        Ok(())
    }

    pub(super) fn verify(&self) -> Result<()> {
        self.parent.require_local_write()?;
        self.dir.require_local_write()?;
        if self.dir.entries()?.len() != self.entries.len() {
            return Err(Fault::Changed);
        }
        for entry in &self.entries {
            entry.verify(&self.dir)?;
        }
        self.dir.verify()?;
        Ok(())
    }

    pub(super) fn reserve(&mut self, slot: usize, value: &Value) -> Result<Reservation> {
        if self.phase != Phase::Next(slot) || slot > 6 {
            return Err(Fault::Invalid);
        }
        self.verify()?;
        self.write(format!("{slot}-reserved.json"), value)?;
        let entry = self.entries.last().ok_or(Fault::Storage)?.clone();
        let dir = self.parent.child(NAME)?;
        if dir.identity() != self.dir.identity() {
            return Err(Fault::Changed);
        }
        self.phase = Phase::Recording(slot);
        Ok(Reservation { dir, entry })
    }

    pub(super) fn observe(&mut self, slot: usize, row: &Value) -> Result<()> {
        let n = self.rows + 1;
        if self.phase != Phase::Recording(slot)
            || n > 100
            || row.get("id") != Some(&json!(format!("v1-{n:03}")))
        {
            return Err(Fault::Invalid);
        }
        self.write(format!("{slot}-{n:03}.json"), row)?;
        self.rows = n;
        Ok(())
    }

    pub(super) fn commit(&mut self, slot: usize, run: &Value) -> Result<()> {
        if self.rows != 100 || self.phase != Phase::Recording(slot) {
            return Err(Fault::Invalid);
        }
        self.write(format!("{slot}-committed.json"), run)?;
        self.phase = Phase::Next(slot + 1);
        self.rows = 0;
        Ok(())
    }

    pub(super) fn interrupt(&mut self, slot: usize, id: &str) -> Result<()> {
        if self.phase != Phase::Recording(slot) {
            return Err(Fault::Invalid);
        }
        self.phase = Phase::Closed;
        self.write(
            format!("{slot}-interrupted.json"),
            &json!({"run_id":id,"recorded":self.rows}),
        )
    }

    pub(super) fn finish(&mut self, draft: &[u8]) -> Result<()> {
        if self.phase != Phase::Next(7) {
            return Err(Fault::Invalid);
        }
        self.phase = Phase::Closed;
        self.verify()?;
        self.write(
            "complete.json".into(),
            &json!({"evidence_sha256":records::digest(draft)}),
        )?;
        self.verify()
    }
}

#[test]
fn refuses_gaps_replacements_and_records_after_interrupt() -> Result<()> {
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-audit-{}", uuid::Uuid::now_v7());
    let parent = Directory::absolute(&temp)?.mkdir(&name)?;
    let mut journal = Journal::create(&parent)?;
    let row = json!({"id":"v1-001"});
    assert!(journal.observe(1, &row).is_err());
    assert!(journal.reserve(2, &json!({})).is_err());
    let reservation = journal.reserve(1, &json!({}))?;
    assert!(journal.reserve(1, &json!({})).is_err());
    assert!(journal.observe(1, &json!({"id":"v1-002"})).is_err());
    journal.observe(1, &row)?;
    assert!(journal.observe(1, &row).is_err());
    assert!(journal.commit(1, &json!({})).is_err());
    assert!(journal.finish(b"partial").is_err());
    journal.verify()?;
    reservation.verify()?;
    // Replace a synced reservation with identical bytes in a new inode.
    let path = temp.join(&name).join(NAME);
    journal.dir.put_new("replacement", b"{}")?;
    assert!(journal.verify().is_err());
    std::fs::rename(path.join("replacement"), path.join("1-reserved.json"))
        .map_err(|_| Fault::Storage)?;
    assert!(reservation.verify().is_err());
    assert!(journal.verify().is_err());
    journal.interrupt(1, "interrupted")?;
    assert!(journal.observe(1, &json!({"id":"v1-002"})).is_err());
    assert!(journal.reserve(2, &json!({})).is_err());
    assert!(Journal::create(&parent).is_err());
    std::fs::remove_dir_all(temp.join(name)).map_err(|_| Fault::Storage)?;
    Ok(())
}
