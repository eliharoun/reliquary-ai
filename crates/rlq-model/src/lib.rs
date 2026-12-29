#![forbid(unsafe_code)]
mod imatrix;
mod quantization;
mod roles;
pub use imatrix::{MatrixSummary, check_imatrix, write_private_imatrix};
pub use quantization::{QuantizationLayout, ShrinkHeaders};
pub use roles::*;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt,
    io::{Read, Seek, SeekFrom},
};
#[derive(Debug, PartialEq)]
pub enum Error {
    Invalid,
    Limit,
    Unsupported,
    Io(std::io::ErrorKind),
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.kind())
    }
}
type Result<T> = std::result::Result<T, Error>;
fn check(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::Invalid) }
}
const MAX: u64 = 100 * 1024 * 1024;
const STRING: u64 = 16 * 1024 * 1024;
const TENSORS: u64 = 1_000_000;

struct Header<R> {
    reader: R,
    len: u64,
    position: u64,
    capture: Option<Sha256>,
}
impl<R: Read + Seek> Header<R> {
    fn new(mut reader: R) -> Result<Self> {
        let len = reader.seek(SeekFrom::End(0))?;
        reader.rewind()?;
        Ok(Self {
            reader,
            len,
            position: 0,
            capture: None,
        })
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<()> {
        self.position = self
            .position
            .checked_add(buf.len() as u64)
            .ok_or(Error::Limit)?;
        check(self.position <= self.len && self.position <= MAX + 8)?;
        self.reader.read_exact(buf)?;
        if let Some(hash) = &mut self.capture {
            hash.update(&*buf);
        }
        Ok(())
    }
    fn number<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut buf = [0; N];
        self.read(&mut buf)?;
        Ok(buf)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.number()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.number()?))
    }
    fn bytes(&mut self, limit: u64) -> Result<Vec<u8>> {
        let n = self.u64()?;
        check(n <= limit && n <= self.len - self.position && n <= MAX + 8 - self.position)?;
        let mut v = Vec::new();
        v.try_reserve_exact(n as usize).map_err(|_| Error::Limit)?;
        v.resize(n as usize, 0);
        self.read(&mut v)?;
        Ok(v)
    }
    fn text(&mut self, limit: u64) -> Result<String> {
        String::from_utf8(self.bytes(limit)?).map_err(|_| Error::Invalid)
    }
}

