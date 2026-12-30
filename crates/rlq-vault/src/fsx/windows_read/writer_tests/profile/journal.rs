//! Non-secret test events under an exclusively created protected profile.
//! An unsupported parent flush must leave the append unacknowledged.
use super::*;
use crate::fsx::{Event, Phase, TransactionReview, journal::append_checked, replay};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_INVALID_HANDLE, ERROR_NOT_SUPPORTED,
    },
    Storage::FileSystem::FILE_GENERIC_WRITE,
};

#[path = "../../../../../../../tests/windows_journal_report.rs"]
mod report;

const MONTH: &str = "2026-01.jsonl";

struct Locked {
    root: Directory,
    profile: Directory,
    lock: File,
    journal: Directory,
}

impl Locked {
    fn new(root: Directory) -> Result<(Self, File)> {
        let profile = create(&root, "profile", || Ok(()))?;
        let lock = private_create(&profile, "lock")?;
        lock.try_lock().map_err(|_| BAD)?;
        let journal = create(&profile, "journal", || Ok(()))?;
        let held = Self {
            root,
            profile,
            lock,
            journal,
        };
        held.verify_lock()?;
        held.journal.check_names(&[])?;
        let file = held.month(true)?;
        held.verify_month(&file)?;
        assert_eq!(Stamp::read(&file)?.len, 0);
        assert_eq!(
            held.month(true).err(),
            Some(Failure::io(io::ErrorKind::AlreadyExists))
        );
        Ok((held, file))
    }

    fn month(&self, create_new: bool) -> Result<File> {
        self.verify_lock()?;
        let file = fs_at::OpenOptions::default()
            .read(true)
            .write(fs_at::OpenOptionsWriteMode::Append)
            .follow(false)
            .create_new(create_new)
            .open_at(&self.journal.file, MONTH)?;
        self.verify_month(&file)?;
        Ok(file)
    }

    fn verify_lock(&self) -> Result<()> {
        verify(&self.root, "profile", &self.profile)?;
        self.profile
            .check_names(&[("journal".into(), true), ("lock".into(), false)])?;
        verify(&self.profile, "journal", &self.journal)?;
        private_file(&self.lock)?;
        recheck(&self.profile, "lock", &self.lock)?;
        let other = self.profile.read("lock")?;
        private_file(&other)?;
        if Stamp::read(&other)? != Stamp::read(&self.lock)?
            || !matches!(other.try_lock(), Err(TryLockError::WouldBlock))
        {
            return Err(BAD);
        }
        recheck(&self.profile, "lock", &self.lock)
    }

    fn verify_month(&self, file: &File) -> Result<()> {
        self.verify_lock()?;
        self.journal.check_names(&[(MONTH.into(), false)])?;
        private_file(file)?;
        let named = self.journal.read(MONTH)?;
        private_file(&named)?;
        if Stamp::read(&named)? != Stamp::read(file)? {
            return Err(BAD);
        }
        recheck(&self.journal, MONTH, file)?;
        self.verify_lock()
    }

    fn flush(&self, unsupported: &mut Option<Failure>) -> Result<()> {
        self.verify_lock()?;
        let parent = fs_at::OpenOptions::default()
            .desired_access(INSPECT | FILE_GENERIC_WRITE)
            .create_options(DIRECTORY_NO_FOLLOW)
            .follow(false)
            .open_dir_at(&self.profile.file, "journal")?;
        let check = || -> Result<()> {
            private_parent(&parent)?;
            if info(&parent, true)?.0 != info(&self.journal.file, true)?.0 {
                return Err(BAD);
            }
            self.verify_lock()
        };
        check()?;
        let result = parent.sync_all();
        check()?;
        if let Err(error) = result {
            let known = matches!(
                error.raw_os_error().and_then(|n| u32::try_from(n).ok()),
                Some(
                    ERROR_INVALID_FUNCTION
                        | ERROR_NOT_SUPPORTED
                        | ERROR_ACCESS_DENIED
                        | ERROR_INVALID_HANDLE
                )
            );
            let failure = Failure::from(error);
            if known {
                *unsupported = Some(failure);
            }
            return Err(failure);
        }
        Ok(())
    }
}

