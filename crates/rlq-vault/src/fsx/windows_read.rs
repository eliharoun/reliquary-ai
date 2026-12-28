//! Read-only Windows handles for detached program inspection.
//! No component from the caller is ever joined to a Win32 path.
use super::{Failure, windows_path};
use crate::{paths, records};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::Arc,
};
use sysinfo::{DiskRefreshKind, Disks};
use winapi_util::file;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

type Result<T> = std::result::Result<T, Failure>;
pub(super) fn device_issue(code: i32) -> Option<super::StorageIssue> {
    use super::StorageIssue;
    use windows_sys::Win32::Foundation::*;
    match u32::try_from(code).ok()? {
        ERROR_CRC
        | ERROR_IO_DEVICE
        | ERROR_READ_FAULT
        | ERROR_WRITE_FAULT
        | ERROR_SECTOR_NOT_FOUND
        | ERROR_DEVICE_HARDWARE_ERROR
        | ERROR_DISK_OPERATION_FAILED => Some(StorageIssue::DeviceIo),
        ERROR_NOT_READY
        | ERROR_DEVICE_NOT_CONNECTED
        | ERROR_NO_MEDIA_IN_DRIVE
        | ERROR_INVALID_DRIVE
        | ERROR_MEDIA_CHANGED
        | ERROR_NO_SUCH_DEVICE
        | ERROR_DEV_NOT_EXIST => Some(StorageIssue::DeviceUnavailable),
        ERROR_WRITE_PROTECT => Some(StorageIssue::ReadOnly),
        _ => None,
    }
}
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
const BLOCKED: u32 = FILE_ATTRIBUTE_DEVICE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | FILE_ATTRIBUTE_RECALL_ON_OPEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Id(u64, u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    id: Id,
    pub(crate) len: u64,
    created: u64,
    modified: u64,
}

fn info(handle: &File, directory: bool) -> Result<(Id, file::Information)> {
    let meta = file::information(handle)?;
    let attrs = meta.file_attributes();
    let id = Id(meta.volume_serial_number(), meta.file_index());
    if !file::typ(handle)?.is_disk()
        || id.0 == 0
        || id.1 == 0
        || attrs & u64::from(BLOCKED) != 0
        || (attrs & u64::from(FILE_ATTRIBUTE_DIRECTORY) != 0) != directory
        || (!directory && meta.number_of_links() != 1)
    {
        return Err(BAD);
    }
    Ok((id, meta))
}

impl Stamp {
    pub(crate) fn read(handle: &File) -> Result<Self> {
        let (id, meta) = info(handle, false)?;
        Ok(Self {
            id,
            len: meta.file_size(),
            created: meta.creation_time().ok_or(BAD)?,
            modified: meta.last_write_time().ok_or(BAD)?,
        })
    }
}

