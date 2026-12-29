//! Strict GGUF importance-matrix input. Shape agreement does not establish
//! provenance, calibration quality, or coverage of an entire model.
use super::*;
use std::collections::BTreeSet;
use std::io::{self, Write};

// Mirror exactly the bytes consumed by the validator. Do not seek back
// to copy an unvalidated second reading of a mutable input.
struct Projection<R, W> {
    source: R,
    output: W,
    copying: bool,
    written: u64,
}
impl<R: Seek, W> Seek for Projection<R, W> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.source.seek(pos)
    }
}
impl<R, W: Write> Projection<R, W> {
    fn emit(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.output.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(())
    }
}
impl<R: Read, W: Write> Read for Projection<R, W> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        if self.copying {
            self.emit(buf.get(..n).ok_or(io::ErrorKind::InvalidData)?)?;
        }
        Ok(n)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MatrixSummary {
    pub entries: usize,
    pub matched_tensors: usize,
    pub chunk_count: u32,
    pub chunk_size: u32,
}

const SCHEMA: [&str; 12] = [
    "sum_sq",
    "mean",
    "elements",
    "std_deviation",
    "skewness",
    "kurtosis",
    "gain",
    "h_norm",
    "l2_dist",
    "cossim",
    "pearson",
    "covariance",
];

fn metadata<R: Read + Seek, W: Write>(
    h: &mut Header<Projection<R, W>>,
    pairs: u64,
) -> Result<(u32, u32, u64)> {
    check((4..=7).contains(&pairs))?;
    let mut keys = BTreeSet::new();
    let (mut count, mut size, mut alignment) = (0, 0, 32u64);
    for _ in 0..pairs {
        let key = h.text(64)?;
        check(keys.insert(key.clone()))?;
        match (key.as_str(), h.u32()?) {
            ("general.type", 8) => check(h.text(16)? == "imatrix")?,
            ("general.alignment", 4) => {
                alignment = u64::from(h.u32()?);
                check(alignment.is_power_of_two() && (8..=65536).contains(&alignment))?;
            }
            ("imatrix.datasets", 9) => {
                check(h.u32()? == 8)?;
                h.reader.copying = false;
                let n = h.u64()?;
                check((1..=4096).contains(&n))?;
                for _ in 0..n {
                    let name = h.text(4096)?;
                    check(!name.trim().is_empty() && !name.contains('\0'))?;
                }
                // Preserve a valid, nonempty string array, including when
                // the original names are shorter than a typical placeholder.
                h.reader.emit(&1u64.to_le_bytes())?;
                h.reader.emit(&1u64.to_le_bytes())?;
                h.reader.emit(b"x")?;
                h.reader.copying = true;
            }
            ("imatrix.chunk_count", 4) => count = h.u32()?,
            ("imatrix.chunk_size", 4) => size = h.u32()?,
            ("imatrix.n_layer_nextn", 4) => check(h.u32()? > 0)?,
            ("imatrix.stats_schema", 9) => {
                check(h.u32()? == 8 && h.u64()? == SCHEMA.len() as u64)?;
                for expected in SCHEMA {
                    check(h.text(32)? == expected)?;
                }
            }
            _ => return Err(Error::Invalid),
        }
    }
    check(
        keys.contains("general.type") && keys.contains("imatrix.datasets") && count > 0 && size > 0,
    )?;
    Ok((count, size, alignment))
}

#[derive(Default)]
struct Group {
    squares: Option<[u64; 2]>,
    counts: Option<[u64; 2]>,
    sums: Option<[u64; 2]>,
    stats: Option<[u64; 2]>,
}

#[derive(Clone, Copy)]
enum Values {
    Squares,
    Counts,
    Finite,
}

impl Values {
    fn validate(self, reader: &mut impl Read, mut bytes: u64, buf: &mut [u8]) -> Result<()> {
        while bytes > 0 {
            let take = bytes.min(buf.len() as u64);
            let part = buf.get_mut(..take as usize).ok_or(Error::Limit)?;
            reader.read_exact(part)?;
            for &raw in part.as_chunks::<4>().0 {
                let value = f32::from_le_bytes(raw);
                check(value.is_finite())?;
                match self {
                    Self::Squares => check(value >= 0.)?,
                    // The upstream reader converts each count to a signed 64-bit integer.
                    Self::Counts => {
                        check(value > 0. && value < i64::MAX as f32 && value.fract() == 0.)?
                    }
                    Self::Finite => (),
                }
            }
            bytes -= take;
        }
        Ok(())
    }
}

