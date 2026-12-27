#![forbid(unsafe_code)]
//! rlq-rs-1. The caller supplies fresh sinks and an immutable index snapshot.
use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom, Write},
};

pub const BLOCK: usize = 65536;
const WINDOW: u64 = 4096;
pub type Hash = [u8; 32];

#[derive(Debug)]
pub enum Error {
    Invalid,
    Overflow,
    Memory,
    Io(io::ErrorKind),
    Os(i32),
    Codec(reed_solomon_simd::Error),
    Deficit(usize),
    Cancelled,
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        e.raw_os_error()
            .map_or_else(|| Self::Io(e.kind()), Self::Os)
    }
}
impl From<reed_solomon_simd::Error> for Error {
    fn from(e: reed_solomon_simd::Error) -> Self {
        Self::Codec(e)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;

fn parity(k: u64) -> u64 {
    if k == 0 { 0 } else { k.div_ceil(20).max(2) }
}
fn blocks(bytes: u64) -> u64 {
    bytes.div_ceil(BLOCK as u64)
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    data: u64,
    recovery: u64,
}
impl Layout {
    pub fn new(lengths: &[u64]) -> Result<Self> {
        let mut data = 0u64;
        let mut total = 0u64;
        for &len in lengths {
            total = total.checked_add(len).ok_or(Error::Overflow)?;
            data = data.checked_add(blocks(len)).ok_or(Error::Overflow)?;
        }
        let recovery = (data / WINDOW)
            .checked_mul(205)
            .and_then(|v| v.checked_add(parity(data % WINDOW)))
            .ok_or(Error::Overflow)?;
        // Prove all offset and size calculations below fit before exposing geometry.
        let index = data
            .checked_add(recovery)
            .and_then(|n| n.checked_mul(32))
            .and_then(|n| n.checked_add(72))
            .ok_or(Error::Overflow)?;
        recovery
            .checked_mul(BLOCK as u64)
            .and_then(|v| v.checked_add(index.checked_mul(2)?))
            .ok_or(Error::Overflow)?;
        Ok(Self { data, recovery })
    }
    pub fn data(self) -> u64 {
        self.data
    }
    pub fn windows(self) -> u64 {
        self.data.div_ceil(WINDOW)
    }
    pub fn index_bytes(self) -> u64 {
        72 + 32 * (self.data + self.recovery)
    }
    pub fn recovery_bytes(self) -> u64 {
        self.recovery * BLOCK as u64
    }
    pub fn payload_bytes(self) -> u64 {
        self.recovery_bytes() + 2 * self.index_bytes()
    }
    fn counts(self, w: u64) -> Result<(usize, usize)> {
        if w >= self.windows() {
            return Err(Error::Invalid);
        }
        let k = (self.data - w * WINDOW).min(WINDOW);
        Ok((k as usize, parity(k) as usize))
    }
    fn header(self) -> [u8; 40] {
        let mut h = [0u8; 40];
        let mut out = h.iter_mut();
        for b in *b"RELIQREP" {
            if let Some(x) = out.next() {
                *x = b
            }
        }
        for b in [1u32, BLOCK as u32, WINDOW as u32, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .chain(
                [self.data, self.recovery]
                    .into_iter()
                    .flat_map(u64::to_le_bytes),
            )
        {
            if let Some(x) = out.next() {
                *x = b
            }
        }
        h
    }
}

pub struct Seal {
    pub layout: Layout,
    pub index_hash: Hash,
    pub recovery_hash: Hash,
}

struct IndexWriter<'a, W> {
    sink: &'a mut W,
    sha: Sha256,
    body: blake3::Hasher,
}
impl<W: Write> IndexWriter<'_, W> {
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.sink.write_all(bytes)?;
        self.sha.update(bytes);
        self.body.update(bytes);
        Ok(())
    }
}

