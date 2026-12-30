//! Read strict tar and ZIP subsets for executable bundles.
//! No archive-owned path, mode or link is handed to filesystem APIs.
use super::*;
use crate::release::Asset;
use flate2::bufread::GzDecoder;
use std::{
    collections::BTreeSet,
    io::{self, BufReader},
};
use tar::{EntryType, Header};

#[cfg(unix)]
pub(super) mod conversion;
mod zip;

#[cfg(all(test, unix))]
mod discovery_tests;

/// Preliminary names and expanded lengths only. The caller must assign
/// roles independently and audit the complete archive before using them.
#[cfg(unix)]
pub(super) fn discover(asset: &Asset, input: impl Read) -> Result<BTreeMap<String, u64>, Error> {
    if asset.size == 0 || asset.size > 8 << 30 {
        return Err(Error::Limit);
    }
    let input = input.take(asset.size);
    let mut scan = Discovery::default();
    if asset.name.ends_with(".tar.gz") {
        scan.tar_gz(input)?;
    } else if asset.name.ends_with(".zip") && asset.size < u64::from(u32::MAX) {
        zip::discover(input, &mut scan)?;
    } else {
        return Err(Error::Limit);
    }
    // An explicit directory must also be the exact parent of a file.
    if scan.inventory.files.is_empty()
        || scan
            .dirs
            .iter()
            .any(|(key, name)| scan.inventory.directories.get(key) != Some(name))
    {
        return Err(Error::Unsafe);
    }
    Ok(scan.inventory.files)
}

#[cfg(unix)]
#[derive(Default)]
struct Discovery {
    inventory: Inventory,
    dirs: BTreeMap<String, String>,
}

#[cfg(unix)]
impl Discovery {
    fn member(&mut self, path: &str, size: u64, directory: bool) -> Result<(), Error> {
        if self.inventory.files.len() + self.dirs.len() >= 4096 {
            return Err(Error::Limit);
        }
        if directory {
            let dir = path.strip_suffix('/').unwrap_or(path);
            let key = dir.to_ascii_lowercase();
            if size != 0
                || dir.len() > 512
                || dir.split('/').count() >= 12
                || !dir.is_ascii()
                || !paths::valid(dir)
                || self.inventory.folded.contains(&key)
                || self.dirs.insert(key, dir.to_owned()).is_some()
            {
                return Err(Error::Unsafe);
            }
            return Ok(());
        }
        if self.dirs.contains_key(&path.to_ascii_lowercase()) {
            return Err(Error::Unsafe);
        }
        // Match the permitted program names solely to apply the same
        // collision and size rules. Never retain the inferred program set.
        let leaf = path.rsplit('/').next().ok_or(Error::Unsafe)?;
        let tool = matches!(leaf, "llama-quantize" | "llama-quantize.exe");
        let kind = if tool
            || matches!(
                leaf,
                "llama-server" | "llama-server.exe" | "llama-cli" | "llama-cli.exe"
            ) {
            Kind::Executable
        } else {
            Kind::File
        };
        self.inventory
            .insert_member(path, kind, size, tool.then_some(path))
    }

    fn tar_gz(&mut self, input: impl Read) -> Result<(), Error> {
        let mut gz = GzDecoder::new(BufReader::new(input));
        loop {
            let mut header = Header::new_ustar();
            gz.read_exact(header.as_mut_bytes())
                .map_err(|_| Error::Content)?;
            if zeros(header.as_bytes()) {
                return Ok(());
            }
            check_header(&mut header)?;
            let name = header.path_bytes();
            let path = std::str::from_utf8(&name).map_err(|_| Error::Unsafe)?;
            let size = header.entry_size().map_err(|_| Error::Content)?;
            let directory = match header.entry_type() {
                EntryType::Regular => false,
                EntryType::Directory => true,
                _ => return Err(Error::Unsafe),
            };
            if header.mode().map_err(|_| Error::Content)? & !0o777 != 0 {
                return Err(Error::Unsafe);
            }
            self.member(path, size, directory)?;
            skip(&mut gz, size)?;
            read_zero(&mut gz, ((512 - size % 512) % 512) as usize)?;
        }
    }
}

#[cfg(unix)]
fn skip(input: &mut impl Read, size: u64) -> Result<(), Error> {
    if io::copy(&mut input.take(size), &mut io::sink()).map_err(|_| Error::Content)? != size {
        return Err(Error::Content);
    }
    Ok(())
}

#[derive(Debug)]
pub struct Report {
    pub sha256: String,
    pub publisher_checked: bool,
    pub files: BTreeMap<String, String>,
}

