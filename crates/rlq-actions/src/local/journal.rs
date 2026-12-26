//! Advisory only. Never derive vault contents, authority or progress from logs.
use super::*;
use rlq_vault::fsx::{Stamp, replay};

impl Context {
    pub fn journal_report(&self) -> Result<JournalReport> {
        let vault = self.open()?;
        let mut report = JournalReport::default();
        if inspect(&vault.journal, &mut report).is_err() {
            report.incomplete = true;
        }
        vault.unchanged()?;
        Ok(report)
    }
}

fn inspect(journal: &Directory, report: &mut JournalReport) -> Result<()> {
    let entries = journal.entries()?;
    let mut remaining = 64u64 << 20;
    let mut snapshots = Vec::new();
    let mut considered = 0;
    for (name, directory) in &entries {
        let Some(month) = name.strip_suffix(".jsonl") else {
            continue;
        };
        if considered >= 1024 {
            return Err(Fault::Unsupported);
        }
        considered += 1;
        if *directory
            || month.len() != 7
            || format!("{month}-01").parse::<jiff::civil::Date>().is_err()
        {
            report.invalid += 1;
            continue;
        }
        let file = journal.read(name)?;
        let stamp = Stamp::read(&file)?;
        remaining = remaining.checked_sub(stamp.len).ok_or(Fault::Unsupported)?;
        let result = replay(std::io::BufReader::new((&file).take(stamp.len)), |event| {
            if event.month()? != *name {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            Ok(())
        });
        if Stamp::read(&file)? != stamp {
            return Err(Fault::Changed);
        }
        snapshots.push((name, stamp));
        match result {
            Ok(true) => report.torn += 1,
            Ok(false) => (),
            Err(Failure(ErrorKind::InvalidData, ..)) => report.invalid += 1,
            Err(e) => return Err(e.into()),
        }
    }
    for (name, stamp) in snapshots {
        if Stamp::read(&journal.read(name)?)? != stamp {
            return Err(Fault::Changed);
        }
    }
    if journal.entries()? != entries {
        return Err(Fault::Changed);
    }
    Ok(())
}
