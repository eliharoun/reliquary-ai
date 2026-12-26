//! The caller owns an exclusive private work directory and must verify the
//! connected peer before retaining this observation for shutdown.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EngineSocket {
    parent: Object,
    inode: u64,
    changed: (i128, i128),
}

impl Directory {
    pub fn engine_socket(&self) -> Result<Option<EngineSocket>> {
        self.controlled()?;
        let st = match fs::statat(&self.file, "engine.sock", AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure(
            FileType::from_raw_mode(st.st_mode) == FileType::Socket
                && st.st_uid == rustix::process::geteuid().as_raw()
                && st.st_nlink == 1
                && st.st_dev == fs::fstat(&self.file)?.st_dev,
        )?;
        Ok(Some(EngineSocket {
            parent: self.identity(),
            inode: st.st_ino,
            changed: (st.st_ctime.into(), st.st_ctime_nsec.into()),
        }))
    }

    /// Only after the complete process group has exited. A server may have
    /// already unlinked its own endpoint.
    pub fn remove_engine_socket(&self, expected: EngineSocket) -> Result<()> {
        ensure(self.identity() == expected.parent)?;
        if let Some(current) = self.engine_socket()? {
            ensure(current == expected)?;
            fs::unlinkat(&self.file, "engine.sock", AtFlags::empty())?;
            self.file.sync_all()?;
        }
        Ok(())
    }
}
