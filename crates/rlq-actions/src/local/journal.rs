//! Advisory only. Never derive vault contents, authority or progress from logs.
use super::*;

impl Context {
    pub fn journal_report(&self) -> Result<JournalReport> {
        let vault = self.open()?;
        let report = vault.journal.journal_health();
        vault.unchanged()?;
        Ok(report.into())
    }
}
