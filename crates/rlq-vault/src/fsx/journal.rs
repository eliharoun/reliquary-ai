//! Advisory diagnostics and bounded reconciliation. A journal never grants authority.
use super::{Directory, Failure, Stamp, replay};
use std::io::{ErrorKind, Read};

const MAX_REPLAY_BYTES: u64 = 64 << 20;

#[cfg(all(test, unix))]
mod append_tests;

/// The caller opens the month for read + append and retains the writer lock.
/// Recheck the named objects around both syncs. After an ambiguous write,
/// leave the evidence untouched for replay and never append a second time.
#[cfg(any(unix, all(windows, test)))]
pub(crate) fn append_checked(
    file: &mut std::fs::File,
    line: &str,
    mut verify: impl FnMut(&std::fs::File) -> Result<(), Failure>,
    sync_parent: impl FnOnce() -> Result<(), Failure>,
) -> Result<(), Failure> {
    use std::io::{Seek, SeekFrom, Write};
    let invalid = Failure::io(ErrorKind::InvalidData);
    let body = line.strip_suffix('\n').ok_or(invalid)?;
    if line.len() > super::JOURNAL_LINE_LIMIT || body.is_empty() || body.contains(['\r', '\n']) {
        return Err(invalid);
    }
    // The append path accepts only the bounded canonical Event encoding.
    // Reading old journals remains independent of this writer check.
    let event: super::Event = serde_json::from_str(body).map_err(|_| invalid)?;
    if event.line()? != line {
        return Err(invalid);
    }
    verify(file)?;
    let before = Stamp::read(file)?;
    let end = before.len.checked_add(line.len() as u64).ok_or(invalid)?;
    if before.len > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last != [b'\n'] {
            return Err(invalid);
        }
    }
    verify(file)?;
    if Stamp::read(file)? != before || file.write(line.as_bytes())? != line.len() {
        return Err(invalid);
    }
    file.sync_all()?;
    let written = Stamp::read(file)?;
    if written.len != end {
        return Err(invalid);
    }
    verify(file)?;
    sync_parent()?;
    verify(file)?;
    file.seek(SeekFrom::Start(before.len))?;
    let mut observed = vec![0; line.len()];
    file.read_exact(&mut observed)?;
    verify(file)?;
    if observed != line.as_bytes() || Stamp::read(file)? != written {
        return Err(invalid);
    }
    Ok(())
}

fn valid_month(month: &str) -> bool {
    month.len() == 7 && format!("{month}-01").parse::<jiff::civil::Date>().is_ok()
}

#[derive(Default)]
pub struct JournalHealth {
    pub torn: u32,
    pub invalid: u32,
    pub incomplete: bool,
}
impl Directory {
    pub fn journal_health(&self) -> JournalHealth {
        let mut report = JournalHealth::default();
        if inspect(self, &mut report).is_err() {
            report.incomplete = true;
        }
        report
    }
}

