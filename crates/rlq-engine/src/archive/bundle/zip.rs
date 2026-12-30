//! Single-disk ZIP32 with known sizes. Check local and central records
//! in lockstep order without seeking or accepting archive-provided offsets.
use super::*;
use flate2::{Decompress, FlushDecompress, Status};

fn bytes<const N: usize>(r: &mut impl Read) -> Result<[u8; N], Error> {
    let mut b = [0; N];
    r.read_exact(&mut b).map_err(|_| Error::Content)?;
    Ok(b)
}
fn word(r: &mut impl Read) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(bytes(r)?))
}
fn long(r: &mut impl Read) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(bytes(r)?))
}
#[derive(PartialEq)]
struct Entry {
    version: u16,
    flags: u16,
    method: u16,
    date: u32,
    crc: u32,
    packed: u32,
    size: u32,
    name: u16,
}
impl Entry {
    fn read(r: &mut impl Read) -> Result<Self, Error> {
        let e = Self {
            version: word(r)?,
            flags: word(r)?,
            method: word(r)?,
            date: long(r)?,
            crc: long(r)?,
            packed: long(r)?,
            size: long(r)?,
            name: word(r)?,
        };
        if e.version > 20
            || e.flags & !0x806 != 0
            || !matches!(e.method, 0 | 8)
            || (e.method == 0 && (e.flags & 6 != 0 || e.packed != e.size))
            || e.name == 0
            || e.name > 512
            || word(r)? != 0
        {
            return Err(Error::Unsafe);
        }
        Ok(e)
    }
    fn filename(&self, r: &mut impl Read) -> Result<String, Error> {
        let mut path = vec![0; usize::from(self.name)];
        r.read_exact(&mut path).map_err(|_| Error::Content)?;
        String::from_utf8(path).map_err(|_| Error::Unsafe)
    }
    fn data(
        &self,
        r: &mut impl Read,
        mut block: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<String, Error> {
        let mut crc = crc32fast::Hasher::new();
        let mut hash = Sha256::new();
        let mut remaining = u64::from(self.packed);
        let mut input = [0; 32768];
        let mut output = [0; 32768];
        let mut count = 0u64;
        let mut inflate = Decompress::new(false);
        let mut available = &[][..];
        loop {
            if available.is_empty() && remaining != 0 {
                let n = remaining.min(input.len() as u64) as usize;
                let buf = input.get_mut(..n).ok_or(Error::Limit)?;
                r.read_exact(buf).map_err(|_| Error::Content)?;
                remaining -= n as u64;
                available = buf;
            }
            let (chunk, end) = if self.method == 0 {
                let block = available;
                available = &[];
                (block, remaining == 0)
            } else {
                let before = (inflate.total_in(), inflate.total_out());
                let status = inflate
                    .decompress(available, &mut output, FlushDecompress::None)
                    .map_err(|_| Error::Content)?;
                let used = (inflate.total_in() - before.0) as usize;
                let made = (inflate.total_out() - before.1) as usize;
                if used == 0 && made == 0 && status != Status::StreamEnd {
                    return Err(Error::Content);
                }
                available = available.get(used..).ok_or(Error::Content)?;
                (
                    output.get(..made).ok_or(Error::Content)?,
                    status == Status::StreamEnd,
                )
            };
            count = count.checked_add(chunk.len() as u64).ok_or(Error::Limit)?;
            if count > u64::from(self.size) {
                return Err(Error::Limit);
            }
            crc.update(chunk);
            hash.update(chunk);
            if !chunk.is_empty() {
                block(chunk)?;
            }
            if end {
                break;
            }
        }
        if remaining != 0
            || !available.is_empty()
            || count != u64::from(self.size)
            || crc.finalize() != self.crc
        {
            return Err(Error::Content);
        }
        Ok(records::hex_digest(hash.finalize().into()))
    }
}
impl Inventory {
    pub fn audit_zip(&self, asset: &Asset, input: impl Read) -> Result<Report, Error> {
        self.stream_zip(asset, input, |_, _| Ok(()))
    }
    pub(crate) fn stream_zip(
        &self,
        asset: &Asset,
        input: impl Read,
        mut block: impl FnMut(&str, &[u8]) -> Result<(), Error>,
    ) -> Result<Report, Error> {
        if self.files.is_empty()
            || !asset.name.ends_with(".zip")
            || asset.size == 0
            || asset.size >= u64::from(u32::MAX)
        {
            return Err(Error::Limit);
        }
        let mut r = Hashing {
            input: input.take(asset.size + 1),
            hash: Sha256::new(),
            bytes: 0,
        };
        let mut files = BTreeMap::new();
        let mut dirs = BTreeSet::new();
        let mut entries = Vec::new();
        let central = loop {
            let start = r.bytes;
            match long(&mut r)? {
                0x02014b50 => break start,
                0x04034b50 => (),
                _ => return Err(Error::Unsafe),
            }
            if entries.len() >= 4096 {
                return Err(Error::Limit);
            }
            let e = Entry::read(&mut r)?;
            let path = e.filename(&mut r)?;
            if let Some(dir) = path.strip_suffix('/') {
                if self
                    .directories
                    .get(&dir.to_ascii_lowercase())
                    .map(String::as_str)
                    != Some(dir)
                    || !dirs.insert(dir.to_owned())
                    || e.size != 0
                    || e.packed != 0
                    || e.crc != 0
                    || e.method != 0
                {
                    return Err(Error::Unsafe);
                }
            } else {
                // Unique names and exact sizes bind expanded totals to
                // the inventory's prechecked per-file and aggregate limits.
                if files.contains_key(&path) || self.files.get(&path) != Some(&u64::from(e.size)) {
                    return Err(Error::Unsafe);
                }
                let digest = e.data(&mut r, |data| block(&path, data))?;
                if self.hashes.get(&path).is_some_and(|v| v != &digest) {
                    return Err(Error::Content);
                }
                files.insert(path.clone(), digest);
            }
            entries.push((start, e, path));
        };
        if files.len() != self.files.len() {
            return Err(Error::Content);
        }
        let n = entries.len() as u16;
        for (i, (offset, e, path)) in entries.into_iter().enumerate() {
            if i != 0 && long(&mut r)? != 0x02014b50 {
                return Err(Error::Content);
            }
            let os = word(&mut r)? >> 8;
            if !matches!(os, 0 | 3) || Entry::read(&mut r)? != e || long(&mut r)? != 0 {
                return Err(Error::Unsafe);
            }
            let _internal = word(&mut r)?;
            let attr = long(&mut r)?;
            let mode = attr >> 16;
            let dir = path.ends_with('/');
            let kind = mode & 0o170000;
            if attr & 0xffff & !0x31 != 0
                || (attr & 16 != 0) != dir
                || (os == 0 && mode != 0)
                || mode & 0o7000 != 0
                || (kind != 0 && kind != if dir { 0o040000 } else { 0o100000 })
                || (!dir && mode & 0o111 != 0 && !self.programs.contains(&path))
                || u64::from(long(&mut r)?) != offset
                || e.filename(&mut r)? != path
            {
                return Err(Error::Unsafe);
            }
        }
        let size = r.bytes - central;
        if long(&mut r)? != 0x06054b50
            || long(&mut r)? != 0
            || word(&mut r)? != n
            || word(&mut r)? != n
            || u64::from(long(&mut r)?) != size
            || u64::from(long(&mut r)?) != central
            || word(&mut r)? != 0
            || r.bytes != asset.size
            || r.read(&mut [0]).map_err(|_| Error::Content)? != 0
        {
            return Err(Error::Content);
        }
        report(asset, r.hash, files)
    }
}

/// Scan only local records. Deflate expansion and central record checks
/// belong to the subsequent full audit against the reviewed candidate list.
#[cfg(unix)]
pub(super) fn discover(mut input: impl Read, scan: &mut Discovery) -> Result<(), Error> {
    loop {
        match long(&mut input)? {
            0x02014b50 => return Ok(()),
            0x04034b50 => (),
            _ => return Err(Error::Unsafe),
        }
        let header = Entry::read(&mut input)?;
        let path = header.filename(&mut input)?;
        let directory = path.ends_with('/');
        if directory && (header.packed != 0 || header.crc != 0 || header.method != 0) {
            return Err(Error::Unsafe);
        }
        scan.member(&path, u64::from(header.size), directory)?;
        skip(&mut input, u64::from(header.packed))?;
    }
}

/// Discover only bounded local entries. The complete stream verifier must
/// recheck the central directory, expanded bytes, CRC and signed outer hash.
#[cfg(unix)]
pub(super) fn wheel_entries(mut input: impl Read) -> Result<Inventory, Error> {
    let mut inv = Inventory::default();
    for _ in 0..=4096 {
        match long(&mut input)? {
            0x02014b50 => return Ok(inv),
            0x04034b50 => (),
            _ => return Err(Error::Unsafe),
        }
        let header = Entry::read(&mut input)?;
        let path = header.filename(&mut input)?;
        if path.ends_with('/') {
            if header.size != 0 || header.packed != 0 {
                return Err(Error::Unsafe);
            }
        } else {
            inv.add(&path, Kind::File, u64::from(header.size))?;
        }
        let packed = u64::from(header.packed);
        if io::copy(&mut (&mut input).take(packed), &mut io::sink()).map_err(|_| Error::Content)?
            != packed
        {
            return Err(Error::Content);
        }
    }
    Err(Error::Limit)
}
