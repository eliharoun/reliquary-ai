//! A single disposable listener inside an exclusively held launch directory.
use super::*;
use std::{
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
};

pub struct ProbeSocket {
    dir: Directory,
    root: PathBuf,
    inode: u64,
    listener: UnixListener,
    removed: bool,
}

impl ProbeSocket {
    pub const NAME: &'static str = "other.sock";

    fn inode(dir: &Directory, root: &Path) -> Result<u64> {
        dir.controlled()?;
        ensure(Directory::absolute(root)?.identity() == dir.identity())?;
        let st = fs::statat(&dir.file, Self::NAME, AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(
            FileType::from_raw_mode(st.st_mode) == FileType::Socket
                && st.st_uid == rustix::process::geteuid().as_raw()
                && st.st_nlink == 1
                && st.st_dev == fs::fstat(&dir.file)?.st_dev,
        )?;
        Ok(st.st_ino)
    }

    pub fn bind(root: &Path, expected: Object) -> Result<Self> {
        let dir = Directory::absolute(root)?;
        dir.controlled()?;
        ensure(dir.identity() == expected && dir.entries()?.is_empty())?;
        let listener = UnixListener::bind(root.join(Self::NAME))?;
        let inode = Self::inode(&dir, root)?;
        let guard = Self {
            dir,
            root: root.to_owned(),
            inode,
            listener,
            removed: false,
        };
        guard.listener.set_nonblocking(true)?;
        Ok(guard)
    }

    pub fn listener(&self) -> &UnixListener {
        &self.listener
    }

    fn remove(&mut self) -> Result<()> {
        if !self.removed {
            ensure(Self::inode(&self.dir, &self.root)? == self.inode)?;
            fs::unlinkat(&self.dir.file, Self::NAME, AtFlags::empty())?;
            self.removed = true;
            self.dir.file.sync_all()?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.remove()?;
        ensure(
            self.dir.entries()?.is_empty()
                && Directory::absolute(&self.root)?.identity() == self.dir.identity(),
        )
    }
}
impl Drop for ProbeSocket {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}
