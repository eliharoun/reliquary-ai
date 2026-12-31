//! Read-only Windows handles for vault, evidence and program inspection.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Id(u64, u64);

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Stamp {
    id: Id,
    pub(crate) len: u64,
    created: u64,
    modified: u64,
}

// Only a successful enumeration with no match can establish absence.
// Disappearing handles and previously observed names invalidate the read.
fn observed(err: io::Error) -> Failure {
    let failure = Failure::from(err);
    if failure.0 == io::ErrorKind::NotFound {
        BAD
    } else {
        failure
    }
}

fn info(handle: &File, directory: bool) -> Result<(Id, file::Information)> {
    let meta = file::information(handle).map_err(observed)?;
    let attrs = meta.file_attributes();
    let id = Id(meta.volume_serial_number(), meta.file_index());
    if !file::typ(handle).map_err(observed)?.is_disk()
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
    parents: Vec<(Arc<File>, Arc<str>)>,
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

    fn scan(parent: &File, limit: usize, mut visit: impl FnMut(&str) -> Result<()>) -> Result<()> {
        let mut copy = parent.try_clone().map_err(observed)?;
        let mut count = 0usize;
        let maximum = limit.checked_add(2).ok_or(BAD)?;
        for (index, entry) in fs_at::read_dir(&mut copy).map_err(observed)?.enumerate() {
            if index >= maximum {
                return Err(BAD);
            }
            let entry = entry.map_err(observed)?;
            let name = entry.name().to_str().ok_or(BAD)?;
            if matches!(name, "." | "..") {
                continue;
            }
            if count >= limit {
                return Err(BAD);
            }
            count = count.checked_add(1).ok_or(BAD)?;
            visit(name)?;
        }
        Ok(())
    }

    pub(crate) fn check_names(&self, expected: &[(String, bool)]) -> Result<()> {
        let mut found = Vec::new();
        self.check_chain()?;
        Self::scan(&self.file, expected.len(), |name| {
            found.push(name.to_owned());
            Ok(())
        })?;
        self.check_chain()?;
        found.sort_unstable();
        // Each expected type is checked on its own handle by child/read.
        if found.iter().ne(expected.iter().map(|(name, _)| name)) {
            return Err(BAD);
        }
        Ok(())
    }

    fn exact(parent: &File, name: &str) -> Result<bool> {
        let mut spelling = windows_path::ExactName::new(name);
        Self::scan(parent, 100_000, |found| spelling.observe(found))?;
        Ok(spelling.found())
    }

    // fs_at opens directories with delete sharing. A still-valid handle
    // can therefore name a detached subtree. Replay the original spelling
    // at each held parent, including ancestors above the immediate parent.
    // A missing edge here is stale evidence, never an optional missing file.
    fn check_chain(&self) -> Result<()> {
        if self.ids.len() != self.parents.len().checked_add(1).ok_or(BAD)?
            || info(&self.file, true)?.0 != *self.ids.last().ok_or(BAD)?
        {
            return Err(BAD);
        }
        for ((parent, name), edge) in self.parents.iter().zip(self.ids.windows(2)) {
            let [from, to] = edge else { return Err(BAD) };
            if info(parent, true)?.0 != *from
                || !Self::exact(parent, name)?
                || Self::open_seen(parent, name, true)?.1 != *to
            {
                return Err(BAD);
            }
        }
        Ok(())
    }

    // An observation only. A later create must still be exclusive.
    fn present(&self, name: &str) -> Result<bool> {
        if !paths::component(name) {
            return Err(BAD);
        }
        self.check_chain()?;
        if !Self::exact(&self.file, name)? {
            use fs_at::os::windows::OpenOptionsExt as _;
            use windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES;
            // open_path_at opens the reparse point itself. Reject every
            // success, including short aliases, without reading file data.
            let probe = fs_at::OpenOptions::default()
                .desired_access(FILE_READ_ATTRIBUTES)
                .open_path_at(&self.file, name)
                .map(drop);
            windows_path::confirm_missing(probe, || {
                let absent = !Self::exact(&self.file, name)?;
                self.check_chain()?;
                Ok(absent)
            })?;
            return Ok(false);
        }
        Ok(true)
    }

    fn open(&self, name: &str, directory: bool) -> Result<(File, Id)> {
        if !self.present(name)? {
            return Err(Failure::io(io::ErrorKind::NotFound));
        }
        let (handle, id) = Self::open_seen(&self.file, name, directory)?;
        if id.0 != self.ids.first().ok_or(BAD)?.0
            || self.ids.contains(&id)
            || !Self::exact(&self.file, name)?
            || Self::open_seen(&self.file, name, directory)?.1 != id
        {
            return Err(BAD);
        }
        self.check_chain()?;
        Ok((handle, id))
    }

    fn open_seen(parent: &File, name: &str, directory: bool) -> Result<(File, Id)> {
        let mut opts = fs_at::OpenOptions::default();
        opts.read(true).follow(false);
        let handle = if directory {
            opts.open_dir_at(parent, name)
        } else {
            opts.open_at(parent, name)
        }
        .map_err(observed)?;
        let (id, _) = info(&handle, directory)?;
        Ok((handle, id))
    }

    pub(crate) fn entries(&self) -> Result<Vec<(String, bool)>> {
        self.enumerate_with(100_000, |name, folder, _| (name, folder))
    }

    pub(crate) fn staging_members(&self) -> Result<Vec<(String, bool, Id)>> {
        self.identified_members(1024)
    }
    pub(crate) fn identified_members(&self, limit: usize) -> Result<Vec<(String, bool, Id)>> {
        self.enumerate_with(limit, |name, folder, id| (name, folder, id))
    }

    fn enumerate_with<T>(
        &self,
        limit: usize,
        map: impl Fn(String, bool, Id) -> T,
    ) -> Result<Vec<T>> {
        let mut names = Vec::new();
        self.check_chain()?;
        Self::scan(&self.file, limit, |name| {
            if names.len() >= limit || !paths::component(name) {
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
        let entries = names
            .into_iter()
            .map(|name| {
                // open_at accepts either file type. Classify the held object
                // and reject invalid attributes before traversing any child.
                let handle = opts.open_at(&self.file, &name).map_err(observed)?;
                let dir = handle.metadata().map_err(observed)?.is_dir();
                let (id, _) = info(&handle, dir)?;
                if id.0 != self.ids.first().ok_or(BAD)?.0 || self.ids.contains(&id) {
                    return Err(BAD);
                }
                Ok(map(name, dir, id))
            })
            .collect::<Result<Vec<_>>>()?;
        self.check_chain()?;
        Ok(entries)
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
        child.parents.push((self.file.clone(), Arc::from(name)));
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

#[cfg(test)]
mod writer_tests;

#[cfg(test)]
fn test_root(path: &Path) -> Result<Directory> {
    // The temporary path need not satisfy the product's drive spelling
    // policy. Only the test root is trusted, all edges use product opens.
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let (id, _) = info(&handle, true)?;
    Ok(Directory {
        file: Arc::new(handle),
        parents: Vec::new(),
        ids: vec![id],
    })
}

#[cfg(test)]
#[test]
fn held_windows_directories_require_every_original_edge() -> Result<()> {
    use std::fs;
    let path = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&path)?;
    for name in ["old", "new"] {
        let leaf = path.join(name).join("leaf");
        fs::create_dir_all(&leaf)?;
        fs::write(leaf.join("file"), b"fixture")?;
    }
    let root = test_root(&path)?;
    let mut leaf = root.relative("old/leaf", false)?;
    assert!(leaf.read("file").is_ok());
    assert_eq!(
        leaf.read("absent").err(),
        Some(Failure::io(io::ErrorKind::NotFound))
    );
    // Model a replaced ancestor without depending on OS rename rules for
    // directories with open children. The immediate parent is still intact.
    let (_, component) = leaf.parents.first_mut().ok_or(BAD)?;
    *component = Arc::from("new");
    assert_eq!(leaf.read("file").err(), Some(BAD));
    assert_eq!(leaf.read("absent").err(), Some(BAD));
    assert_eq!(leaf.entries().err(), Some(BAD));
    assert_eq!(leaf.check_names(&[("file".to_owned(), false)]), Err(BAD));
    drop(leaf);
    drop(root);
    fs::remove_dir_all(path)?;
    Ok(())
}
