//! Prepare an exclusively created private sibling. Publication, directory
//! sync and reconciliation remain separate from successful staging.
use super::{Failure, Stamp, Step};
use std::{
    fs::File,
    io::{ErrorKind, Seek, Write},
};

const INVALID: Failure = Failure::io(ErrorKind::InvalidData);

pub(super) fn stage(
    file: &mut File,
    data: &[u8],
    mut observe: impl FnMut(Step),
    mut binding: impl FnMut(&File) -> Result<(), Failure>,
) -> Result<(), Failure> {
    observe(Step::Created);
    binding(file)?;
    if Stamp::read(file)?.len != 0 || file.stream_position()? != 0 {
        return Err(INVALID);
    }
    file.write_all(data)?;
    observe(Step::Written);
    file.flush()?;
    observe(Step::Flushed);
    file.sync_all()?;
    observe(Step::Synced);
    binding(file)?;
    readback(file, data)?;
    binding(file)
}

pub(super) fn readback(file: &File, data: &[u8]) -> Result<(), Failure> {
    let before = Stamp::read(file)?;
    if before.len != data.len() as u64 {
        return Err(INVALID);
    }
    // Metadata can include private key material. Wipe scratch on every exit.
    let mut scratch = zeroize::Zeroizing::new([0u8; 8192]);
    let mut offset = 0;
    for chunk in data.chunks(scratch.len()) {
        let buf = scratch.get_mut(..chunk.len()).ok_or(INVALID)?;
        #[cfg(unix)]
        std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)?;
        #[cfg(windows)]
        if std::os::windows::fs::FileExt::seek_read(file, buf, offset)? != buf.len() {
            return Err(INVALID);
        }
        if buf != chunk {
            return Err(INVALID);
        }
        offset = offset.checked_add(chunk.len() as u64).ok_or(INVALID)?;
    }
    if Stamp::read(file)? != before {
        return Err(INVALID);
    }
    Ok(())
}
