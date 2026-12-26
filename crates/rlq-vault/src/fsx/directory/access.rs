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
