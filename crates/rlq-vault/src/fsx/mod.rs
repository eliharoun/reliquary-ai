//! Small metadata operations inside an already trusted, exclusively held directory.
//! An error after rename requires reconciliation before retrying.
use std::{fmt, fs::File, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure(pub io::ErrorKind, pub Option<WriterInfo>, pub Option<i32>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageIssue {
    DeviceIo,
    DeviceUnavailable,
    Permission,
    ReadOnly,
    VaultMount,
    VaultPermissions,
}
impl Failure {
    pub const fn io(kind: io::ErrorKind) -> Self {
        Self(kind, None, None)
    }
    pub fn capacity_limit(&self) -> bool {
        matches!(
            self.0,
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded | io::ErrorKind::FileTooLarge
        )
    }
    pub fn storage_issue(&self) -> Option<StorageIssue> {
        #[cfg(windows)]
        if let Some(issue) = self.2.and_then(windows_read::device_issue) {
            return Some(issue);
        }
        #[cfg(unix)]
        if let Some(code) = self.2 {
            use rustix::io::Errno;
            if code == Errno::IO.raw_os_error() {
                return Some(StorageIssue::DeviceIo);
            }
            if code == Errno::NODEV.raw_os_error() || code == Errno::NXIO.raw_os_error() {
                return Some(StorageIssue::DeviceUnavailable);
            }
        }
        match self.0 {
            io::ErrorKind::PermissionDenied => Some(StorageIssue::Permission),
            io::ErrorKind::ReadOnlyFilesystem => Some(StorageIssue::ReadOnly),
            _ => None,
        }
    }
}
impl fmt::Debug for WriterInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WriterInfo(..)")
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WriterInfo {
    pub owner: u64,
    pub started_at: jiff::Timestamp,
}
impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        let mut failure = Self(e.kind(), None, e.raw_os_error());
        // Missing media must never be interpreted as an absent optional file
        // or invalid model data, even if the OS error mapping changes.
        #[cfg(windows)]
        if let Some(issue) = failure.2.and_then(windows_read::device_issue) {
            failure.0 = if issue == StorageIssue::ReadOnly {
                io::ErrorKind::ReadOnlyFilesystem
            } else {
                io::ErrorKind::Other
            };
        }
        // Preserve only device errors that ErrorKind alone cannot distinguish.
        if !matches!(
            failure.storage_issue(),
            Some(StorageIssue::DeviceIo | StorageIssue::DeviceUnavailable)
        ) {
            failure.2 = None;
        }
        failure
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FS_{:?}", self.0)
    }
}
impl std::error::Error for Failure {}

#[derive(Clone, Copy)]
pub enum Record {
    Checkpoint,
    State,
}

#[cfg(any(unix, test))]
fn temporary() -> Result<String, Failure> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| Failure::io(io::ErrorKind::Other))?;
    let bytes = u128::from_le_bytes(random);
    Ok(format!(".rlq-{bytes:032x}.tmp"))
}

#[cfg(any(unix, all(windows, test)))]
mod metadata;
#[cfg(unix)]
mod metadata_order;

#[cfg(any(unix, all(windows, test)))]
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Created,
    Written,
    Flushed,
    Synced,
    #[cfg(unix)]
    Renamed,
    #[cfg(unix)]
    ParentSynced,
}

pub fn create(parent: &File, record: Record, data: &[u8]) -> Result<(), Failure> {
    install(parent, record, data, false, |_| {})
}
pub fn replace(parent: &File, record: Record, data: &[u8]) -> Result<(), Failure> {
    install(parent, record, data, true, |_| {})
}

#[cfg(unix)]
impl From<rustix::io::Errno> for Failure {
    fn from(e: rustix::io::Errno) -> Self {
        io::Error::from(e).into()
    }
}

#[cfg(unix)]
fn install(
    parent: &File,
    record: Record,
    data: &[u8],
    replace: bool,
    observe: impl FnMut(Step),
) -> Result<(), Failure> {
    let name = match record {
        Record::Checkpoint => "checkpoint.json",
        Record::State => "state.json",
    };
    install_named(parent, name, data, replace, observe)
}
#[cfg(unix)]
fn install_named(
    parent: &File,
    name: &str,
    data: &[u8],
    replace: bool,
    observe: impl FnMut(Step),
) -> Result<(), Failure> {
    install_guarded(parent, name, data, replace, observe, || Ok(()))
}
#[cfg(unix)]
fn verify_metadata(dir: &Directory, name: &str, file: &File, data: &[u8]) -> Result<(), Failure> {
    metadata::readback(file, data)?;
    dir.check_private_file(name, file)
}

