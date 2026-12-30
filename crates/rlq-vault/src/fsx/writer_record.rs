//! Evidence for one acquisition of an OS lock. Neither a stale record nor
//! a successful read grants authority to write.
use super::{Failure, Stamp};
use std::{
    fs::File,
    io::{ErrorKind, Seek, Write},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Failure>;
const INVALID: Failure = Failure::io(ErrorKind::InvalidData);

pub(super) struct Ownership {
    pid: u32,
    stamp: Stamp,
    bytes: Vec<u8>,
}

impl Ownership {
    /// Caller already holds an exclusive lock on this precise handle and
    /// must separately sync the parent and recheck the named file.
    pub(super) fn publish(
        file: &mut File,
        host: Uuid,
        mut verify: impl FnMut(&File) -> Result<()>,
    ) -> Result<Self> {
        crate::records::id(&host.to_string()).map_err(|_| INVALID)?;
        let pid = std::process::id();
        let bytes = serde_json::to_vec(&serde_json::json!({
            "pid": pid,
            "host": host,
            "instance": Uuid::now_v7(),
            "started_at": jiff::Timestamp::now().to_string()
        }))
        .map_err(|_| INVALID)?;
        if bytes.len() > 4096 || pid == 0 {
            return Err(INVALID);
        }
        verify(file)?;
        file.rewind()?;
        file.set_len(0)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        verify(file)?;
        let owner = Self {
            pid,
            stamp: Stamp::read(file)?,
            bytes,
        };
        owner.verify(file)?;
        Ok(owner)
    }

    pub(super) fn verify(&self, file: &File) -> Result<()> {
        if self.pid != std::process::id()
            || self.stamp.len != self.bytes.len() as u64
            || Stamp::read(file)? != self.stamp
        {
            return Err(INVALID);
        }
        let mut data = vec![0; self.bytes.len()];
        #[cfg(unix)]
        std::os::unix::fs::FileExt::read_exact_at(file, &mut data, 0)?;
        #[cfg(windows)]
        if std::os::windows::fs::FileExt::seek_read(file, &mut data, 0)? != data.len() {
            return Err(INVALID);
        }
        if data != self.bytes || Stamp::read(file)? != self.stamp {
            return Err(INVALID);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[test]
fn ownership_readback_detects_coarse_timestamps_and_late_changes() -> Result<()> {
    use std::os::unix::fs::{FileExt, OpenOptionsExt};
    let temp = std::env::temp_dir().canonicalize()?;
    let path = temp.join(super::temporary()?);
    let mut file = File::options()
        .mode(0o600)
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)?;
    file.lock()?;
    let host = Uuid::now_v7();
    let mut owner = Ownership::publish(&mut file, host, |_| Ok(()))?;
    file.write_all_at(b"!", 0)?;
    file.sync_all()?;
    // Simulate a volume that reports identical metadata after an overwrite.
    owner.stamp = Stamp::read(&file)?;
    assert_eq!(owner.verify(&file), Err(INVALID));

    let mut checks = 0;
    let result = Ownership::publish(&mut file, host, |handle| {
        checks += 1;
        if checks == 2 {
            handle.write_all_at(b"!", 0)?;
            handle.sync_all()?;
        }
        Ok(())
    });
    assert_eq!(result.err(), Some(INVALID));
    assert_eq!(checks, 2);
    drop(file);
    std::fs::remove_file(path)?;
    Ok(())
}
