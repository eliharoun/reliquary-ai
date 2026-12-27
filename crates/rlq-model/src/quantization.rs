//! Compare a single quantizer result with a complete set of parent shards.
//! Structural agreement alone establishes neither lineage nor quality.
use super::*;

pub(super) struct Pending {
    pub offset: u64,
    pub name: String,
    pub shape: [u64; 4],
    pub tag: u32,
    pub bytes: u64,
}

fn padding(reader: &mut impl Read, buf: &mut [u8], len: u64) -> Result<()> {
    let part = buf
        .get_mut(..usize::try_from(len).map_err(|_| Error::Limit)?)
        .ok_or(Error::Limit)?;
    reader.read_exact(part)?;
    check(part.iter().all(|b| *b == 0))
}

struct Tensor {
    digest: [u8; 32],
    shape: [u64; 4],
    tag: u32,
    bytes: u64,
}
#[derive(Default)]
pub struct QuantizationLayout {
    parts: std::collections::BTreeSet<u64>,
    expected_parts: Option<u64>,
    expected_tensors: Option<u64>,
    pub(super) headers: ShrinkHeaders,
    tensors: BTreeMap<String, Tensor>,
}

/// Compare typed metadata across shards without streaming tensor payloads.
/// A key can be supplied by just one shard. Repeated keys must agree.
#[derive(Default)]
pub struct ShrinkHeaders {
    fields: BTreeMap<String, [u8; 32]>,
    key_bytes: usize,
}

impl ShrinkHeaders {
    pub fn inspect(
        &mut self,
        reader: impl Read + Seek,
    ) -> Result<(Facts, std::collections::BTreeSet<String>)> {
        parse_gguf(reader, |_| {}, None, Some(self))
    }
    pub(super) fn metadata(&mut self, key: &str, hash: [u8; 32]) -> Result<()> {
        if matches!(
            key,
            "general.alignment"
                | "general.file_type"
                | "general.quantization_version"
                | "split.no"
                | "split.count"
                | "split.tensors.count"
        ) {
            return Ok(());
        }
        if let Some(prior) = self.fields.get(key) {
            return check(*prior == hash);
        }
        self.key_bytes = self.key_bytes.checked_add(key.len()).ok_or(Error::Limit)?;
        check(self.key_bytes <= MAX as usize && self.fields.len() < 65536)?;
        self.fields.insert(key.to_owned(), hash);
        Ok(())
    }
}

impl QuantizationLayout {
    pub(super) fn register_part(
        &mut self,
        split: Option<(u64, u64)>,
        total: Option<u64>,
    ) -> Result<()> {
        let (index, count) = split.unwrap_or((0, 1));
        check(self.expected_parts.is_none_or(|n| n == count) && self.parts.insert(index))?;
        self.expected_parts = Some(count);
        if let Some(n) = total {
            check(
                split.is_some()
                    && n >= count
                    && self.expected_tensors.is_none_or(|prior| prior == n),
            )?;
            self.expected_tensors = Some(n);
        }
        Ok(())
    }
    // The header reader is at the first payload byte. Physical order can
    // differ from both header order and the order in the parent shards.
    pub(super) fn payload(
        &mut self,
        reader: &mut impl Read,
        mut pending: Vec<Pending>,
        len: u64,
    ) -> Result<()> {
        pending.sort_unstable_by_key(|item| item.offset);
        let mut buf = vec![0; 65536];
        let mut end = 0;
        for Pending {
            offset,
            name,
            shape,
            tag,
            bytes,
        } in pending
        {
            padding(
                reader,
                &mut buf,
                offset.checked_sub(end).ok_or(Error::Invalid)?,
            )?;
            let mut remaining = bytes;
            let mut hash = Sha256::new();
            while remaining > 0 {
                let n = remaining.min(buf.len() as u64);
                let part = buf.get_mut(..n as usize).ok_or(Error::Limit)?;
                reader.read_exact(part)?;
                hash.update(part);
                remaining -= n;
            }
            end = offset.checked_add(bytes).ok_or(Error::Limit)?;
            let tensor = Tensor {
                shape,
                tag,
                bytes,
                digest: hash.finalize().into(),
            };
            check(self.tensors.insert(name, tensor).is_none())?;
        }
        padding(
            reader,
            &mut buf,
            len.checked_sub(end).ok_or(Error::Invalid)?,
        )
    }