#[cfg(unix)]
fn install_guarded(
    parent: &File,
    name: &str,
    data: &[u8],
    replace: bool,
    observe: impl FnMut(Step),
    verify: impl FnOnce() -> Result<(), Failure>,
) -> Result<(), Failure> {
    install_checked(parent, name, data, replace, observe, verify, |_| Ok(())).map(drop)
}

#[cfg(unix)]
fn install_checked(
    parent: &File,
    name: &str,
    data: &[u8],
    replace: bool,
    mut observe: impl FnMut(Step),
    verify: impl FnOnce() -> Result<(), Failure>,
    authority: impl Fn(Step) -> Result<(), Failure>,
) -> Result<Stamp, Failure> {
    use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};
    let dir = Directory::trusted(parent.try_clone()?)?;
    let original = if replace {
        let old = dir.read(name)?;
        Some((Stamp::read(&old)?, old))
    } else {
        None
    };
    let tmp = temporary()?;
    let mut file = File::from(fs::openat(
        parent,
        &tmp,
        OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::RUSR | Mode::WUSR,
    )?);
    let absent = |entry: &str| match fs::statat(parent, entry, AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(error) => Err(Failure::from(error)),
        Ok(_) => Err(Failure::io(io::ErrorKind::AlreadyExists)),
    };
    let mut published = None;
    let mut renamed = false;
    let result = (|| -> Result<(), Failure> {
        metadata::stage(&mut file, data, &mut observe, |held| {
            dir.check_private_file(&tmp, held)
        })?;
        metadata_order::publish(
            || {
                if let Some((expected, old)) = &original {
                    dir.same(name, old)?;
                    if Stamp::read(old)? != *expected {
                        return Err(Failure::io(io::ErrorKind::InvalidData));
                    }
                    Ok(())
                } else {
                    absent(name)
                }
            },
            || {
                verify()?;
                verify_metadata(&dir, &tmp, &file, data)
            },
            || {
                authority(Step::Synced)?;
                if replace {
                    fs::renameat(parent, &tmp, parent, name)?;
                } else {
                    fs::renameat_with(parent, &tmp, parent, name, RenameFlags::NOREPLACE)?;
                }
                renamed = true;
                Ok(())
            },
            |()| {
                observe(Step::Renamed);
                let boundary = std::cell::Cell::new(Step::Renamed);
                metadata_order::sync_checked(
                    || {
                        authority(boundary.get())?;
                        let stamp = Stamp::read(&file)?;
                        if published.replace(stamp).is_some_and(|first| first != stamp) {
                            return Err(Failure::io(io::ErrorKind::InvalidData));
                        }
                        verify_metadata(&dir, name, &file, data)?;
                        // A reused temporary name after publication is ambiguous,
                        // never report it as an ordinary destination collision.
                        absent(&tmp).map_err(|e| {
                            if e.0 == io::ErrorKind::AlreadyExists {
                                Failure::io(io::ErrorKind::InvalidData)
                            } else {
                                e
                            }
                        })
                    },
                    || {
                        parent.sync_all()?;
                        observe(Step::ParentSynced);
                        boundary.set(Step::ParentSynced);
                        Ok(())
                    },
                )
            },
        )
    })();
    if let Err(error) = result {
        if renamed {
            return Err(error);
        }
        // Never unlink a substituted sibling.
        if let (Ok(a), Ok(b)) = (
            fs::fstat(&file),
            fs::statat(parent, &tmp, AtFlags::SYMLINK_NOFOLLOW),
        ) && a.st_ino == b.st_ino
            && a.st_dev == b.st_dev
        {
            let _ = fs::unlinkat(parent, &tmp, AtFlags::empty());
        }
        return Err(error);
    }
    published.ok_or(Failure::io(io::ErrorKind::InvalidData))
}

#[cfg(not(unix))]
fn install(_: &File, _: Record, _: &[u8], _: bool, _: impl FnMut(())) -> Result<(), Failure> {
    Err(Failure::io(io::ErrorKind::Unsupported))
}
#[cfg(test)]
mod tests;

#[cfg(unix)]
mod directory;
#[cfg(unix)]
mod promotion_order;
#[cfg(any(unix, all(windows, test)))]
mod writer_record;
#[cfg(unix)]
pub use directory::*;
#[cfg(test)]
mod windows_acl;
#[cfg(any(test, windows))]
mod windows_path;

