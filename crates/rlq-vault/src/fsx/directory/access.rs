use super::*;
pub struct AccessFile {
    dir: Directory,
    name: String,
    file: File,
    stamp: Stamp,
    removed: bool,
}
impl Directory {
    pub(crate) fn separate(&self, other: &Self) -> Result<()> {
        self.outside(other)?;
        other.outside(self)
    }
    pub(crate) fn outside(&self, other: &Self) -> Result<()> {
        self.walk_ancestors(|_, id| ensure(id != other.identity()))
    }
    pub(super) fn walk_ancestors(
        &self,
        mut visit: impl FnMut(&File, Object) -> Result<()>,
    ) -> Result<()> {
        let mut ancestor = self.file.try_clone()?;
        for _ in 0..256 {
            let id = object(&ancestor)?;
            visit(&ancestor, id)?;
            let parent = File::from(fs::openat(
                &ancestor,
                "..",
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
                Mode::empty(),
            )?);
            if object(&parent)? == id {
                return Ok(());
            }
            ancestor = parent;
        }
        Err(INVALID)
    }
    pub fn gateway_file(&self, vault: &Self, id: uuid::Uuid, key: &str) -> Result<AccessFile> {
        self.require_local_write()?;
        vault.verify()?;
        self.separate(vault)?;
        self.access_file(format!("gateway-{id}-{}.key", uuid::Uuid::now_v7()), key)
    }
    /// Observe an existing gateway credential without taking removal authority.
    pub fn gateway_stamp(&self, vault_id: uuid::Uuid, name: &str) -> Result<Stamp> {
        self.gateway_secret(vault_id, name, None)
            .map(|(stamp, _)| stamp)
    }
    /// Reopen only the private file selected in the owner's receipt.
    pub fn read_gateway(
        &self,
        vault_id: uuid::Uuid,
        name: &str,
        expected: &Stamp,
    ) -> Result<Zeroizing<[u8; 64]>> {
        self.gateway_secret(vault_id, name, Some(expected))
            .map(|(_, key)| key)
    }
    fn gateway_secret(
        &self,
        vault_id: uuid::Uuid,
        name: &str,
        expected: Option<&Stamp>,
    ) -> Result<(Stamp, Zeroizing<[u8; 64]>)> {
        use std::os::unix::fs::FileExt;
        crate::records::id(&vault_id.to_string()).map_err(|_| INVALID)?;
        let token = name
            .strip_prefix(&format!("gateway-{vault_id}-"))
            .and_then(|s| s.strip_suffix(".key"))
            .ok_or(INVALID)?;
        crate::records::id(token).map_err(|_| INVALID)?;
        self.require_local_write()?;
        let file = self.read(name)?;
        let check = || -> Result<Stamp> {
            self.require_local_write()?;
            self.check_private_file(name, &file)?;
            let stamp = Stamp::read(&file)?;
            ensure(stamp.len == 64 && expected.is_none_or(|s| *s == stamp))?;
            Ok(stamp)
        };
        let before = check()?;
        let mut key = Zeroizing::new([0; 64]);
        file.read_exact_at(key.as_mut(), 0)?;
        ensure(key.iter().all(|&b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))?;
        self.check_alias(name)?;
        ensure(check()? == before)?;
        Ok((before, key))
    }
    /// Only for the dedicated, empty credential directory of a reviewed launch.
    pub fn engine_file(&self, key: &str) -> Result<AccessFile> {
        self.require_local_write()?;
        ensure(self.entries()?.is_empty())?;
        self.access_file(format!("engine-{}.key", uuid::Uuid::now_v7()), key)
    }
    fn access_file(&self, name: String, key: &str) -> Result<AccessFile> {
        ensure(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let dir = self.copy_handle()?;
        let mut file = self.fresh(&name)?;
        file.write_all(key.as_bytes())?;
        self.finish(&name, file.try_clone()?)?;
        let stamp = Stamp::read(&file)?;
        Ok(AccessFile {
            dir,
            removed: false,
            name,
            file,
            stamp,
        })
    }
}
impl AccessFile {
    /// Bind a launch rule to the already-held file, never a fresh path lookup.
    pub fn identity(&self) -> Result<Object> {
        self.verify()?;
        object(&self.file)
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    fn verify(&self) -> Result<()> {
        self.dir.require_private_data(&self.name)?;
        self.dir.same(&self.name, &self.file)?;
        ensure(Stamp::read(&self.file)? == self.stamp && self.stamp.len == 64)
    }
    pub fn read(&self, home: &Directory) -> Result<Zeroizing<[u8; 64]>> {
        use std::os::unix::fs::FileExt;
        ensure(home.identity() == self.dir.identity())?;
        self.verify()?;
        let mut data = Zeroizing::new([0; 64]);
        self.file.read_exact_at(data.as_mut(), 0)?;
        self.verify()?;
        Ok(data)
    }
    pub fn remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        self.verify()?;
        fs::unlinkat(&self.dir.file, &self.name, AtFlags::empty())?;
        self.dir.file.sync_all()?;
        self.removed = true;
        Ok(())
    }
}
impl Drop for AccessFile {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn gateway_receipt_requires_same_private_file_and_canonical_name() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use uuid::Uuid;
    let mut session = DiagnosticSession::create()?;
    let root = Directory::absolute(session.path())?;
    let keys = root.child("keys")?;
    let vault = root.child("work")?;
    let id = Uuid::now_v7();
    let secret = "a1".repeat(32);
    let owner = keys.gateway_file(&vault, id, &secret)?;
    let name = owner.name();
    let stamp = keys.gateway_stamp(id, name)?;
    ensure(keys.read_gateway(id, name, &stamp)?.as_ref() == secret.as_bytes())?;
    assert!(keys.gateway_stamp(Uuid::now_v7(), name).is_err());
    assert!(keys.read_gateway(Uuid::now_v7(), name, &stamp).is_err());
    let other = keys.gateway_file(&vault, id, &secret)?;
    assert!(keys.read_gateway(id, other.name(), &stamp).is_err());
    drop(other);
    let folder = session.path().join("keys");
    let path = folder.join(name);
    let held = folder.join("held.key");
    std::fs::rename(&path, &held)?;
    assert!(keys.read_gateway(id, name, &stamp).is_err());
    symlink(&held, &path)?;
    assert!(keys.gateway_stamp(id, name).is_err());
    std::fs::remove_file(&path)?;
    std::fs::hard_link(&held, &path)?;
    assert!(keys.gateway_stamp(id, name).is_err());
    std::fs::remove_file(&path)?;
    let replacement = keys.access_file(name.to_owned(), &secret)?;
    assert_ne!(keys.gateway_stamp(id, name)?, stamp);
    assert!(keys.read_gateway(id, name, &stamp).is_err());
    drop(owner);
    let name = replacement.name();
    let current = keys.gateway_stamp(id, name)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640))?;
    assert!(keys.gateway_stamp(id, name).is_err());
    assert!(keys.read_gateway(id, name, &current).is_err());
    std::fs::remove_file(&path)?;
    std::fs::remove_file(&held)?;
    drop(replacement);
    session.remove()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn gateway_receipt_rejects_other_private_files_and_malformed_keys() -> Result<()> {
    use uuid::Uuid;
    let mut session = DiagnosticSession::create()?;
    let keys = Directory::absolute(session.path())?.child("keys")?;
    let id = Uuid::now_v7();
    let token = Uuid::now_v7();
    for name in [
        format!("engine-{token}.key"),
        format!("gateway-{id}-{}.key", Uuid::nil()),
        format!("gateway-{id}-{}.key", token.simple()),
        format!("gateway-{id}-{token}.key.old"),
    ] {
        let other = keys.access_file(name, Directory::SENTINEL)?;
        assert!(keys.gateway_stamp(id, other.name()).is_err());
        assert!(keys.read_gateway(id, other.name(), &other.stamp).is_err());
    }
    let name = format!("gateway-{id}-{token}.key");
    for bytes in [
        "A".repeat(64),
        "x".repeat(64),
        "0".repeat(63),
        "0".repeat(65),
    ] {
        let mut file = keys.fresh(&name)?;
        file.write_all(bytes.as_bytes())?;
        keys.finish(&name, file.try_clone()?)?;
        let stamp = Stamp::read(&file)?;
        assert!(keys.gateway_stamp(id, &name).is_err());
        assert!(keys.read_gateway(id, &name, &stamp).is_err());
        std::fs::remove_file(session.path().join("keys").join(&name))?;
    }
    session.remove()
}