    /// Consume on each addition so a failed parse cannot leave usable state.
    /// Callers also validate the set of shard paths with variants().
    pub fn add_parent(mut self, reader: impl Read + Seek) -> Result<(Self, Facts)> {
        let (facts, _) = parse_gguf(reader, |_| {}, Some(&mut self), None)?;
        check(facts.shrinkable())?;
        Ok((self, facts))
    }
    pub fn count(&self) -> usize {
        self.tensors.len()
    }

    pub fn check_output(&self, reader: impl Read + Seek) -> Result<Facts> {
        check(
            self.expected_parts == Some(self.parts.len() as u64)
                && self
                    .expected_tensors
                    .is_none_or(|n| n == self.count() as u64),
        )?;
        let mut result = Self::default();
        let (facts, _) = parse_gguf(reader, |_| {}, Some(&mut result), None)?;
        check(
            facts.split.is_none()
                && self.headers.fields == result.headers.fields
                && self.count() == result.count(),
        )?;
        let mut smaller = false;
        for (name, after) in result.tensors {
            let before = self.tensors.get(&name).ok_or(Error::Invalid)?;
            check(before.shape == after.shape && after.bytes <= before.bytes)?;
            if after.tag == before.tag {
                check(before.digest == after.digest)?;
            } else {
                check(matches!(after.tag,2|3|6..=8|10..=15) && after.bytes < before.bytes)?;
                smaller = true;
            }
        }
        check(smaller)?;
        Ok(facts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn text(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }
    fn file(names: &[&str], index: Option<u16>, tag: u32, version: u32) -> Cursor<Vec<u8>> {
        mixed(
            &names.iter().map(|name| (*name, tag)).collect::<Vec<_>>(),
            index,
            version,
        )
    }
    fn mixed(names: &[(&str, u32)], index: Option<u16>, version: u32) -> Cursor<Vec<u8>> {
        declared(names, index, version, None)
    }
    fn declared(
        names: &[(&str, u32)],
        index: Option<u16>,
        version: u32,
        total: Option<i32>,
    ) -> Cursor<Vec<u8>> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&(names.len() as u64).to_le_bytes());
        let pairs = if index.is_some() { 3u64 } else { 1u64 };
        bytes.extend_from_slice(&(pairs + u64::from(total.is_some())).to_le_bytes());
        if let Some(n) = total {
            text(&mut bytes, "split.tensors.count");
            bytes.extend_from_slice(&5u32.to_le_bytes());
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        text(&mut bytes, "general.quantization_version");
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&version.to_le_bytes());
        if let Some(i) = index {
            for (key, v) in [("split.no", i), ("split.count", 2u16)] {
                text(&mut bytes, key);
                bytes.extend_from_slice(&2u32.to_le_bytes());
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut offset = 0u64;
        for &(name, tag) in names {
            text(&mut bytes, name);
            bytes.extend_from_slice(&2u32.to_le_bytes());
            for dim in [32u64, 1] {
                bytes.extend_from_slice(&dim.to_le_bytes());
            }
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&offset.to_le_bytes());
            offset += if tag == 2 { 32 } else { 64 };
        }
        bytes.resize(bytes.len().next_multiple_of(32) + offset as usize, 0);
        Cursor::new(bytes)
    }

    #[test]
    fn preview_checks_q8_version_without_reading_tensor_payloads() -> Result<()> {
        for version in [1, 2, 3] {
            let mut parent = file(&["matrix"], None, 8, version);
            let len = parent.get_ref().len() as u64;
            let (facts, names) = ShrinkHeaders::default().inspect(&mut parent)?;
            assert!(names.contains("matrix"));
            assert_eq!(parent.position() + 64, len);
            assert_eq!(facts.shrinkable(), version == 2);
            parent.set_position(0);
            assert_eq!(
                QuantizationLayout::default().add_parent(parent).is_ok(),
                version == 2
            );
        }
        Ok(())
    }

    #[test]
    fn unchanged_tensor_and_internal_padding_are_checked() -> Result<()> {
        let (parent, _) =
            QuantizationLayout::default().add_parent(file(&["a", "b"], None, 1, 2))?;
        parent.check_output(mixed(&[("b", 1), ("a", 2)], None, 2))?;
        let mut output = mixed(&[("a", 2), ("b", 1)], None, 2);
        let len = output.get_ref().len();
        let set = |f: &mut Cursor<Vec<u8>>, distance| -> Result<()> {
            *f.get_mut()
                .get_mut(len.checked_sub(distance).ok_or(Error::Invalid)?)
                .ok_or(Error::Invalid)? = 1;
            Ok(())
        };
        set(&mut output, 96)?;
        parent.check_output(output.clone())?;
        for distance in [1, 64, 65, 78] {
            let mut altered = output.clone();
            set(&mut altered, distance)?;
            assert!(parent.check_output(altered).is_err(), "distance {distance}");
        }
        Ok(())
    }

    #[test]
    fn declared_totals_apply_before_any_output_exists() -> Result<()> {
        let first = "model-00001-of-00002.gguf";
        let last = "model-00002-of-00002.gguf";
        let shard = |i, n| declared(&[(if i == 0 { "a" } else { "b" }, 1)], Some(i), 2, n);
        for (a, b, valid) in [
            (None, None, true),
            (Some(2), None, true),
            (None, Some(2), true),
            (Some(2), Some(2), true),
            (Some(2), Some(3), false),
            (Some(3), Some(3), false),
            (None, Some(3), false),
        ] {
            let input = [
                Candidate {
                    path: last,
                    facts: gguf(shard(1, b))?,
                },
                Candidate {
                    path: first,
                    facts: gguf_named(shard(0, a))?.0,
                },
            ];
            assert_eq!(variants(&input).is_ok(), valid);
        }
        for n in [-1, 0, 1, 1_000_001] {
            assert!(gguf(shard(0, Some(n))).is_err());
        }
        assert!(gguf(declared(&[("a", 1)], None, 2, Some(1))).is_err());
        Ok(())
    }

    #[test]
    fn comparison_requires_one_complete_parent_and_consistent_totals() -> Result<()> {
        let first = || QuantizationLayout::default().add_parent(file(&["a"], Some(0), 1, 2));
        let (part, _) = first()?;
        assert!(part.check_output(file(&["a"], None, 2, 2)).is_err());
        for i in [None, Some(0)] {
            assert!(first()?.0.add_parent(file(&["other"], i, 1, 2)).is_err());
        }
        let shard = |i, n| declared(&[(if i == 0 { "a" } else { "b" }, 1)], Some(i), 2, Some(n));
        let parent = |n| QuantizationLayout::default().add_parent(shard(1, n));
        for n in [-1, 0, 1] {
            assert!(parent(n).is_err());
        }
        assert!(parent(2)?.0.add_parent(shard(0, 3)).is_err());
        let (wrong, _) = parent(3)?.0.add_parent(shard(0, 3))?;
        assert!(wrong.check_output(file(&["a", "b"], None, 2, 2)).is_err());
        let (complete, _) = parent(2)?.0.add_parent(shard(0, 2))?;
        complete.check_output(file(&["a", "b"], None, 2, 2))?;
        assert!(
            complete
                .check_output(declared(&[("a", 2), ("b", 2)], None, 2, Some(2)))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn merged_output_requires_complete_unique_shards_and_real_reduction() -> Result<()> {
        let (parent, _) = QuantizationLayout::default().add_parent(file(&["a"], Some(0), 1, 2))?;
        let (parent, _) = parent.add_parent(file(&["b"], Some(1), 30, 2))?;
        assert_eq!(
            parent.check_output(file(&["b", "a"], None, 2, 2))?.tensors,
            2
        );
        for rejected in [
            file(&["a"], None, 2, 2),
            file(&["a", "b"], Some(0), 2, 2),
            file(&["a", "a"], None, 2, 2),
            file(&["a", "b"], None, 1, 2),
            file(&["a", "b"], None, 2, 99),
        ] {
            assert!(parent.check_output(rejected).is_err());
        }
        assert!(parent.add_parent(file(&["a"], Some(0), 1, 2)).is_err());
        Ok(())
    }
}
