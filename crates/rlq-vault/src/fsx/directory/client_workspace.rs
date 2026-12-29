//! A pinned client copy and a separate writable scratch tree. The caller
//! verifies the publisher and stops the isolated client before cleanup.
use super::*;
use std::path::{Path, PathBuf};

const PROGRAM: &str = "client";
const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 16;

pub struct ClientWorkspace {
    session: DiagnosticSession,
    binary: PathBuf,
    work: PathBuf,
    keys: Directory,
    scratch: Directory,
    handle: File,
    stamp: Option<Stamp>,
    closed: bool,
}

impl ClientWorkspace {
    pub fn stage(source: &Path, sha256: &str) -> Result<Self> {
        ensure(
            sha256.len() == 64
                && sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        )?;
        let parent = source.parent().ok_or(INVALID)?;
        let name = source.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
        let origin = Directory::absolute(parent)?;
        let file = origin.read(name)?;
        let stamp = Stamp::read(&file)?;
        let meta = file.metadata()?;
        ensure(
            (1..=1 << 30).contains(&stamp.len)
                && meta.mode() & 0o7122 == 0o100
                && (meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw())
                && source.canonicalize()?.as_os_str() == source.as_os_str(),
        )?;
        let session = DiagnosticSession::create()?;
        let root = Directory::absolute(session.path())?;
        let keys = root.child("keys")?;
        let scratch = root.child("work")?;
        session.verify()?;
        let (unit, free) = keys.available()?;
        crate::fsx::space([stamp.len], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let handle = keys.fresh(PROGRAM)?;
        let mut workspace = Self {
            binary: session.path().join("keys").join(PROGRAM),
            work: session.path().join("work"),
            keys,
            scratch,
            session,
            handle,
            stamp: None,
            closed: false,
        };
        Directory::copy_into(
            file.try_clone()?,
            &mut workspace.handle,
            stamp,
            sha256,
            |_| Ok(()),
        )?;
        workspace
            .keys
            .finish(PROGRAM, workspace.handle.try_clone()?)?;
        workspace
            .keys
            .check_private_file(PROGRAM, &workspace.handle)?;
        let pinned = Stamp::read(&workspace.handle)?;
        let copy = workspace.keys.read(PROGRAM)?;
        ensure(pinned.len == stamp.len && Stamp::read(&copy)? == pinned)?;
        // Close the writable descriptor before granting owner execute.
        workspace.handle = copy;
        ensure(
            crate::records::hex_digest(crate::disk::sha(workspace.handle.try_clone()?)?) == sha256,
        )?;
        ensure(Stamp::read(&workspace.handle)? == pinned)?;
        let current = Directory::absolute(parent)?;
        ensure(current.identity() == origin.identity())?;
        current.same(name, &file)?;
        ensure(Stamp::read(&file)? == stamp)?;
        workspace.check_folders()?;
        ensure(workspace.scratch.entries()?.is_empty())?;
        fs::fchmod(&workspace.handle, Mode::RUSR | Mode::XUSR)?;
        let armed = Stamp::read(&workspace.handle)?;
        ensure(
            Stamp {
                changed: pinned.changed,
                ..armed
            } == pinned,
        )?;
        workspace.stamp = Some(armed);
        workspace.verify()?;
        Ok(workspace)
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }
    pub fn work(&self) -> &Path {
        &self.work
    }

    fn check_folders(&self) -> Result<()> {
        let root = Directory::absolute(self.session.path())?;
        for dir in [&root, &self.keys, &self.scratch] {
            dir.require_local_write()?;
            ensure(dir.file.metadata()?.mode() & 0o7777 == 0o700)?;
        }
        root.same("keys", &self.keys.file)?;
        root.same("work", &self.scratch.file)?;
        ensure(self.keys.identity() != self.scratch.identity())?;
        self.keys.same(PROGRAM, &self.handle)
    }

    pub fn verify(&self) -> Result<()> {
        self.check_folders()?;
        let meta = self.handle.metadata()?;
        ensure(
            !self.closed
                && meta.mode() & 0o7777 == 0o500
                && meta.uid() == rustix::process::geteuid().as_raw()
                && Some(Stamp::read(&self.handle)?) == self.stamp,
        )
    }

    pub fn finish(mut self) -> Result<()> {
        self.cleanup()
    }

    fn cleanup(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        // Revoke on the original descriptor, including after a rename. Never
        // remove a replacement or adopt a changed program during cleanup.
        let check = if self.stamp.is_some() {
            self.verify()
        } else {
            self.check_folders()
        };
        self.closed = true;
        fs::fchmod(&self.handle, Mode::RUSR | Mode::WUSR)?;
        check?;
        self.keys.check_private_file(PROGRAM, &self.handle)?;
        fs::unlinkat(&self.keys.file, PROGRAM, AtFlags::empty())?;
        self.keys.file.sync_all()?;
        let mut remaining = MAX_ENTRIES;
        let tree = collect(&self.scratch, 0, &mut remaining)?;
        purge(&self.scratch, tree, &|| {
            let root = Directory::absolute(self.session.path())?;
            root.same("work", &self.scratch.file)?;
            self.scratch.require_local_write()
        })?;
        self.session.remove()
    }
}

impl Drop for ClientWorkspace {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

// Inspect the complete bounded tree before deleting any client output.
// A symlink is only ever inspected and unlinked as a directory entry.
struct Entry {
    name: String,
    stat: fs::Stat,
    children: Vec<Entry>,
}

fn collect(dir: &Directory, depth: usize, remaining: &mut usize) -> Result<Vec<Entry>> {
    ensure(depth <= MAX_DEPTH)?;
    dir.verify()?;
    let mut entries = Vec::new();
    for entry in fs::Dir::read_from(&dir.file)? {
        let entry = entry?;
        let name = entry.file_name().to_str().map_err(|_| INVALID)?;
        if matches!(name, "." | "..") {
            continue;
        }
        *remaining = remaining.checked_sub(1).ok_or(INVALID)?;
        let stat = fs::statat(&dir.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(
            stat.st_uid == rustix::process::geteuid().as_raw()
                && stat.st_dev == fs::fstat(&dir.file)?.st_dev,
        )?;
        let children = match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => {
                ensure(stat.st_mode & 0o022 == 0)?;
                let child = dir.child(name)?;
                ensure(fs::fstat(&child.file)?.st_ino == stat.st_ino)?;
                collect(&child, depth + 1, remaining)?
            }
            FileType::RegularFile | FileType::Symlink if stat.st_nlink == 1 => vec![],
            _ => return Err(INVALID),
        };
        entries.push(Entry {
            name: name.into(),
            stat,
            children,
        });
    }
    Ok(entries)
}

fn purge(dir: &Directory, entries: Vec<Entry>, check: &impl Fn() -> Result<()>) -> Result<()> {
    for Entry {
        name,
        stat,
        children,
    } in entries
    {
        let verify = || -> Result<()> {
            check()?;
            dir.verify()?;
            let now = fs::statat(&dir.file, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            ensure(
                stat.st_dev == now.st_dev
                    && stat.st_ino == now.st_ino
                    && stat.st_uid == now.st_uid
                    && stat.st_mode == now.st_mode
                    && (FileType::from_raw_mode(now.st_mode) == FileType::Directory
                        || now.st_nlink == 1),
            )
        };
        let flags = if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
            let child = dir.child(&name)?;
            verify()?;
            ensure(fs::fstat(&child.file)?.st_ino == stat.st_ino)?;
            purge(&child, children, check)?;
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        };
        verify()?;
        fs::unlinkat(&dir.file, name.as_str(), flags)?;
    }
    dir.file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const DATA: &[u8] = b"inert client fixture";

    fn fixture(test: impl FnOnce(&Path, &str) -> Result<()>) -> Result<()> {
        let mut source = DiagnosticSession::create()?;
        let path = source.path().join("work/original");
        std::fs::write(&path, DATA)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o500))?;
        let original = Stamp::read(&File::open(&path)?)?;
        test(&path, &crate::records::digest(DATA))?;
        assert_eq!(Stamp::read(&File::open(&path)?)?, original);
        assert_eq!(std::fs::read(&path)?, DATA);
        std::fs::remove_file(path)?;
        source.remove()
    }