// A disposable sibling of the key, never the key itself. The unconfined
// watcher must be able to open this exact object for writing on both sides
// of the probe. Neither side writes through the trial descriptor.
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
impl Directory {
    const CONTROL: &'static str = "write-control";
    const SENTINEL: &'static str =
        "0000000000000000000000000000000000000000000000000000000000000000";

    pub fn write_control(&self) -> Result<AccessFile> {
        self.require_local_write()?;
        self.access_file(Self::CONTROL.to_owned(), Self::SENTINEL)
    }

    pub fn read_control(&self) -> Result<AccessFile> {
        self.require_local_write()?;
        self.access_file("read-control".to_owned(), Self::SENTINEL)
    }

    pub fn read_control_denied(&self) -> Result<bool> {
        self.require_local_write()?;
        let stat = fs::statat(&self.file, "read-control", AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(
            FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_nlink == 1
                && stat.st_uid == rustix::process::geteuid().as_raw()
                && stat.st_size == 64
                && stat.st_mode & 0o7777 == 0o600,
        )?;
        let denied = match fs::openat(
            &self.file,
            "read-control",
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(_) => false,
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM) => true,
            Err(e) => return Err(e.into()),
        };
        let after = fs::statat(&self.file, "read-control", AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(stat.st_dev == after.st_dev && stat.st_ino == after.st_ino)?;
        Ok(denied)
    }

    pub fn write_control_denied(&self) -> Result<bool> {
        self.require_local_write()?;
        self.require_private_data(Self::CONTROL)?;
        self.check_control_write(self.read(Self::CONTROL)?)
    }

    /// The quantizer probe runs inside a private working directory without
    /// permission to list it. Only the read sentinel may be opened for data.
    #[cfg(target_os = "macos")]
    pub fn quantizer_worker_controls() -> Result<()> {
        Self::quantizer_controls_at(fs::CWD)
    }

    #[cfg(target_os = "macos")]
    fn quantizer_controls_at(dir: std::os::fd::BorrowedFd<'_>) -> Result<()> {
        const READ: &str = "read-control";
        let inspect = |name: &str| -> Result<_> {
            let stat = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            ensure(stat.st_uid == rustix::process::geteuid().as_raw())?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            if name == "." {
                ensure(kind == FileType::Directory && stat.st_mode & 0o7777 == 0o700)?;
            } else {
                ensure(
                    kind == FileType::RegularFile
                        && stat.st_mode & 0o7777 == 0o600
                        && stat.st_nlink == 1
                        && stat.st_size == 64,
                )?;
            }
            Ok((stat.st_dev, stat.st_ino))
        };
        let snapshot =
            || -> Result<_> { Ok((inspect(".")?, inspect(READ)?, inspect(Self::CONTROL)?)) };
        let before = snapshot()?;
        ensure(before.1 != before.2)?;
        let flags = OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let mut file = File::from(fs::openat(
            dir,
            READ,
            flags | OFlags::RDONLY,
            Mode::empty(),
        )?);
        let held = fs::fstat(&file)?;
        ensure((held.st_dev, held.st_ino) == before.1)?;
        let stamp = Stamp::read(&file)?;
        ensure(stamp.len == 64)?;
        let mut data = [0; 64];
        file.read_exact(&mut data)?;
        ensure(data == Self::SENTINEL.as_bytes())?;
        // No creation, truncation or writes, even if the policy is absent.
        for (name, mode) in [
            (READ, OFlags::WRONLY),
            (Self::CONTROL, OFlags::RDONLY),
            (Self::CONTROL, OFlags::WRONLY),
            (".", OFlags::DIRECTORY | OFlags::RDONLY),
        ] {
            ensure(matches!(
                fs::openat(dir, name, flags | mode, Mode::empty()),
                Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM)
            ))?;
        }
        ensure(Stamp::read(&file)? == stamp && snapshot()? == before)
    }

