//! Detached media inspection and Unix recovery kit installation.
mod media;
#[cfg(windows)]
pub(crate) use media::Media;
pub mod programs;
use crate::{
    fsx::{Directory, Failure, Stamp},
    records,
};
#[cfg(unix)]
pub use media::Media;
use std::io::{self, Read};

pub const TARGETS: [&str; 5] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-unknown-linux-musl",
    "x86_64-unknown-linux-musl",
];
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
fn bounded(d: &Directory, name: &str, limit: u64) -> Result<(Vec<u8>, Stamp)> {
    let file = d.read(name)?;
    let stamp = Stamp::read(&file)?;
    let mut bytes = Vec::new();
    (&file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit || bytes.len() as u64 != stamp.len || Stamp::read(&file)? != stamp
    {
        return Err(BAD);
    }
    Ok((bytes, stamp))
}

const MAX_INSTALLED: usize = 256;
pub(crate) fn installed_ids(recovery: &Directory) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for (name, dir) in recovery.entries()? {
        if let Some(id) = name.strip_prefix("kit-") {
            if !dir || !records::hex(id, 64) || ids.len() >= MAX_INSTALLED {
                return Err(BAD);
            }
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}
