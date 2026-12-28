//! Advisory counts only. Journal entries never confer trust or authorize work.
use super::{Directory, Failure, Stamp, replay};
use std::io::{ErrorKind, Read};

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
    let mut remaining = 64u64 << 20;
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
        if *directory
            || month.len() != 7
            || format!("{month}-01").parse::<jiff::civil::Date>().is_err()
        {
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