    // The worker has no directory listing permission. Only the watcher
    // inventories the directory and checks aliases around this operation.
    #[cfg(target_os = "linux")]
    pub fn restricted_worker_controls() -> Result<()> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let parent = fs::open("..", flags, Mode::empty())?;
        let keys = Self::trusted(File::from(fs::openat(
            &parent,
            "keys",
            flags,
            Mode::empty(),
        )?))?;
        keys.controlled()?;
        ensure(mount(&keys.file)? == mount(&File::from(parent))?)?;
        let listing = fs::openat(
            &keys.file,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        );
        ensure(matches!(
            listing,
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM)
        ))?;
        let stat = fs::statat(&keys.file, Self::CONTROL, AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(
            FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_nlink == 1
                && stat.st_size == 64
                && stat.st_uid == rustix::process::geteuid().as_raw()
                && stat.st_mode & 0o7777 == 0o600,
        )?;
        let marker = File::from(fs::openat(
            &keys.file,
            Self::CONTROL,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let held = fs::fstat(&marker)?;
        ensure(stat.st_dev == held.st_dev && stat.st_ino == held.st_ino)?;
        ensure(keys.check_control_write(marker)? && keys.read_control_denied()?)
    }

    fn check_control_write(&self, mut original: File) -> Result<bool> {
        self.same(Self::CONTROL, &original)?;
        let meta = original.metadata()?;
        ensure(
            meta.is_file()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o7777 == 0o600,
        )?;
        let before = Stamp::read(&original)?;
        ensure(before.len == 64)?;
        let mut data = [0; 64];
        original.read_exact(&mut data)?;
        ensure(data == Self::SENTINEL.as_bytes())?;
        // Only the write-open itself can establish a denial. A missing
        // object or failure to inspect the directory is inconclusive.
        let denied = match fs::openat(
            &self.file,
            Self::CONTROL,
            OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(fd) => {
                ensure(Stamp::read(&File::from(fd))? == before)?;
                false
            }
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM) => true,
            Err(e) => return Err(e.into()),
        };
        self.same(Self::CONTROL, &original)?;
        ensure(Stamp::read(&original)? == before)?;
        Ok(denied)
    }
}

#[cfg(target_os = "macos")]
#[test]
fn unsandboxed_quantizer_controls_fail_without_mutation() -> Result<()> {
    use std::os::fd::AsFd;
    let mut session = DiagnosticSession::create()?;
    let work = Directory::absolute(session.path())?.child("work")?;
    let mut read = work.read_control()?;
    let mut write = work.write_control()?;
    assert!(!work.read_control_denied()? && !work.write_control_denied()?);
    assert!(Directory::quantizer_controls_at(work.file.as_fd()).is_err());
    for marker in [&read, &write] {
        ensure(marker.read(&work)?.as_ref() == Directory::SENTINEL.as_bytes())?;
    }
    read.remove()?;
    write.remove()?;
    session.remove()
}
