//! Compare a single quantizer result with a complete set of parent shards.
//! Structural agreement alone establishes neither lineage nor quality.
use super::*;

struct Tensor {
    shape: [u64; 4],
    tag: u32,
    bytes: u64,
}
#[derive(Default)]
pub struct QuantizationLayout {
    fields: BTreeMap<String, [u8; 32]>,
    tensors: BTreeMap<String, Tensor>,
    key_bytes: usize,
}

impl QuantizationLayout {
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
    pub(super) fn tensor(
        &mut self,
        name: String,
        shape: [u64; 4],
        tag: u32,
        bytes: u64,
    ) -> Result<()> {
        check(
            self.tensors.len() < TENSORS as usize
                && self
                    .tensors
                    .insert(name, Tensor { shape, tag, bytes })
                    .is_none(),
        )
    }

    /// Consume on each addition so a failed parse cannot leave usable state.
    /// Callers also validate the set of shard paths with variants().
    pub fn add_parent(mut self, reader: impl Read + Seek) -> Result<(Self, Facts)> {
        let (facts, _) = parse_gguf(reader, |_| {}, Some(&mut self))?;
        check(facts.shrinkable())?;
        Ok((self, facts))
    }
    pub fn count(&self) -> usize {
        self.tensors.len()
    }

    pub fn check_output(&self, reader: impl Read + Seek) -> Result<Facts> {
        let mut result = Self::default();
        let (facts, _) = parse_gguf(reader, |_| {}, Some(&mut result))?;
        check(
            facts.split.is_none() && self.fields == result.fields && self.count() == result.count(),
        )?;
        let mut smaller = false;
        for (name, after) in result.tensors {
            let before = self.tensors.get(&name).ok_or(Error::Invalid)?;
            check(before.shape == after.shape && after.bytes <= before.bytes)?;
            if after.tag != before.tag {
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
        let mut bytes = b"GGUF".to_vec();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&(names.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&(if index.is_some() { 3u64 } else { 1u64 }).to_le_bytes());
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
        for name in names {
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