#[derive(Debug, PartialEq)]
pub enum SpaceError {
    TooLarge,
    Unknown,
    Overflow,
    Short(u64),
}
pub fn space(
    sizes: impl IntoIterator<Item = u64>,
    unit: u64,
    available: u64,
    fat32: bool,
) -> Result<u64, SpaceError> {
    if unit == 0 {
        return Err(SpaceError::Unknown);
    }
    let mut need = 2u64 << 30;
    for size in sizes {
        if fat32 && size >= 1 << 32 {
            return Err(SpaceError::TooLarge);
        }
        need = need
            .checked_add(
                size.checked_next_multiple_of(unit)
                    .ok_or(SpaceError::Overflow)?,
            )
            .ok_or(SpaceError::Overflow)?;
    }
    if need > available {
        return Err(SpaceError::Short(need - available));
    }
    Ok(need)
}

#[derive(serde::Deserialize, serde::Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Intent,
    Prepared,
    Promoted,
    Completed,
}
#[derive(serde::Deserialize, serde::Serialize, Debug)]
pub struct Event {
    pub time: String,
    pub operation: uuid::Uuid,
    pub phase: Phase,
    pub host: uuid::Uuid,
    pub action: String,
    pub summary: String,
    pub caller: String,
    pub inputs: Vec<uuid::Uuid>,
    pub result: String,
    pub undo: Option<uuid::Uuid>,
}
const JOURNAL_LINE_LIMIT: usize = 16 * 1024;

impl Event {
    pub fn month(&self) -> Result<String, Failure> {
        if !self.time.ends_with('Z') || self.time.parse::<jiff::Timestamp>().is_err() {
            return Err(Failure::io(io::ErrorKind::InvalidData));
        }
        let month = self
            .time
            .get(..7)
            .ok_or(Failure::io(io::ErrorKind::InvalidData))?;
        Ok(format!("{month}.jsonl"))
    }
    pub fn line(&self) -> Result<String, Failure> {
        self.month()?;
        for key in [&self.action, &self.summary, &self.caller, &self.result] {
            if key.is_empty()
                || key.len() > 64
                || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            {
                return Err(Failure::io(io::ErrorKind::InvalidData));
            }
        }
        if self.inputs.len() > 256 {
            return Err(Failure::io(io::ErrorKind::InvalidData));
        }
        let mut line =
            serde_json::to_string(self).map_err(|_| Failure::io(io::ErrorKind::InvalidData))?;
        line.push('\n');
        if line.len() > JOURNAL_LINE_LIMIT {
            return Err(Failure::io(io::ErrorKind::InvalidData));
        }
        Ok(line)
    }
}

pub fn replay(
    mut input: impl io::BufRead,
    mut visit: impl FnMut(Event) -> Result<(), Failure>,
) -> Result<bool, Failure> {
    use io::{BufRead, Read};
    let invalid = Failure::io(io::ErrorKind::InvalidData);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = input
            .by_ref()
            .take(JOURNAL_LINE_LIMIT as u64 + 1)
            .read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Ok(false);
        }
        if n > JOURNAL_LINE_LIMIT {
            return Err(invalid);
        }
        if buf.last() != Some(&b'\n') {
            return Ok(true);
        }
        let value = crate::records::parse(&buf).map_err(|_| invalid)?;
        let event: Event = serde_json::from_value(value).map_err(|_| invalid)?;
        event.line()?;
        visit(event)?;
    }
}

#[cfg(unix)]
pub(crate) fn patch_hash(path: &str, offset: u64, data: &[u8]) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(&(path.len() as u64).to_le_bytes());
    hash.update(path.as_bytes());
    hash.update(&offset.to_le_bytes());
    hash.update(data);
    hash.finalize()
}

#[cfg(unix)]
mod backing;
#[cfg(target_os = "macos")]
pub use backing::suggested_usb_mount;
#[cfg(unix)]
pub use backing::{DiskObservation, shared_backing};

#[cfg(windows)]
pub(crate) mod windows_read;
#[cfg(windows)]
pub(crate) use windows_read::{Directory, Stamp};

#[cfg(any(unix, windows))]
mod journal;
#[cfg(any(unix, windows))]
mod transaction_review;
#[cfg(any(unix, windows))]
pub use journal::JournalHealth;
#[cfg(any(unix, windows))]
pub(crate) use transaction_review::TransactionReview;