/// fill(file number, file byte offset, recorded bytes) must fill the whole slice.
/// Return an error on short reads or cancellation. Discard incomplete output.
pub fn encode(
    lengths: &[u64],
    mut fill: impl FnMut(usize, u64, &mut [u8]) -> Result<()>,
    recovery: &mut impl Write,
    index: &mut impl Write,
    spool: &mut (impl Write + Read + Seek),
) -> Result<Seal> {
    let layout = Layout::new(lengths)?;
    if spool.seek(SeekFrom::End(0))? != 0 {
        return Err(Error::Invalid);
    }
    let mut writer = IndexWriter {
        sink: index,
        sha: Sha256::new(),
        body: blake3::Hasher::new(),
    };
    writer.put(&layout.header())?;
    let mut recovery_sha = Sha256::new();
    let mut positions = lengths.iter().enumerate().flat_map(|(i, &len)| {
        (0..blocks(len)).map(move |block| {
            let offset = block * BLOCK as u64;
            (i, offset, (len - offset).min(BLOCK as u64) as usize)
        })
    });
    let mut buf = [0u8; BLOCK];
    for w in 0..layout.windows() {
        let (k, m) = layout.counts(w)?;
        let mut encoder = ReedSolomonEncoder::new(k, m, BLOCK)?;
        for _ in 0..k {
            let (i, offset, size) = positions.next().ok_or(Error::Invalid)?;
            if size != BLOCK {
                buf.fill(0)
            }
            fill(i, offset, buf.get_mut(..size).ok_or(Error::Invalid)?)?;
            writer.put(blake3::hash(&buf).as_bytes())?;
            encoder.add_original_shard(buf.as_slice())?;
        }
        for shard in encoder.encode()?.recovery_iter() {
            recovery.write_all(shard)?;
            recovery_sha.update(shard);
            spool.write_all(blake3::hash(shard).as_bytes())?;
        }
    }
    spool.flush()?;
    if spool.stream_position()? != layout.recovery * 32 {
        return Err(Error::Invalid);
    }
    spool.rewind()?;
    chunks(spool, layout.recovery * 32, |b| writer.put(b))?;
    let footer = writer.body.finalize();
    writer.sink.write_all(footer.as_bytes())?;
    writer.sha.update(footer.as_bytes());
    Ok(Seal {
        layout,
        index_hash: writer.sha.finalize().into(),
        recovery_hash: recovery_sha.finalize().into(),
    })
}

fn chunks(
    input: &mut impl Read,
    mut left: u64,
    mut visit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut buf = [0u8; BLOCK];
    while left != 0 {
        let n = left.min(BLOCK as u64);
        let part = buf.get_mut(..n as usize).ok_or(Error::Invalid)?;
        input.read_exact(part)?;
        visit(part)?;
        left -= n;
    }
    Ok(())
}