    #[test]
    fn client_workspace_copies_only_pinned_regular_executable() -> Result<()> {
        fixture(|source, sha| {
            assert!(ClientWorkspace::stage(source, &"0".repeat(64)).is_err());
            assert!(ClientWorkspace::stage(source, &sha.to_ascii_uppercase()).is_err());
            let alias = source.with_file_name("alias");
            symlink(source, &alias)?;
            assert!(ClientWorkspace::stage(&alias, sha).is_err());
            std::fs::remove_file(alias)?;
            for explicit in [true, false] {
                let space = ClientWorkspace::stage(source, sha)?;
                let root = space.session.path().to_path_buf();
                assert!(root.starts_with("/private/tmp"));
                assert!(!space.binary().starts_with(space.work()));
                assert_eq!(space.binary().metadata()?.mode() & 0o7777, 0o500);
                assert_eq!(std::fs::read(space.binary())?, DATA);
                assert_eq!(std::fs::read_dir(space.work())?.count(), 0);
                let nested = space.work().join(".state/.private");
                std::fs::create_dir_all(&nested)?;
                std::fs::write(nested.join(".hidden"), b"scratch")?;
                symlink(source, nested.join("link"))?;
                symlink(source.parent().ok_or(INVALID)?, nested.join("directory"))?;
                space.verify()?;
                if explicit {
                    space.finish()?;
                } else {
                    drop(space);
                }
                assert!(!root.try_exists()?);
            }
            Ok(())
        })
    }