fn event(vault: Uuid) -> Event {
    Event {
        time: "2026-01-15T00:00:00Z".into(),
        operation: Uuid::now_v7(),
        phase: Phase::Intent,
        host: Uuid::now_v7(),
        action: "save".into(),
        summary: "save".into(),
        caller: "cli".into(),
        inputs: vec![vault],
        result: "pending".into(),
        undo: None,
    }
}

#[test]
fn windows_locked_append() -> Result<()> {
    fixture(|_, root| {
        let (held, mut file) = Locked::new(root)?;
        let vault = Uuid::now_v7();
        let mut e = event(vault);
        let mut expected = String::new();
        let mut unsupported = None;
        for phase in [
            Phase::Intent,
            Phase::Prepared,
            Phase::Promoted,
            Phase::Completed,
        ] {
            e.phase = phase;
            if phase == Phase::Completed {
                e.result = "complete".into();
            }
            let line = e.line()?;
            file.rewind()?;
            let mut synced = false;
            let result = append_checked(
                &mut file,
                &line,
                |file| held.verify_month(file),
                || {
                    synced = true;
                    held.flush(&mut unsupported)
                },
            );
            assert!(synced);
            assert_eq!(result.err(), unsupported);
            expected.push_str(&line);
            held.verify_month(&file)?;
            readback(&mut file, expected.as_bytes())?;
            let id = Stamp::read(&file)?.id;
            drop(file);
            file = held.month(false)?;
            assert_eq!(Stamp::read(&file)?.id, id);
            readback(&mut file, expected.as_bytes())?;
            let mut review = TransactionReview::new(vault, e.host, e.operation, "save", None);
            assert!(!replay(
                io::BufReader::new(held.journal.read(MONTH)?),
                |row| review.visit(MONTH, row)
            )?);
            assert_eq!(review.finish()?, Some(phase));
            held.verify_month(&file)?;
            if unsupported.is_some() {
                // A failed flush cannot authorize a retry or the next phase.
                break;
            }
        }
        let health = held.journal.journal_health();
        assert!(!health.incomplete && health.torn == 0 && health.invalid == 0);
        report::observation(unsupported.is_some());
        Ok(())
    })
}

#[test]
fn windows_torn_refusal() -> Result<()> {
    fixture(|_, root| {
        let (held, mut file) = Locked::new(root)?;
        let torn = b"{\"time\":";
        file.write_all(torn)?;
        file.sync_all()?;
        held.verify_month(&file)?;
        let before = Stamp::read(&file)?;
        let line = event(Uuid::now_v7()).line()?;
        let result = append_checked(
            &mut file,
            &line,
            |file| held.verify_month(file),
            || panic!("torn append reached sync"),
        );
        assert_eq!(result, Err(BAD));
        held.verify_month(&file)?;
        assert!(Stamp::read(&file)? == before);
        readback(&mut held.journal.read(MONTH)?, torn)?;
        let health = held.journal.journal_health();
        assert!(!health.incomplete && health.torn == 1 && health.invalid == 0);
        Ok(())
    })
}

#[test]
fn windows_replaced_lock() -> Result<()> {
    fixture(|path, root| {
        let (held, mut file) = Locked::new(root)?;
        let before = Stamp::read(&file)?;
        let line = event(Uuid::now_v7()).line()?;
        // Move the locked object aside while preserving the exact name set.
        fs::rename(path.join("profile/lock"), path.join("held"))?;
        let other = private_create(&held.profile, "lock")?;
        other.try_lock().map_err(|_| BAD)?;
        assert_ne!(Stamp::read(&other)?.id, Stamp::read(&held.lock)?.id);
        let result = append_checked(
            &mut file,
            &line,
            |file| held.verify_month(file),
            || panic!("stale lock reached sync"),
        );
        assert_eq!(result, Err(BAD));
        recheck(&held.root, "held", &held.lock)?;
        recheck(&held.profile, "lock", &other)?;
        verify(&held.profile, "journal", &held.journal)?;
        recheck(&held.journal, MONTH, &file)?;
        assert!(Stamp::read(&file)? == before);
        readback(&mut held.journal.read(MONTH)?, b"")?;
        Ok(())
    })
}