struct Hashing<R> {
    input: R,
    hash: Sha256,
    bytes: u64,
}
impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        self.hash
            .update(buf.get(..n).ok_or(io::ErrorKind::InvalidData)?);
        self.bytes = self
            .bytes
            .checked_add(n as u64)
            .ok_or(io::ErrorKind::InvalidData)?;
        Ok(n)
    }
}
fn zeros(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b == 0)
}
fn padded(field: &[u8]) -> bool {
    field
        .iter()
        .position(|b| *b == 0)
        .is_none_or(|i| field.get(i..).is_some_and(zeros))
}
fn check_header(h: &mut Header) -> Result<(), Error> {
    let sum = h.cksum().map_err(|_| Error::Content)?;
    h.set_cksum();
    if h.cksum().map_err(|_| Error::Content)? != sum {
        return Err(Error::Content);
    }
    if (h.as_ustar().is_none() && h.as_gnu().is_none())
        || !padded(&h.as_old().name)
        || h.as_ustar().is_some_and(|u| !padded(&u.prefix))
        || !zeros(&h.as_old().linkname)
    {
        return Err(Error::Unsafe);
    }
    Ok(())
}
fn read_zero(reader: &mut impl Read, n: usize) -> Result<(), Error> {
    let mut block = [0u8; 512];
    let pad = block.get_mut(..n).ok_or(Error::Limit)?;
    reader.read_exact(pad).map_err(|_| Error::Content)?;
    if !zeros(pad) {
        return Err(Error::Content);
    }
    Ok(())
}
impl Inventory {
    pub fn add_hashed(
        &mut self,
        path: &str,
        kind: Kind,
        n: u64,
        sha256: &str,
    ) -> Result<(), Error> {
        self.add_signed_member(path, kind, n, sha256, false)
    }
    pub(super) fn add_signed_member(
        &mut self,
        path: &str,
        kind: Kind,
        n: u64,
        sha256: &str,
        quantizer: bool,
    ) -> Result<(), Error> {
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Error::Content);
        }
        self.insert_member(path, kind, n, quantizer.then_some(path))?;
        self.hashes.insert(path.to_owned(), sha256.to_owned());
        Ok(())
    }
    /// The expected inventory must come from outside this archive. The
    /// returned hashes are observations, never authority to run a program.
    pub fn audit_tar_gz(&self, asset: &Asset, input: impl Read) -> Result<Report, Error> {
        self.stream_tar_gz(asset, input, |_, _| Ok(()))
    }
    pub(crate) fn stream_tar_gz(
        &self,
        asset: &Asset,
        input: impl Read,
        mut block: impl FnMut(&str, &[u8]) -> Result<(), Error>,
    ) -> Result<Report, Error> {
        if self.files.is_empty()
            || !asset.name.ends_with(".tar.gz")
            || asset.size == 0
            || asset.size > 8 << 30
        {
            return Err(Error::Limit);
        }
        let reader = Hashing {
            input: input.take(asset.size + 1),
            hash: Sha256::new(),
            bytes: 0,
        };
        let mut gz = GzDecoder::new(BufReader::new(reader));
        let mut files = BTreeMap::new();
        let mut dirs = BTreeSet::new();
        let mut total = 0u64;
        loop {
            let mut h = Header::new_ustar();
            gz.read_exact(h.as_mut_bytes())
                .map_err(|_| Error::Content)?;
            if zeros(h.as_bytes()) {
                break;
            }
            if files.len() + dirs.len() >= 4096 {
                return Err(Error::Limit);
            }
            check_header(&mut h)?;
            let name = h.path_bytes();
            let path = std::str::from_utf8(&name).map_err(|_| Error::Unsafe)?;
            let size = h.entry_size().map_err(|_| Error::Content)?;
            let mode = h.mode().map_err(|_| Error::Content)?;
            if mode & !0o777 != 0 {
                return Err(Error::Unsafe);
            }
            match h.entry_type() {
                EntryType::Directory => {
                    let dir = path.strip_suffix('/').unwrap_or(path);
                    if size != 0
                        || self
                            .directories
                            .get(&dir.to_ascii_lowercase())
                            .map(String::as_str)
                            != Some(dir)
                        || !dirs.insert(dir.to_owned())
                    {
                        return Err(Error::Unsafe);
                    }
                    continue;
                }
                EntryType::Regular => (),
                _ => return Err(Error::Unsafe),
            }
            total = total.checked_add(size).ok_or(Error::Limit)?;
            if total > self.total || size > 4 << 30 {
                return Err(Error::Limit);
            }
            if files.contains_key(path)
                || self.files.get(path) != Some(&size)
                || (mode & 0o111 != 0) != self.programs.contains(path)
            {
                return Err(Error::Unsafe);
            }
            let digest = readback_into(
                (&mut gz).take(size),
                size,
                self.hashes.get(path).map(String::as_str),
                |data| block(path, data),
            )?;
            files.insert(path.to_owned(), digest);
            read_zero(&mut gz, ((512 - size % 512) % 512) as usize)?;
        }
        if total != self.total || files.len() != self.files.len() {
            return Err(Error::Content);
        }
        read_zero(&mut gz, 512)?;
        // Allow bounded record padding, force gzip CRC/length validation,
        // and reject extra compressed members or hidden trailing payloads.
        let mut tail = Vec::new();
        (&mut gz)
            .take(65537)
            .read_to_end(&mut tail)
            .map_err(|_| Error::Content)?;
        if tail.len() > 65536 || !tail.len().is_multiple_of(512) || !zeros(&tail) {
            return Err(Error::Content);
        }
        let mut raw = gz.into_inner();
        if raw.read(&mut [0]).map_err(|_| Error::Content)? != 0 || raw.get_ref().bytes != asset.size
        {
            return Err(Error::Content);
        }
        report(asset, raw.into_inner().hash, files)
    }
}

fn report(asset: &Asset, hash: Sha256, files: BTreeMap<String, String>) -> Result<Report, Error> {
    let sha256 = records::hex_digest(hash.finalize().into());
    if asset
        .digest
        .as_ref()
        .is_some_and(|v| v.strip_prefix("sha256:") != Some(&sha256))
    {
        return Err(Error::Content);
    }
    Ok(Report {
        sha256,
        publisher_checked: asset.digest.is_some(),
        files,
    })
}