    #[test]
    fn client_workspace_rejects_replacement_and_disarms_only_original() -> Result<()> {
        fixture(|source, sha| {
            let space = ClientWorkspace::stage(source, sha)?;
            let root = space.session.path().to_path_buf();
            let binary = space.binary().to_path_buf();
            let prior = binary.with_file_name("prior");
            std::fs::rename(&binary, &prior)?;
            std::fs::write(&binary, DATA)?;
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o500))?;
            assert!(space.verify().is_err());
            assert!(space.finish().is_err());
            assert_eq!(prior.metadata()?.mode() & 0o111, 0);
            assert_eq!(binary.metadata()?.mode() & 0o7777, 0o500);
            std::fs::remove_file(prior)?;
            std::fs::remove_file(binary)?;
            for sub in ["work", "keys"] {
                std::fs::remove_dir(root.join(sub))?;
            }
            std::fs::remove_dir(root)?;
            Ok(())
        })
    }

    #[test]
    fn client_workspace_refuses_changed_work_links_and_excess_entries() -> Result<()> {
        fixture(|source, sha| {
            let space = ClientWorkspace::stage(source, sha)?;
            let prior = space.work().with_file_name("saved");
            std::fs::rename(space.work(), &prior)?;
            symlink(source.parent().ok_or(INVALID)?, space.work())?;
            assert!(space.verify().is_err());
            std::fs::remove_file(space.work())?;
            std::fs::rename(prior, space.work())?;
            let one = space.work().join("one");
            let two = space.work().join("two");
            std::fs::write(&one, b"x")?;
            std::fs::hard_link(&one, &two)?;
            assert!(collect(&space.scratch, 0, &mut 2).is_err());
            std::fs::remove_file(&two)?;
            std::fs::write(&two, b"y")?;
            assert!(collect(&space.scratch, 0, &mut 1).is_err());
            let nested = space.work().join("nested");
            std::fs::create_dir(nested)?;
            assert!(collect(&space.scratch, MAX_DEPTH, &mut 3).is_err());
            assert_eq!(std::fs::read(&one)?, b"x");
            space.finish()
        })
    }
}
