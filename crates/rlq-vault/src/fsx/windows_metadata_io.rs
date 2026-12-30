// Handle-bound metadata I/O for the disposable Windows promotion trial only.
// Validate permissions independently of identity, length and timestamps.
use super::*;
use std::io::Seek;
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE};

const MAX_BYTES: usize = 8192;
// FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT. Custom options override
// fs_at's no-follow default, so keep both restrictions explicit.
const FILE_NO_FOLLOW: u32 = 0x40 | 0x0020_0000;

#[derive(PartialEq, Eq)]
struct Snapshot {
    key: Id,
    len: usize,
    created: u64,
    modified: u64,
    attributes: u64,
}

fn snapshot(file: &File) -> Result<Snapshot> {
    private_access(file, Scope::File).inspect_err(|_| report::Step::FileAcl.note())?;
    let meta = winapi_util::file::information(file)?;
    let key = (meta.volume_serial_number(), meta.file_index());
    let attributes = meta.file_attributes();
    let rejected = FILE_ATTRIBUTE_DEVICE
        | FILE_ATTRIBUTE_DIRECTORY
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_REPARSE_POINT;
    let len = usize::try_from(meta.file_size()).map_err(|_| BAD)?;
    if len > MAX_BYTES
        || key.0 == 0
        || key.1 == 0
        || meta.number_of_links() != 1
        || attributes & u64::from(rejected) != 0
        || !winapi_util::file::typ(file)?.is_disk()
    {
        return Err(BAD);
    }
    Ok(Snapshot {
        key,
        len,
        created: meta.creation_time().ok_or(BAD)?,
        modified: meta.last_write_time().ok_or(BAD)?,
        attributes,
    })
}

pub(super) fn identity(file: &File) -> Result<Id> {
    Ok(snapshot(file)?.key)
}

fn present(parent: &File, name: &str) -> Result<bool> {
    if !paths::component(name) {
        return Err(BAD);
    }
    id(parent)?;
    private_access(parent, Scope::Parent)?;
    if exact(parent, name)? {
        return Ok(true);
    }
    let probe = fs_at::OpenOptions::default()
        .desired_access(FILE_READ_ATTRIBUTES)
        .follow(false)
        .open_path_at(parent, name)
        .map(drop);
    windows_path::confirm_missing(probe, || Ok(!exact(parent, name)?))?;
    Ok(false)
}

fn open_read(parent: &File, name: &str) -> Result<File> {
    Ok(fs_at::OpenOptions::default()
        .desired_access(FILE_GENERIC_READ)
        .create_options(FILE_NO_FOLLOW)
        .follow(false)
        .open_at(parent, name)?)
}

fn read_exact_bytes(file: &mut File, expected: &Snapshot) -> Result<Vec<u8>> {
    let mut bytes = vec![0; expected.len];
    file.rewind()?;
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 || snapshot(file)? != *expected {
        return Err(BAD);
    }
    Ok(bytes)
}

pub(super) fn inspect(parent: &File, name: &str) -> Result<Option<(Id, Vec<u8>)>> {
    if !present(parent, name)? {
        private_access(parent, Scope::Parent)?;
        return Ok(None);
    }
    let mut file = open_read(parent, name)?;
    let before = snapshot(&file)?;
    if before.key.0 != id(parent)?.0 {
        return Err(BAD);
    }
    let bytes = read_exact_bytes(&mut file, &before)?;
    let mut named = open_read(parent, name)?;
    if snapshot(&named)? != before
        || read_exact_bytes(&mut named, &before)? != bytes
        || !exact(parent, name)?
        || snapshot(&file)? != before
        || snapshot(&open_read(parent, name)?)? != before
    {
        return Err(BAD);
    }
    private_access(parent, Scope::Parent)?;
    Ok(Some((before.key, bytes)))
}

pub(super) fn stage(parent: &File, name: &str, bytes: &[u8]) -> Result<File> {
    if bytes.len() > MAX_BYTES {
        return Err(BAD);
    }
    if present(parent, name)? {
        return Err(Failure::io(io::ErrorKind::AlreadyExists));
    }
    let mut file = fs_at::OpenOptions::default()
        .desired_access(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
        .create_options(FILE_NO_FOLLOW)
        .follow(false)
        .create_new(true)
        .open_at(parent, name)?;
    let empty = snapshot(&file).inspect_err(|_| report::Step::Metadata.note())?;
    if empty.key.0 != id(parent)?.0
        || empty.len != 0
        || !exact(parent, name)?
        || snapshot(&open_read(parent, name)?)? != empty
    {
        return Err(BAD);
    }
    private_access(parent, Scope::Parent)?;
    private_access(&file, Scope::File)?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()?;
    let written = snapshot(&file)?;
    if written.key != empty.key
        || read_exact_bytes(&mut file, &written)? != bytes
        || !matches!(inspect(parent, name)?, Some((key, data)) if key == written.key && data == bytes)
        || snapshot(&file)? != written
    {
        return Err(BAD);
    }
    Ok(file)
}