struct Unique<T>(BTreeMap<String, T>);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Unique<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Fields<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Fields<T> {
            type Value = Unique<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unique_fields")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut fields = BTreeMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    if fields.len() > TENSORS as usize
                        || name.len() > STRING as usize
                        || fields.contains_key(&name)
                    {
                        return Err(serde::de::Error::custom("invalid_key"));
                    }
                    fields.insert(name, map.next_value()?);
                }
                Ok(Unique(fields))
            }
        }
        d.deserialize_map(Fields(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tensor {
    dtype: String,
    shape: Vec<u64>,
    data_offsets: [u64; 2],
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Tensor(Tensor),
    Metadata(Unique<String>),
}

pub(crate) fn json_budget(header: &[u8]) -> Result<()> {
    // serde_json enforces syntax. Bound recursive storage and string buffers first.
    let (mut quoted, mut escaped, mut length, mut depth, mut tokens) =
        (false, false, 0u64, 0u32, 0u32);
    for &b in header {
        if quoted {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = false;
                continue;
            }
            length += 1;
            check(length <= STRING)?;
        } else {
            match b {
                b'"' => {
                    quoted = true;
                    length = 0;
                }
                b'[' | b'{' => {
                    depth += 1;
                    tokens += 1;
                    check(depth <= 8)?;
                }
                b']' | b'}' => depth = depth.checked_sub(1).ok_or(Error::Invalid)?,
                b',' => tokens += 1,
                _ => (),
            }
        }
    }
    check(tokens <= 8_000_000 && depth == 0 && !quoted)
}

pub fn safetensors(reader: impl Read + Seek) -> Result<Vec<String>> {
    Ok(safetensors_facts(reader)?.names)
}

/// Header facts only. Storage types and element counts do not establish runtime compatibility.
pub struct TensorFacts {
    pub names: Vec<String>,
    pub types: std::collections::BTreeSet<String>,
    pub elements: u64,
}

pub fn safetensors_facts(reader: impl Read + Seek) -> Result<TensorFacts> {
    let mut types = std::collections::BTreeSet::new();
    let mut elements = 0u64;
    let mut input = Header::new(reader)?;
    let header = input.bytes(MAX)?;
    check(header.first() == Some(&b'{'))?;
    json_budget(&header)?;
    let entries: Unique<Entry> = serde_json::from_slice(&header).map_err(|_| Error::Invalid)?;
    let mut names = Vec::new();
    let mut spans = Vec::new();
    for (key, entry) in entries.0 {
        match entry {
            Entry::Metadata(fields) => check(
                key == "__metadata__"
                    && fields.0.len() <= 65536
                    && fields.0.values().all(|v| v.len() <= STRING as usize),
            )?,
            Entry::Tensor(t) => {
                check(
                    key != "__metadata__"
                        && !key.is_empty()
                        && names.len() < TENSORS as usize
                        && t.shape.len() <= 128,
                )?;
                let bits: u64 = match t.dtype.as_str() {
                    "BOOL" | "U8" | "I8" | "F8_E4M3" | "F8_E5M2" | "F8_E8M0" => 8,
                    "U16" | "I16" | "F16" | "BF16" => 16,
                    "U32" | "I32" | "F32" => 32,
                    "U64" | "I64" | "F64" | "C64" => 64,
                    "F4" => 4,
                    "F6_E2M3" | "F6_E3M2" => 6,
                    _ => return Err(Error::Unsupported),
                };
                let len = t
                    .shape
                    .into_iter()
                    .try_fold(bits, |n, d| n.checked_mul(d))
                    .ok_or(Error::Limit)?;
                let [a, b] = t.data_offsets;
                check(len % 8 == 0 && b.checked_sub(a) == Some(len / 8))?;
                types.insert(t.dtype);
                elements = elements.checked_add(len / bits).ok_or(Error::Limit)?;
                spans.push((a, b));
                names.push(key);
            }
        }
    }
    spans.sort_unstable();
    let mut end = 0;
    for (a, b) in spans {
        check(a == end)?;
        end = b;
    }
    check(end == input.len - input.position)?;
    Ok(TensorFacts {
        names,
        types,
        elements,
    })
}

#[derive(Debug)]
enum Value {
    Number(u64),
    Text(String),
    Numbers(Vec<u64>),
    Other,
}
impl<R: Read + Seek> Header<R> {
    fn scalar(&mut self, tag: u32) -> Result<Value> {
        Ok(match tag {
            0 => Value::Number(u8::from_le_bytes(self.number()?) as u64),
            2 => Value::Number(u16::from_le_bytes(self.number()?) as u64),
            4 => Value::Number(self.u32()? as u64),
            10 => Value::Number(self.u64()?),
            8 => Value::Text(self.text(STRING)?),
            7 => {
                check(u8::from_le_bytes(self.number()?) <= 1)?;
                Value::Other
            }
            1 | 3 | 5 | 6 | 11 | 12 => {
                let n = match tag {
                    1 => 1,
                    3 => 2,
                    5 | 6 => 4,
                    _ => 8,
                };
                self.read([0u8; 8].get_mut(..n).ok_or(Error::Invalid)?)?;
                Value::Other
            }
            _ => return Err(Error::Unsupported),
        })
    }
    fn value(&mut self, key: &str, keep: bool) -> Result<Value> {
        let tag = self.u32()?;
        match key {
            "split.tensors.count" => {
                check(matches!(tag, 4 | 5))?;
                // Accepted counts fit both signed and unsigned 32-bit fields.
                let total = u64::from(self.u32()?);
                check((1..=TENSORS).contains(&total))?;
                return Ok(Value::Number(total));
            }
            "general.alignment" | "general.quantization_version" => check(tag == 4)?,
            "tokenizer.chat_template"
            | "tokenizer.ggml.model"
            | "general.architecture"
            | "general.type" => check(tag == 8)?,
            "split.no" | "split.count" => check(tag == 2)?,
            _ if keep => check(tag == 4 || tag == 9)?,
            _ => {}
        }
        if tag != 9 {
            return self.scalar(tag);
        }
        let ty = self.u32()?;
        let n = self.u64()?;
        check(ty <= 12 && ty != 9 && n <= 16_777_216 && n <= self.len - self.position)?;
        let mut values = Vec::new();
        if keep {
            check(ty == 4 && n > 0 && n <= 65536)?;
            values
                .try_reserve_exact(n as usize)
                .map_err(|_| Error::Limit)?;
        }
        for _ in 0..n {
            let value = self.scalar(ty)?;
            if keep {
                let Value::Number(v) = value else {
                    return Err(Error::Invalid);
                };
                values.push(v);
            }
        }
        Ok(if keep {
            Value::Numbers(values)
        } else {
            Value::Other
        })
    }
}

#[derive(Default, Debug)]
pub struct Facts {
    pub matrix_types: u32,
    pub quantization_version: Option<u64>,
    pub nonstandard_attention: bool,
    pub architecture: Option<String>,
    pub template: bool,
    pub tokenizer: bool,
    pub layers: Option<u64>,
    pub context: Option<u64>,
    pub dimensions: BTreeMap<String, Vec<u64>>,
    pub split: Option<(u64, u64)>,
    pub split_tensors: Option<u64>,
    pub tensors: u64,
    pub kind: Option<String>,
}
fn number(meta: &BTreeMap<String, Value>, key: &str) -> Result<Option<u64>> {
    match meta.get(key) {
        Some(Value::Number(x)) => Ok(Some(*x)),
        None => Ok(None),
        _ => Err(Error::Invalid),
    }
}
fn text(meta: &BTreeMap<String, Value>, key: &str) -> Result<Option<String>> {
    match meta.get(key) {
        Some(Value::Text(x)) if !x.is_empty() && x.len() <= 256 => Ok(Some(x.clone())),
        None => Ok(None),
        _ => Err(Error::Invalid),
    }
}

fn tensor_bytes(tag: u32, width: u64, rows: u64) -> Result<u64> {
    let (group, size) = match tag {
        0 | 26 => (1, 4),
        1 | 25 | 30 => (1, 2),
        24 => (1, 1),
        27 | 28 => (1, 8),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        15 => (256, 292),
        _ => return Err(Error::Unsupported),
    };
    check(width > 0 && width.is_multiple_of(group))?;
    (width / group)
        .checked_mul(size)
        .and_then(|v| v.checked_mul(rows))
        .ok_or(Error::Limit)
}

pub fn gguf(reader: impl Read + Seek) -> Result<Facts> {
    gguf_named(reader).map(|(facts, _)| facts)
}
/// Share the validated tensor names with callers checking a full shard set.
pub fn gguf_named(reader: impl Read + Seek) -> Result<(Facts, std::collections::BTreeSet<String>)> {
    gguf_observe_template(reader, |_| {})
}

/// Observe only the exact embedded UTF-8 bytes after validating the file.
/// Do not retain, render or interpret template source.
pub fn gguf_observe_template(
    reader: impl Read + Seek,
    observe: impl FnOnce(&[u8]),
) -> Result<(Facts, std::collections::BTreeSet<String>)> {
    parse_gguf(reader, observe, None, None)
}

fn parse_gguf(
    reader: impl Read + Seek,
    observe: impl FnOnce(&[u8]),
    layout: Option<&mut QuantizationLayout>,
    headers: Option<&mut ShrinkHeaders>,
) -> Result<(Facts, std::collections::BTreeSet<String>)> {
    parse_gguf_shapes(reader, observe, layout, headers, |_, _| Ok(()))
}

fn parse_gguf_shapes(
    reader: impl Read + Seek,
    observe: impl FnOnce(&[u8]),
    mut layout: Option<&mut QuantizationLayout>,
    headers: Option<&mut ShrinkHeaders>,
    mut tensor: impl FnMut(&str, [u64; 4]) -> Result<()>,
) -> Result<(Facts, std::collections::BTreeSet<String>)> {
    let mut h = Header::new(reader)?;
    check(h.number::<4>()? == *b"GGUF" && matches!(h.u32()?, 2 | 3))?;
    let tensors = h.u64()?;
    let pairs = h.u64()?;
    check(tensors <= TENSORS && pairs <= 65536)?;
    let mut meta = BTreeMap::new();
    let fields = [
        "attention.head_count",
        "attention.head_count_kv",
        "attention.key_length",
        "attention.value_length",
        "embedding_length",
    ];
    let mut headers = headers;
    for _ in 0..pairs {
        let pair_start = h.position;
        let key = h.text(65535)?;
        check(!key.is_empty() && !key.contains('\0') && !meta.contains_key(&key))?;
        let tracked = layout
            .as_deref_mut()
            .map(|l| &mut l.headers)
            .or(headers.as_deref_mut());
        if tracked.is_some() {
            h.capture = Some(Sha256::new());
        }
        let value = h.value(&key, fields.iter().any(|f| key.ends_with(f)))?;
        if let Some(headers) = tracked {
            let hash = h.capture.take().ok_or(Error::Invalid)?.finalize().into();
            headers.metadata(&key, hash, h.position - pair_start, &value)?;
        }
        meta.insert(key, value);
    }
    let alignment = number(&meta, "general.alignment")?.unwrap_or(32);
    check(alignment.is_multiple_of(8) && (8..=65536).contains(&alignment))?;
    let embedded = |key: &str| matches!(meta.get(key), Some(Value::Text(t)) if !t.trim().is_empty() && !t.contains('\0'));
    let mut facts = Facts {
        quantization_version: number(&meta, "general.quantization_version")?,
        architecture: text(&meta, "general.architecture")?,
        kind: text(&meta, "general.type")?,
        template: embedded("tokenizer.chat_template"),
        tokenizer: embedded("tokenizer.ggml.model"),
        tensors,
        ..Facts::default()
    };
    if let Some(arch) = &facts.architecture {
        facts.nonstandard_attention = meta.keys().any(|k| {
            k.starts_with(&format!("{arch}."))
                && [
                    "sliding_window",
                    "kv_lora_rank",
                    "recurrent",
                    "attention.mla",
                    "ssm.",
                ]
                .iter()
                .any(|flag| k.contains(flag))
        });
        facts.layers = number(&meta, &format!("{arch}.block_count"))?;
        facts.context = number(&meta, &format!("{arch}.context_length"))?;
        check(facts.layers != Some(0) && facts.context != Some(0))?;
        for f in fields {
            if let Some(v) = meta.remove(&format!("{arch}.{f}")) {
                let dims = match v {
                    Value::Number(x) => vec![x],
                    Value::Numbers(xs) if Some(xs.len() as u64) == facts.layers => xs,
                    _ => return Err(Error::Invalid),
                };
                check(!dims.contains(&0))?;
                facts.dimensions.insert(f.to_owned(), dims);
            }
        }
    }
    facts.split = match (number(&meta, "split.no")?, number(&meta, "split.count")?) {
        (None, None) => None,
        (Some(i), Some(n)) if i < n => Some((i, n)),
        _ => return Err(Error::Invalid),
    };
    facts.split_tensors = number(&meta, "split.tensors.count")?;
    if let Some(total) = facts.split_tensors {
        check(facts.split.is_some_and(|(_, parts)| total >= parts) && total >= tensors)?;
    }
    if let Some(result) = layout.as_deref_mut() {
        result.register_part(facts.split, facts.split_tensors)?;
    }
    let mut names = std::collections::BTreeSet::new();
    let mut spans = Vec::new();
    let mut pending = Vec::new();
    if let Some(previous) = layout.as_deref() {
        check(
            (previous.count() as u64)
                .checked_add(tensors)
                .is_some_and(|n| n <= TENSORS),
        )?;
    }
    for _ in 0..tensors {
        let descriptor_start = h.position;
        let name = h.text(64)?;
        check(!name.is_empty() && !name.contains('\0'))?;
        let dims = h.u32()?;
        check((1..=4).contains(&dims))?;
        let width = h.u64()?;
        let mut shape = [width, 0, 0, 0];
        let mut rows = 1u64;
        for dimension in shape.iter_mut().take(dims as usize).skip(1) {
            *dimension = h.u64()?;
            rows = rows.checked_mul(*dimension).ok_or(Error::Limit)?;
        }
        check(rows > 0)?;
        let tag = h.u32()?;
        let size = tensor_bytes(tag, width, rows)?;
        let offset = h.u64()?;
        if let Some(headers) = layout
            .as_deref_mut()
            .map(|l| &mut l.headers)
            .or(headers.as_deref_mut())
        {
            headers.tensor(h.position - descriptor_start, width, rows, size)?;
        }
        tensor(&name, shape)?;
        if layout.is_some() {
            pending.push(quantization::Pending {
                offset,
                name,
                shape,
                tag,
                bytes: size,
            });
        } else {
            check(names.insert(name))?;
        }
        if dims >= 2 || !matches!(tag, 0 | 1 | 30) {
            facts.matrix_types |= 1u32.checked_shl(tag).ok_or(Error::Unsupported)?;
        }
        if matches!(tag, 2 | 3 | 6..=15) {
            let version = facts.quantization_version;
            check(if layout.is_some() {
                version == Some(2)
            } else {
                version.is_some_and(|v| v > 0)
            })?;
        }
        check(offset % alignment == 0)?;
        spans.push((offset, offset.checked_add(size).ok_or(Error::Limit)?));
    }
    let start = h
        .position
        .checked_next_multiple_of(alignment)
        .ok_or(Error::Limit)?;
    if tensors > 0 {
        let padding = start - h.position;
        let mut bytes = [0u8; 65536];
        let part = bytes.get_mut(..padding as usize).ok_or(Error::Limit)?;
        h.read(part)?;
        check(part.iter().all(|b| *b == 0))?;
    }
    let mut last = 0u64;
    spans.sort_unstable();
    for (a, b) in spans {
        if layout.is_some() {
            check(last.checked_next_multiple_of(alignment) == Some(a))?;
        }
        check(a >= last && start.checked_add(b).is_some_and(|end| end <= h.len))?;
        last = b;
    }
    if let Some(layout) = layout {
        let end = start.checked_add(last).ok_or(Error::Limit)?;
        check(tensors > 0 && end <= h.len && h.len - end < alignment)?;
        check(end == h.len || end.checked_next_multiple_of(alignment) == Some(h.len))?;
        layout.payload(&mut h.reader, pending, h.len - start)?;
    }
    if facts.template
        && let Some(Value::Text(value)) = meta.get("tokenizer.chat_template")
    {
        observe(value.as_bytes());
    }
    Ok((facts, names))
}

impl Facts {
    /// Ignore only full-precision scalar/vector auxiliaries. Never infer
    /// quantisation eligibility from repository labels or filenames.
    pub fn shrinkable(&self) -> bool {
        self.matrix_types != 0
            && (self.matrix_types & (1 << 8) == 0 || self.quantization_version == Some(2))
            && self.matrix_types & !((1u32 << 1) | (1u32 << 30) | (1u32 << 8)) == 0
    }
}