pub struct Index<R> {
    input: R,
    layout: Layout,
}
impl<R: Read + Seek> Index<R> {
    /// The caller must guarantee snapshot continuity for the lifetime of this reader.
    pub fn verify(mut input: R, layout: Layout, signed_hash: Hash) -> Result<Self> {
        if input.seek(SeekFrom::End(0))? != layout.index_bytes() {
            return Err(Error::Invalid);
        }
        input.rewind()?;
        let mut header = [0; 40];
        input.read_exact(&mut header)?;
        if header != layout.header() {
            return Err(Error::Invalid);
        }
        let mut body = blake3::Hasher::new();
        let mut sha = Sha256::new();
        body.update(&header);
        sha.update(header);
        chunks(&mut input, layout.index_bytes() - 72, |b| {
            body.update(b);
            sha.update(b);
            Ok(())
        })?;
        let mut footer = [0u8; 32];
        input.read_exact(&mut footer)?;
        sha.update(footer);
        if body.finalize().as_bytes() != &footer || Hash::from(sha.finalize()) != signed_hash {
            return Err(Error::Invalid);
        }
        Ok(Self { input, layout })
    }
    pub fn window(&mut self, w: u64) -> Result<Window> {
        let (k, m) = self.layout.counts(w)?;
        let mut hashes = Vec::new();
        hashes.try_reserve_exact(k + m).map_err(|_| Error::Memory)?;
        for (base, n) in [(w * WINDOW, k), (self.layout.data + w * 205, m)] {
            self.input.seek(SeekFrom::Start(40 + 32 * base))?;
            for _ in 0..n {
                let mut h = [0; 32];
                self.input.read_exact(&mut h)?;
                hashes.push(h);
            }
        }
        Ok(Window { k, hashes })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Shard {
    Data(usize),
    Recovery(usize),
}
pub struct Window {
    k: usize,
    hashes: Vec<Hash>,
}
impl Window {
    pub fn iter(&self) -> impl Iterator<Item = (Shard, &Hash)> {
        self.hashes.iter().enumerate().map(|(i, h)| {
            (
                if i < self.k {
                    Shard::Data(i)
                } else {
                    Shard::Recovery(i - self.k)
                },
                h,
            )
        })
    }
    /// Supply padded blocks. False means missing. Propagate media errors separately.
    /// No bytes are returned until every restoration in this window verifies.
    pub fn restore(
        &self,
        mut read: impl FnMut(Shard, &mut [u8]) -> Result<bool>,
    ) -> Result<Vec<(usize, Vec<u8>)>> {
        let m = self.hashes.len() - self.k;
        // The pinned codec operates on independent, aligned groups of 64
        // bytes. Slice only the decoder workspace. Every read and final
        // digest still covers a whole zero-padded block of the wire format.
        const STRIPE: usize = 8192;
        let mut decoder = ReedSolomonDecoder::new(self.k, m, STRIPE)?;
        let mut present = Vec::new();
        present
            .try_reserve_exact(self.hashes.len())
            .map_err(|_| Error::Memory)?;
        let mut missing = Vec::new();
        missing
            .try_reserve_exact(self.k)
            .map_err(|_| Error::Memory)?;
        let mut out = Vec::new();
        let mut buf = [0; BLOCK];
        for start in (0..BLOCK).step_by(STRIPE) {
            let mut good = 0;
            for (position, (id, hash)) in self.iter().enumerate() {
                buf.fill(0);
                let ok = read(id, &mut buf)? && blake3::hash(&buf).as_bytes() == hash;
                if start == 0 {
                    present.push(ok);
                } else if present.get(position) != Some(&ok) {
                    return Err(Error::Invalid);
                }
                let stripe = buf.get(start..start + STRIPE).ok_or(Error::Invalid)?;
                match (id, ok) {
                    (Shard::Data(i), true) => decoder.add_original_shard(i, stripe)?,
                    (Shard::Data(i), false) if start == 0 => missing.push(i),
                    (Shard::Recovery(i), true) => {
                        decoder.add_recovery_shard(i, stripe)?;
                        good += 1;
                    }
                    _ => {}
                }
            }
            if missing.len() > good {
                return Err(Error::Deficit(missing.len() - good));
            }
            if missing.is_empty() {
                return Ok(Vec::new());
            }
            if start == 0 {
                out.try_reserve_exact(missing.len())
                    .map_err(|_| Error::Memory)?;
                for &i in &missing {
                    let mut block = Vec::new();
                    block.try_reserve_exact(BLOCK).map_err(|_| Error::Memory)?;
                    out.push((i, block));
                }
            }
            let decoded = decoder.decode()?;
            for (i, bytes) in &mut out {
                let restored = decoded.restored_original(*i).ok_or(Error::Invalid)?;
                if restored.len() != STRIPE {
                    return Err(Error::Invalid);
                }
                bytes.extend_from_slice(restored);
            }
        }
        for (i, bytes) in &out {
            if bytes.len() != BLOCK || self.hashes.get(*i) != Some(blake3::hash(bytes).as_bytes()) {
                return Err(Error::Invalid);
            }
        }
        Ok(out)
    }
}

/// Map a global data block to file number, byte offset and unpadded length.
pub fn locate(lengths: &[u64], mut block: u64) -> Result<(usize, u64, usize)> {
    Layout::new(lengths)?;
    for (i, &length) in lengths.iter().enumerate() {
        let count = blocks(length);
        if block < count {
            let offset = block * BLOCK as u64;
            return Ok((i, offset, (length - offset).min(BLOCK as u64) as usize));
        }
        block -= count;
    }
    Err(Error::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_starts_and_tail() -> Result<()> {
        let sizes = [0, 0, 65537, 0, 1, 0];
        assert_eq!(locate(&sizes, 0)?, (2, 0, BLOCK));
        assert_eq!(locate(&sizes, 1)?, (2, 65536, 1));
        assert_eq!(locate(&sizes, 2)?, (4, 0, 1));
        assert!(locate(&sizes, 3).is_err());
        Ok(())
    }

    // Virtual index with a zero-filled hash section. Never materialise the body.
    struct Virtual {
        head: [u8; 40],
        tail: Hash,
        len: u64,
        pos: u64,
    }
    impl Seek for Virtual {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.pos = match from {
                SeekFrom::Start(n) => n,
                SeekFrom::End(0) => self.len,
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            };
            Ok(self.pos)
        }
    }
    impl Read for Virtual {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = if self.pos == 0 && buf.len() == 40 {
                buf.copy_from_slice(&self.head);
                40
            } else if self.pos == self.len - 32 && buf.len() == 32 {
                buf.copy_from_slice(&self.tail);
                32
            } else if self.pos < self.len - 32
                && buf.len() <= BLOCK
                && self.len - 32 - self.pos >= buf.len() as u64
            {
                buf.fill(0);
                buf.len()
            } else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            self.pos += n as u64;
            Ok(n)
        }
    }

    #[test]
    fn v15_stream_tib_index() -> Result<()> {
        let layout = Layout::new(&[1 << 40])?;
        let mut input = Virtual {
            head: layout.header(),
            tail: [0; 32],
            len: layout.index_bytes(),
            pos: 0,
        };
        let mut sha = Sha256::new();
        let mut body = blake3::Hasher::new();
        sha.update(input.head);
        body.update(&input.head);
        let zeros = [0u8; BLOCK];
        let mut left = layout.index_bytes() - 72;
        while left > 0 {
            let size = left.min(BLOCK as u64);
            let part = zeros.get(..size as usize).ok_or(Error::Invalid)?;
            sha.update(part);
            body.update(part);
            left -= size;
        }
        input.tail = *body.finalize().as_bytes();
        sha.update(input.tail);
        let mut index = Index::verify(input, layout, sha.finalize().into())?;
        assert_eq!(index.window(4095)?.iter().count(), 4301);
        Ok(())
    }
}