pub(crate) fn checked_digest(mut file: File, stamp: Stamp) -> Result<String> {
    use sha2::{Digest, Sha256};
    if Stamp::read(&file)? != stamp {
        return Err(BAD);
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut remaining = stamp.len;
    while remaining > 0 {
        let chunk = buf.get_mut(..remaining.min(65536) as usize).ok_or(BAD)?;
        file.read_exact(chunk)?;
        hash.update(&*chunk);
        remaining -= chunk.len() as u64;
    }
    if file.read(&mut buf)? != 0 || Stamp::read(&file)? != stamp {
        return Err(BAD);
    }
    Ok(records::hex_digest(hash.finalize().into()))
}

#[derive(Clone)]
pub(crate) struct Directory {
    file: Arc<File>,
    parents: Vec<Arc<File>>,
    ids: Vec<Id>,
}

impl Directory {
    pub(crate) fn absolute(path: &Path) -> Result<Self> {
        let local = windows_path::parse(path.to_str().ok_or(BAD)?).ok_or(BAD)?;
        let mount = format!("{}:\\", local.drive);
        // Enumerate fixed/removable mounts before opening the drive. Never
        // resolve a UNC name or fall back to a path supplied by the inventory.
        let disks = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing())
            .map_err(|_| BAD)?;
        let mut matches = disks
            .iter()
            .filter(|disk| disk.mount_point() == Path::new(&mount));
        let disk = matches.next().ok_or(BAD)?;
        if matches.next().is_some()
            || !matches!(
                disk.file_system().to_str(),
                Some("NTFS" | "exFAT" | "FAT32")
            )
        {
            return Err(BAD);
        }
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL
                    | FILE_FLAG_BACKUP_SEMANTICS,
            )
            .open(mount)?;
        let (id, _) = info(&handle, true)?;
        if disk.id() != Some(id.0) {
            return Err(BAD);
        }
        let mut current = Self {
            file: Arc::new(handle),
            parents: Vec::new(),
            ids: vec![id],
        };
        for part in local.parts {
            current = current.child(part)?;
        }
        Ok(current)
    }

    pub(crate) fn identity(&self) -> &[Id] {
        &self.ids
    }

    pub(crate) fn separate(&self, other: &Self) -> Result<()> {
        if other.ids.contains(self.ids.last().ok_or(BAD)?)
            || self.ids.contains(other.ids.last().ok_or(BAD)?)
        {
            return Err(BAD);
        }
        Ok(())
    }

    fn scan(&self, limit: usize, mut visit: impl FnMut(&str) -> Result<()>) -> Result<()> {
        let mut copy = self.file.try_clone()?;
        for (index, entry) in fs_at::read_dir(&mut copy)?.enumerate() {
            if index >= limit + 2 {
                return Err(BAD);
            }
            let entry = entry?;
            let name = entry.name().to_str().ok_or(BAD)?;
            if !matches!(name, "." | "..") {
                visit(name)?;
            }
        }
        Ok(())
    }

    pub(crate) fn check_names(&self, expected: &[(String, bool)]) -> Result<()> {
        let mut found = Vec::new();
        self.scan(expected.len(), |name| {
            found.push(name.to_owned());
            Ok(())
        })?;
        found.sort_unstable();
        // Each expected type is checked on its own handle by child/read.
        if found.iter().ne(expected.iter().map(|(name, _)| name)) {
            return Err(BAD);
        }
        Ok(())
    }

    fn open(&self, name: &str, directory: bool) -> Result<(File, Id)> {
        if !paths::component(name) {
            return Err(BAD);
        }
        let key = paths::comparison_key(name);
        let mut exact = false;
        self.scan(100_000, |found| {
            if paths::comparison_key(found) == key {
                if exact || found != name {
                    return Err(BAD);
                }
                exact = true;
            }
            Ok(())
        })?;
        if !exact {
            return Err(Failure::io(io::ErrorKind::NotFound));
        }
        let mut opts = fs_at::OpenOptions::default();
        opts.read(true).follow(false);
        let handle = if directory {
            opts.open_dir_at(&self.file, name)
        } else {
            opts.open_at(&self.file, name)
        }
        .map_err(|err| {
            let failure = Failure::from(err);
            if failure.0 == io::ErrorKind::NotFound {
                BAD
            } else {
                failure
            }
        })?;
        let (id, _) = info(&handle, directory)?;
        if id.0 != self.ids.first().ok_or(BAD)?.0 || self.ids.contains(&id) {
            return Err(BAD);
        }
        Ok((handle, id))
    }

    pub(crate) fn entries(&self) -> Result<Vec<(String, bool)>> {
        let mut names = Vec::new();
        self.scan(100_000, |name| {
            if names.len() >= 100_000 || !paths::component(name) {
                return Err(BAD);
            }
            names.push(name.to_owned());
            Ok(())
        })?;
        if !paths::distinct(names.iter().map(String::as_str)) {
            return Err(BAD);
        }
        names.sort_unstable();
        let mut opts = fs_at::OpenOptions::default();
        opts.read(true).follow(false);
        names
            .into_iter()
            .map(|name| {
                // open_at accepts either file type. Classify the held object
                // and reject invalid attributes before traversing any child.
                let handle = opts.open_at(&self.file, &name)?;
                let dir = handle.metadata()?.is_dir();
                let (id, _) = info(&handle, dir)?;
                if id.0 != self.ids.first().ok_or(BAD)?.0 || self.ids.contains(&id) {
                    return Err(BAD);
                }
                Ok((name, dir))
            })
            .collect()
    }

    pub(crate) fn read_path(&self, path: &str) -> Result<File> {
        if !paths::valid(path) {
            return Err(BAD);
        }
        match path.rsplit_once('/') {
            Some((parent, name)) => self.relative(parent, false)?.read(name),
            None => self.read(path),
        }
    }

    pub(crate) fn read(&self, name: &str) -> Result<File> {
        Ok(self.open(name, false)?.0)
    }
    pub(crate) fn child(&self, name: &str) -> Result<Self> {
        let (file, id) = self.open(name, true)?;
        let mut child = self.clone();
        child.parents.push(self.file.clone());
        child.ids.push(id);
        child.file = Arc::new(file);
        Ok(child)
    }

    pub(crate) fn relative(&self, path: &str, create: bool) -> Result<Self> {
        if create || !paths::valid(path) || path.split('/').count() > 64 {
            return Err(BAD);
        }
        path.split('/')
            .try_fold(self.clone(), |parent, name| parent.child(name))
    }
}
