use super::*;
pub struct AccessFile {
    dir: Directory,
    name: String,
    file: File,
    stamp: Stamp,
    removed: bool,
}
impl Directory {
    fn outside(&self, other: &Self) -> Result<()> {
        let mut ancestor = self.file.try_clone()?;
        for _ in 0..256 {
            let id = object(&ancestor)?;
            ensure(id != other.identity())?;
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
        self.controlled()?;
        vault.verify()?;
        self.outside(vault)?;
        vault.outside(self)?;
        self.access_file(format!("gateway-{id}-{}.key", uuid::Uuid::now_v7()), key)
    }
    /// Only for the dedicated, empty credential directory of a reviewed launch.
    pub fn engine_file(&self, key: &str) -> Result<AccessFile> {
        self.controlled()?;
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

// A disposable sibling of the key, never the key itself. The unconfined
// watcher must be able to open this exact object for writing on both sides
// of the probe. Neither side writes through the trial descriptor.
#[cfg(any(test, target_os = "linux"))]
impl Directory {
    const CONTROL: &'static str = "write-control";
    const SENTINEL: &'static str =
        "0000000000000000000000000000000000000000000000000000000000000000";

    pub fn write_control(&self) -> Result<AccessFile> {
        self.controlled()?;
        self.access_file(Self::CONTROL.to_owned(), Self::SENTINEL)
    }

    pub fn read_control(&self) -> Result<AccessFile> {
        self.controlled()?;
        self.access_file("read-control".to_owned(), Self::SENTINEL)
    }

    pub fn read_control_denied(&self) -> Result<bool> {
        self.controlled()?;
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
        self.controlled()?;
        self.require_private_data(Self::CONTROL)?;
        let mut original = self.read(Self::CONTROL)?;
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