fn match_parent(parent: impl Read + Seek, mut groups: BTreeMap<String, Group>) -> Result<usize> {
    let mut matched = 0;
    let (facts, _) = parse_gguf_shapes(
        parent,
        |_| {},
        None,
        Some(&mut ShrinkHeaders::default()),
        |name, [width, rows, ne2, ne3]| {
            if let Some(group) = groups.remove(name) {
                check(rows > 0)?;
                let experts = ne2.max(1).checked_mul(ne3.max(1)).ok_or(Error::Limit)?;
                let shape = [width, experts];
                check(
                    group.squares == Some(shape)
                        && group.counts == Some([1, experts])
                        && group.sums.is_none_or(|dims| dims == shape),
                )?;
                matched += 1;
            }
            Ok(())
        },
    )?;
    check(
        groups.is_empty()
            && facts.shrinkable()
            && facts.split.is_none()
            && role("parent.gguf", Some(&facts)) == Role::Weights,
    )?;
    Ok(matched)
}

fn zeros(reader: &mut impl Read, n: u64, buf: &mut [u8]) -> Result<()> {
    let part = buf
        .get_mut(..usize::try_from(n).map_err(|_| Error::Limit)?)
        .ok_or(Error::Limit)?;
    reader.read_exact(part)?;
    check(part.iter().all(|&b| b == 0))
}

/// Check each complete matrix group against an eligible parent header.
/// Dataset names stay private. No parent tensor payload is read.
pub fn check_imatrix(parent: impl Read + Seek, matrix: impl Read + Seek) -> Result<MatrixSummary> {
    write_private_imatrix(parent, matrix, io::sink())
}

/// Stream a private GGUF with a single anonymous dataset label. Discard
/// all bytes on any error. Only use a private sink until checks finish.
pub fn write_private_imatrix(
    parent: impl Read + Seek,
    matrix: impl Read + Seek,
    output: impl Write,
) -> Result<MatrixSummary> {
    let mut h = Header::new(Projection {
        source: matrix,
        output,
        copying: true,
        written: 0,
    })?;
    check(h.len <= 1 << 30 && h.number::<4>()? == *b"GGUF" && h.u32()? == 3)?;
    let tensors = h.u64()?;
    check((2..=262144).contains(&tensors))?;
    let pairs = h.u64()?;
    let (chunk_count, chunk_size, alignment) = metadata(&mut h, pairs)?;
    let mut groups = BTreeMap::<String, Group>::new();
    let mut spans = Vec::new();
    let mut next = 0u64;
    for _ in 0..tensors {
        let name = h.text(63)?;
        let (base, suffix) = name.rsplit_once('.').ok_or(Error::Invalid)?;
        check(!base.is_empty() && !base.contains('\0'))?;
        let dims = h.u32()?;
        check(matches!(dims, 1 | 2))?;
        let width = h.u64()?;
        let experts = if dims == 2 { h.u64()? } else { 1 };
        check(experts > 0 && h.u32()? == 0 && h.u64()? == next)?;
        let bytes = tensor_bytes(0, width, experts)?;
        let group = groups.entry(base.to_owned()).or_default();
        let (field, values) = match suffix {
            "in_sum2" => (&mut group.squares, Values::Squares),
            "counts" => (&mut group.counts, Values::Counts),
            "in_sum" => (&mut group.sums, Values::Finite),
            "stats" if dims == 1 && width == SCHEMA.len() as u64 => {
                (&mut group.stats, Values::Finite)
            }
            _ => return Err(Error::Invalid),
        };
        check(field.replace([width, experts]).is_none())?;
        let end = next.checked_add(bytes).ok_or(Error::Limit)?;
        next = end
            .checked_next_multiple_of(alignment)
            .ok_or(Error::Limit)?;
        check(end <= h.len)?;
        spans.push((bytes, next - end, values));
    }
    let start = h
        .position
        .checked_next_multiple_of(alignment)
        .ok_or(Error::Limit)?;
    let len = h.len.checked_sub(start).ok_or(Error::Invalid)?;
    // GGUF writers may omit only the last tensor's trailing alignment.
    if next != len {
        let (_, pad, _) = spans.last_mut().ok_or(Error::Invalid)?;
        check(next.checked_sub(*pad) == Some(len))?;
        *pad = 0;
    }
    let entries = groups.len();
    let matched_tensors = match_parent(parent, groups)?;
    let mut buf = vec![0; 65536];
    let projected = h
        .reader
        .written
        .checked_next_multiple_of(alignment)
        .ok_or(Error::Limit)?;
    check(projected <= start)?;
    let pad = (projected - h.reader.written) as usize;
    h.reader.emit(buf.get(..pad).ok_or(Error::Limit)?)?;
    h.reader.copying = false;
    zeros(&mut h.reader, start - h.position, &mut buf)?;
    h.reader.copying = true;
    for (bytes, padding, values) in spans {
        values.validate(&mut h.reader, bytes, &mut buf)?;
        zeros(&mut h.reader, padding, &mut buf)?;
    }
    check(h.reader.written == projected + len)?;
    Ok(MatrixSummary {
        entries,
        matched_tensors,
        chunk_count,
        chunk_size,
    })
}

#[cfg(test)]
mod tests;