fn inspect(journal: &Directory, report: &mut JournalHealth) -> Result<(), Failure> {
    let entries = journal.entries()?;
    let mut remaining = MAX_REPLAY_BYTES;
    let mut snapshots = Vec::new();
    let mut considered = 0;
    for (name, directory) in &entries {
        let Some(month) = name.strip_suffix(".jsonl") else {
            continue;
        };
        if considered >= 1024 {
            return Err(Failure::io(ErrorKind::Unsupported));
        }
        considered += 1;
        if *directory || !valid_month(month) {
            report.invalid += 1;
            continue;
        }
        let file = journal.read(name)?;
        let stamp = Stamp::read(&file)?;
        remaining = remaining
            .checked_sub(stamp.len)
            .ok_or(Failure::io(ErrorKind::Unsupported))?;
        let result = replay(std::io::BufReader::new((&file).take(stamp.len)), |event| {
            if event.month()? != *name {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            Ok(())
        });
        if Stamp::read(&file)? != stamp {
            return Err(Failure::io(ErrorKind::InvalidData));
        }
        snapshots.push((name, stamp));
        match result {
            Ok(true) => report.torn += 1,
            Ok(false) => (),
            Err(Failure(ErrorKind::InvalidData, ..)) => report.invalid += 1,
            Err(e) => return Err(e),
        }
    }
    for (name, stamp) in snapshots {
        if Stamp::read(&journal.read(name)?)? != stamp {
            return Err(Failure::io(ErrorKind::InvalidData));
        }
    }
    if journal.entries()? != entries {
        return Err(Failure::io(ErrorKind::InvalidData));
    }
    Ok(())
}

fn check_budget(files: &[(String, Stamp)], events: u8) -> Result<(), Failure> {
    let invalid = Failure::io(ErrorKind::InvalidData);
    if files.len() > 1024 || !files.is_sorted_by(|a, b| a.0 < b.0) {
        return Err(invalid);
    }
    let mut remaining = MAX_REPLAY_BYTES;
    for (name, stamp) in files {
        if let Some(month) = name.strip_suffix(".jsonl") {
            if !valid_month(month) {
                return Err(invalid);
            }
            remaining = remaining
                .checked_sub(stamp.len)
                .ok_or(Failure::io(ErrorKind::Unsupported))?;
        }
    }
    // Leave room for the bounded lines this operation still needs.
    if remaining < u64::from(events) * super::JOURNAL_LINE_LIMIT as u64 {
        return Err(Failure::io(ErrorKind::Unsupported));
    }
    if events != 0 && files.len() == 1024 {
        let now = jiff::Timestamp::now().to_string();
        let month = format!("{}.jsonl", now.get(..7).ok_or(invalid)?);
        if !files.iter().any(|(name, _)| name == &month) {
            return Err(Failure::io(ErrorKind::Unsupported));
        }
    }

    Ok(())
}

#[cfg(unix)]
impl Directory {
    pub(crate) fn require_replay_space(&self, events: u8) -> Result<(), Failure> {
        self.controlled()?;
        check_budget(&self.journal_stamps()?, events)
    }

    pub(crate) fn replay_months(
        &self,
        visit: impl FnMut(&str, super::Event) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        self.controlled()?;
        let files = self.journal_stamps()?;
        self.replay_captured(&files, visit, || {
            self.controlled()?;
            if files != self.journal_stamps()? {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            Ok(())
        })
    }
}

impl Directory {
    /// The caller supplies a verified snapshot and must recheck the entire
    /// inventory afterwards. Discard all observations if either check fails.
    pub(crate) fn replay_captured(
        &self,
        files: &[(String, Stamp)],
        mut visit: impl FnMut(&str, super::Event) -> Result<(), Failure>,
        recheck: impl FnOnce() -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        check_budget(files, 0)?;
        let invalid = Failure::io(ErrorKind::InvalidData);
        for (name, stamp) in files {
            if !name.ends_with(".jsonl") {
                continue;
            }
            let file = self.read(name)?;
            if Stamp::read(&file)? != *stamp {
                return Err(invalid);
            }
            let torn = replay(std::io::BufReader::new((&file).take(stamp.len)), |e| {
                if e.month()? != *name {
                    return Err(invalid);
                }
                visit(name, e)
            })?;
            if torn && jiff::Timestamp::now().to_string().get(..7) == name.get(..7) {
                return Err(invalid);
            }
            if Stamp::read(&file)? != *stamp || Stamp::read(&self.read(name)?)? != *stamp {
                return Err(invalid);
            }
        }
        recheck()
    }
}

#[cfg(all(test, unix))]
#[test]
fn replay_rechecks_earlier_months() -> Result<(), Failure> {
    use super::{Event, Phase};
    use uuid::Uuid;
    let base = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&base)?.mkdir(&name)?;
    let journal = root.mkdir("journal")?;
    let mut event = Event {
        time: "2020-01-01T00:00:00Z".into(),
        operation: Uuid::now_v7(),
        phase: Phase::Intent,
        host: Uuid::now_v7(),
        action: "save".into(),
        summary: "save".into(),
        caller: "cli".into(),
        inputs: vec![Uuid::now_v7()],
        result: "pending".into(),
        undo: None,
    };
    let first = event.month()?;
    journal.put_new(&first, event.line()?.as_bytes())?;
    root.put_new("replacement", event.line()?.as_bytes())?;
    event.time = "2020-02-01T00:00:00Z".into();
    let second = event.month()?;
    journal.put_new(&second, event.line()?.as_bytes())?;
    let mut visits = 0;
    let changed = journal.replay_months(|month, _| {
        visits += 1;
        if month == second {
            std::fs::rename(
                base.join(&name).join("replacement"),
                base.join(&name).join("journal").join(&first),
            )?;
        }
        Ok(())
    });
    assert_eq!(visits, 2);
    assert!(
        changed.is_err(),
        "accepted a replacement of the first month"
    );
    journal.replay_months(|_, _| Ok(()))?;
    let dir = base.join(&name).join("journal");
    // An in-place rewrite of an already visited month also invalidates replay.
    assert!(
        journal
            .replay_months(|month, _| {
                if month == second {
                    std::fs::write(dir.join(&first), b"")?;
                }
                Ok(())
            })
            .is_err()
    );
    // A single byte over the aggregate budget stops before processing any
    // events, even when neither individual month exceeds the limit.
    let large = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join(&first))?;
    let len = journal.read(&second)?.metadata()?.len();
    large.set_len(MAX_REPLAY_BYTES - len + 1)?;
    assert_eq!(
        journal.replay_months(|_, _| panic!("over budget")),
        Err(Failure::io(ErrorKind::Unsupported))
    );
    large.set_len(MAX_REPLAY_BYTES - len - 2 * 16384)?;
    journal.require_replay_space(2)?;
    assert!(journal.require_replay_space(3).is_err());
    large.set_len(0)?;
    journal.put_new("2020-13.jsonl", b"")?;
    assert!(journal.replay_months(|_, _| Ok(())).is_err());
    std::fs::remove_file(dir.join("2020-13.jsonl"))?;
    journal.replay_months(|_, _| Ok(()))?;
    std::fs::remove_dir_all(base.join(name))?;
    Ok(())
}
