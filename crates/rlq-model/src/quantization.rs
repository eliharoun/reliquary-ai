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

// Keep sizing and output acceptance on exactly the same set of encodings.
const OUTPUT_TYPES: [u32; 11] = [2, 3, 6, 7, 8, 10, 11, 12, 13, 14, 15];

#[derive(Default)]
struct Packing {
    padded: u64,
    largest_pad: u64,
}

impl Packing {
    fn add(&mut self, bytes: u64, alignment: u64) -> Result<()> {
        let aligned = bytes
            .checked_next_multiple_of(alignment)
            .ok_or(Error::Limit)?;
        self.padded = self.padded.checked_add(aligned).ok_or(Error::Limit)?;
        // A merged GGUF may reorder tensors and omit the last tensor's padding.
        self.largest_pad = self.largest_pad.max(aligned - bytes);
        Ok(())
    }

    fn total(&self, header: u64, alignment: u64) -> Result<u64> {
        header
            .checked_next_multiple_of(alignment)
            .and_then(|n| n.checked_add(self.padded - self.largest_pad))
            .ok_or(Error::Limit)
    }
}

struct Tensor {
    digest: [u8; 32],
    shape: [u64; 4],
    tag: u32,
    bytes: u64,
}
enum Comparison<'a> {
    Ordinary,
    Calibrated(&'a MatrixSummary),
    Saved,
}
#[derive(Default)]
pub struct QuantizationLayout {
    parts: std::collections::BTreeSet<u64>,
    split_metadata: bool,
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
    file_type: Option<[u8; 32]>,
    matrix_entries: Option<u32>,
    matrix_chunks: Option<u32>,
    key_bytes: usize,
    header_bytes: u64,
    standard: Packing,
    explicit: Packing,
    can_reduce: bool,
}

impl ShrinkHeaders {
    pub fn inspect(
        &mut self,
        reader: impl Read + Seek,
    ) -> Result<(Facts, std::collections::BTreeSet<String>)> {
        parse_gguf(reader, |_| {}, None, Some(self))
    }
    /// Necessary storage for a supported single output, without predicting
    /// quantizer choices. None means no accepted type can shrink any tensor.
    pub fn minimum_layout_bytes(&self) -> Result<Option<u64>> {
        if !self.can_reduce {
            return Ok(None);
        }
        // 24-byte prefix. Quantized output requires a typed u32 version.
        // Explicit alignments are multiples of eight and cost one more pair.
        let pair = |key: &str| 8 + key.len() as u64 + 4 + 4;
        let header = self
            .header_bytes
            .checked_add(24 + pair("general.quantization_version"))
            .ok_or(Error::Limit)?;
        let explicit = header
            .checked_add(pair("general.alignment"))
            .ok_or(Error::Limit)?;
        Ok(Some(
            self.standard
                .total(header, 32)?
                .min(self.explicit.total(explicit, 8)?),
        ))
    }

    pub(super) fn tensor(
        &mut self,
        descriptor: u64,
        width: u64,
        rows: u64,
        size: u64,
    ) -> Result<()> {
        let mut minimum = size;
        for tag in OUTPUT_TYPES {
            if let Ok(bytes) = tensor_bytes(tag, width, rows) {
                minimum = minimum.min(bytes);
            }
        }
        self.can_reduce |= minimum < size;
        self.header_bytes = self
            .header_bytes
            .checked_add(descriptor)
            .ok_or(Error::Limit)?;
        self.standard.add(minimum, 32)?;
        self.explicit.add(minimum, 8)
    }

    fn has_matrix(&self) -> bool {
        self.fields
            .keys()
            .any(|k| k.starts_with("quantize.imatrix."))
    }

    pub(super) fn metadata(
        &mut self,
        key: &str,
        hash: [u8; 32],
        bytes: u64,
        value: &Value,
    ) -> Result<()> {
        // Retain the numeric candidates without changing the ordinary GGUF
        // reader. Only the raw type-and-value digest authenticates their type.
        if let Value::Number(n) = value {
            match key {
                "quantize.imatrix.entries_count" => self.matrix_entries = u32::try_from(*n).ok(),
                "quantize.imatrix.chunks_count" => self.matrix_chunks = u32::try_from(*n).ok(),
                _ => {}
            }
        }
        if key == "general.file_type" {
            self.file_type = Some(hash);
            return Ok(());
        }
        if matches!(
            key,
            "general.alignment"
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
        self.header_bytes = self.header_bytes.checked_add(bytes).ok_or(Error::Limit)?;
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
        self.split_metadata |= split.is_some();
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

    pub fn minimum_layout_bytes(&self) -> Result<Option<u64>> {
        self.headers.minimum_layout_bytes()
    }

    pub fn check_output(&self, reader: impl Read + Seek) -> Result<Facts> {
        self.compare_output(reader, Comparison::Ordinary)
            .map(|(facts, _)| facts)
    }

    /// Compare a signed derived file whose original matrix is not available.
    /// Its declared counts are checked for consistency only. They establish
    /// neither a matrix identity nor evidence of a particular conversion.
    pub fn check_saved_output(&self, reader: impl Read + Seek) -> Result<Facts> {
        check(!self.headers.has_matrix())?;
        self.compare_output(reader, Comparison::Saved)
            .map(|(facts, _)| facts)
    }

    /// For a supervised run using the private matrix projection only.
    /// These annotations establish neither provenance nor calibration quality.
    pub fn check_calibrated_output(
        &self,
        reader: impl Read + Seek,
        summary: &MatrixSummary,
    ) -> Result<Facts> {
        self.check_calibrated_output_bytes(reader, summary)
            .map(|(facts, _)| facts)
    }

    /// Return the validated tensor payload size in the same units as the
    /// sizing run. Include unchanged tensors, excluding headers and padding.
    pub fn check_calibrated_output_bytes(
        &self,
        reader: impl Read + Seek,
        summary: &MatrixSummary,
    ) -> Result<(Facts, u64)> {
        check(
            !self.split_metadata
                && self.expected_parts == Some(1)
                && (1..=self.count()).contains(&summary.entries)
                && summary.entries == summary.matched_tensors
                && summary.chunk_size > 0
                && (1..=i32::MAX as u32).contains(&summary.chunk_count)
                && !self.headers.has_matrix(),
        )?;
        self.compare_output(reader, Comparison::Calibrated(summary))
    }

    fn compare_output(
        &self,
        reader: impl Read + Seek,
        comparison: Comparison<'_>,
    ) -> Result<(Facts, u64)> {
        check(
            self.expected_parts == Some(self.parts.len() as u64)
                && self
                    .expected_tensors
                    .is_none_or(|n| n == self.count() as u64),
        )?;
        let mut result = Self::default();
        let (facts, _) = parse_gguf(reader, |_| {}, Some(&mut result), None)?;
        let counts = match comparison {
            Comparison::Calibrated(summary) => Some((
                u32::try_from(summary.entries).map_err(|_| Error::Limit)?,
                summary.chunk_count,
            )),
            Comparison::Saved if result.headers.has_matrix() => {
                let entries = result.headers.matrix_entries.ok_or(Error::Invalid)?;
                let chunks = result.headers.matrix_chunks.ok_or(Error::Invalid)?;
                check(
                    !self.split_metadata
                        && self.expected_parts == Some(1)
                        && (1..=self.count()).contains(&(entries as usize))
                        && (1..=i32::MAX as u32).contains(&chunks),
                )?;
                Some((entries, chunks))
            }
            _ => None,
        };
        if let Some((entries, chunks)) = counts {
            check(facts.quantization_version == Some(2))?;
            // Match Header's digest over the raw GGUF type and value. Only
            // remove these four fields before the ordinary exact comparison.
            let string = |text: &str| -> [u8; 32] {
                Sha256::new()
                    .chain_update(8u32.to_le_bytes())
                    .chain_update((text.len() as u64).to_le_bytes())
                    .chain_update(text.as_bytes())
                    .finalize()
                    .into()
            };
            let integer = |value: u32| -> [u8; 32] {
                Sha256::new()
                    .chain_update(4u32.to_le_bytes())
                    .chain_update(value.to_le_bytes())
                    .finalize()
                    .into()
            };
            // The pinned writer forces the F16 file-type marker for target
            // size, independent of the per-tensor encodings checked below.
            check(result.headers.file_type == Some(integer(1)))?;
            for (key, expected) in [
                ("quantize.imatrix.file", string("imatrix.gguf")),
                ("quantize.imatrix.dataset", string("x")),
                ("quantize.imatrix.entries_count", integer(entries)),
                ("quantize.imatrix.chunks_count", integer(chunks)),
            ] {
                check(result.headers.fields.remove(key) == Some(expected))?;
            }
        }
        check(
            facts.split.is_none()
                && self.headers.fields == result.headers.fields
                && self.count() == result.count(),
        )?;
        let mut smaller = false;
        let mut payload = 0u64;
        for (name, after) in result.tensors {
            let before = self.tensors.get(&name).ok_or(Error::Invalid)?;
            check(before.shape == after.shape && after.bytes <= before.bytes)?;
            if after.tag == before.tag {
                check(before.digest == after.digest)?;
            } else {
                check(OUTPUT_TYPES.contains(&after.tag) && after.bytes < before.bytes)?;
                smaller = true;
            }
            payload = payload.checked_add(after.bytes).ok_or(Error::Limit)?;
        }
        check(smaller)?;
        Ok((facts, payload))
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
        with_metadata(names, index, version, total, &[])
    }
    fn with_metadata(
        names: &[(&str, u32)],
        index: Option<u16>,
        version: u32,
        total: Option<i32>,
        extra: &[(&str, Vec<u8>)],
    ) -> Cursor<Vec<u8>> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&(names.len() as u64).to_le_bytes());
        let pairs = if index.is_some() { 3u64 } else { 1u64 };
        bytes.extend_from_slice(
            &(pairs + u64::from(total.is_some()) + extra.len() as u64).to_le_bytes(),
        );
        for (name, value) in extra {
            text(&mut bytes, name);
            bytes.extend_from_slice(value);
        }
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

    fn tagged_text(value: &str) -> Vec<u8> {
        let mut bytes = 8u32.to_le_bytes().to_vec();
        text(&mut bytes, value);
        bytes
    }
    fn tagged_int(tag: u32, value: u32) -> Vec<u8> {
        [tag.to_le_bytes(), value.to_le_bytes()].concat()
    }
    type Metadata = Vec<(&'static str, Vec<u8>)>;
    fn calibration() -> (MatrixSummary, Metadata) {
        (
            MatrixSummary {
                entries: 1,
                matched_tensors: 1,
                chunk_count: 3,
                chunk_size: 512,
            },
            vec![
                ("general.file_type", tagged_int(4, 1)),
                ("quantize.imatrix.file", tagged_text("imatrix.gguf")),
                ("quantize.imatrix.dataset", tagged_text("x")),
                ("quantize.imatrix.entries_count", tagged_int(4, 1)),
                ("quantize.imatrix.chunks_count", tagged_int(4, 3)),
            ],
        )
    }
    #[test]
    fn calibrated_bytes_exclude_header_and_all_alignment() -> Result<()> {
        let (summary, fields) = calibration();
        let (parent, _) =
            QuantizationLayout::default().add_parent(file(&["a", "b", "c"], None, 1, 2))?;
        // Two Q4_0 blocks (18 bytes each) and one unchanged F16 tensor (64).
        // Vary order and final padding without changing any tensor bytes.
        for (names, trim) in [
            ([("a", 2), ("c", 2), ("b", 1)], 0),
            ([("b", 1), ("a", 2), ("c", 2)], 0),
            ([("b", 1), ("c", 2), ("a", 2)], 14),
        ] {
            let mut out = with_metadata(&names, None, 2, None, &fields);
            let len = out.get_ref().len() - trim;
            out.get_mut().truncate(len);
            let (facts, bytes) = parent.check_calibrated_output_bytes(out, &summary)?;
            assert_eq!(facts.tensors, 3);
            assert_eq!(bytes, 100);
        }
        let mut bad = with_metadata(&[("a", 2), ("b", 1), ("c", 2)], None, 2, None, &fields);
        *bad.get_mut().last_mut().ok_or(Error::Invalid)? = 1;
        assert!(parent.check_calibrated_output_bytes(bad, &summary).is_err());
        Ok(())
    }

    #[test]
    fn saved_output_preserves_ordinary_and_checked_matrix_paths() -> Result<()> {
        let (summary, mut fields) = calibration();
        let source = [("a", 1), ("b", 1)];
        let (parent, _) = QuantizationLayout::default().add_parent(mixed(&source, None, 2))?;
        let output =
            |extra: &[(&str, Vec<u8>)]| with_metadata(&[("a", 2), ("b", 1)], None, 2, None, extra);
        parent.check_saved_output(output(&[]))?;
        parent.check_saved_output(output(&fields))?;
        assert!(parent.check_output(output(&fields)).is_err());
        for (key, value) in &fields {
            let mut partial = fields.clone();
            partial.retain(|(k, _)| k != key);
            assert!(parent.check_saved_output(output(&partial)).is_err());
            for replacement in [
                tagged_int(4, 0),
                tagged_int(5, 1),
                tagged_int(4, u32::MAX),
                tagged_text("unsafe"),
                [2, 0, 0, 0, 1, 0].to_vec(),
            ] {
                partial.push((key, replacement));
                assert!(parent.check_saved_output(output(&partial)).is_err());
                partial.pop();
            }
            if key.starts_with("quantize.imatrix.") {
                let (dirty, _) = QuantizationLayout::default().add_parent(with_metadata(
                    &source,
                    None,
                    2,
                    None,
                    &[(key, value.clone())],
                ))?;
                assert!(dirty.check_saved_output(output(&fields)).is_err());
            }
        }
        let mut corrupted = output(&fields);
        *corrupted.get_mut().last_mut().ok_or(Error::Invalid)? = 1;
        assert!(parent.check_saved_output(corrupted).is_err());
        fields.retain(|(k, _)| !k.ends_with("_count"));
        fields.push((
            "quantize.imatrix.chunks_count",
            tagged_int(4, i32::MAX as u32),
        ));
        fields.push(("quantize.imatrix.entries_count", tagged_int(4, 2)));
        parent.check_saved_output(output(&fields))?;
        assert!(
            parent
                .check_calibrated_output(output(&fields), &summary)
                .is_err()
        );
        fields.pop();
        fields.push(("quantize.imatrix.entries_count", tagged_int(4, 3)));
        assert!(parent.check_saved_output(output(&fields)).is_err());
        Ok(())
    }

    #[test]
    fn calibrated_output_requires_exact_typed_annotations() -> Result<()> {
        let (summary, mut fields) = calibration();
        let source = [("model", 1), ("unchanged", 1)];
        let candidate = [("model", 2), ("unchanged", 1)];
        let (parent, _) = QuantizationLayout::default().add_parent(mixed(&source, None, 2))?;
        let output = |extra: &[(&str, Vec<u8>)]| with_metadata(&candidate, None, 2, None, extra);
        assert!(parent.check_output(output(&fields)).is_err());
        parent.check_output(output(&[]))?;
        assert!(
            parent
                .check_calibrated_output(output(&[]), &summary)
                .is_err()
        );
        fields.reverse();
        parent.check_calibrated_output(output(&fields), &summary)?;
        for (name, value) in &fields {
            let mut altered = fields.clone();
            altered.retain(|(key, _)| key != name);
            assert!(
                parent
                    .check_calibrated_output(output(&altered), &summary)
                    .is_err()
            );
            for invalid in [
                tagged_text("/private/imatrix.gguf"),
                tagged_text("private"),
                tagged_int(4, 2),
                tagged_int(5, 1),
                tagged_int(5, 3),
            ] {
                altered.push((name, invalid));
                assert!(
                    parent
                        .check_calibrated_output(output(&altered), &summary)
                        .is_err()
                );
                altered.pop();
            }
            if *name == "general.file_type" {
                continue;
            }
            let (marked, _) = QuantizationLayout::default().add_parent(with_metadata(
                &source,
                None,
                2,
                None,
                &[(name, value.clone())],
            ))?;
            assert!(
                marked
                    .check_calibrated_output(output(&fields), &summary)
                    .is_err()
            );
        }
        for key in [
            "quantize.imatrix.extra",
            "general.name",
            "quantize.imatrix.file",
        ] {
            let mut extra = fields.clone();
            extra.push((key, tagged_text("imatrix.gguf")));
            assert!(parent.check_saved_output(output(&extra)).is_err());
            assert!(
                parent
                    .check_calibrated_output(output(&extra), &summary)
                    .is_err()
            );
        }
        let annotation = ("quantize.imatrix.comment", tagged_text("original"));
        let (marked, _) = QuantizationLayout::default().add_parent(with_metadata(
            &source,
            None,
            2,
            None,
            std::slice::from_ref(&annotation),
        ))?;
        fields.push(annotation);
        assert!(marked.check_saved_output(output(&fields)).is_err());
        assert!(
            marked
                .check_calibrated_output(output(&fields), &summary)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn calibrated_output_preserves_tensor_and_summary_checks() -> Result<()> {
        let (summary, fields) = calibration();
        let (parent, _) =
            QuantizationLayout::default().add_parent(file(&["a", "b"], None, 1, 2))?;
        let make = |version| with_metadata(&[("a", 2), ("b", 1)], None, version, None, &fields);
        for bad in [
            make(1),
            make(3),
            with_metadata(&[("a", 2), ("b", 1)], Some(0), 2, None, &fields),
            with_metadata(&[("a", 1), ("b", 1)], None, 2, None, &fields),
            with_metadata(&[("a", 2), ("other", 1)], None, 2, None, &fields),
        ] {
            assert!(parent.check_saved_output(bad.clone()).is_err());
            assert!(parent.check_calibrated_output(bad, &summary).is_err());
        }
        let mut altered = make(2);
        *altered.get_mut().last_mut().ok_or(Error::Invalid)? = 1;
        assert!(parent.check_calibrated_output(altered, &summary).is_err());
        let (first, _) = QuantizationLayout::default().add_parent(file(&["a"], Some(0), 1, 2))?;
        let (merged, _) = first.add_parent(file(&["b"], Some(1), 1, 2))?;
        merged.check_saved_output(mixed(&[("a", 2), ("b", 1)], None, 2))?;
        assert!(merged.check_saved_output(make(2)).is_err());
        assert!(merged.check_calibrated_output(make(2), &summary).is_err());
        let split = |n: u16| {
            let mut value = 2u32.to_le_bytes().to_vec();
            value.extend_from_slice(&n.to_le_bytes());
            value
        };
        let (single, _) = QuantizationLayout::default().add_parent(with_metadata(
            &[("a", 1), ("b", 1)],
            None,
            2,
            None,
            &[("split.no", split(0)), ("split.count", split(1))],
        ))?;
        single.check_output(mixed(&[("a", 2), ("b", 1)], None, 2))?;
        assert!(single.check_saved_output(make(2)).is_err());
        assert!(single.check_calibrated_output(make(2), &summary).is_err());
        for (entries, matched_tensors, chunk_count) in [
            (0, 0, 3),
            (1, 0, 3),
            (2, 2, 3),
            (1, 1, 0),
            (1, 1, 4),
            (1, 1, u32::MAX),
        ] {
            let wrong = MatrixSummary {
                entries,
                matched_tensors,
                chunk_count,
                ..summary
            };
            assert!(parent.check_calibrated_output(make(2), &wrong).is_err());
        }
        Ok(())
    }

    #[test]
    fn lower_bound_accepts_reordered_and_merged_outputs() -> Result<()> {
        let mut preview = ShrinkHeaders::default();
        let mut parent = QuantizationLayout::default();
        for (i, names) in [(0, &["a", "b"][..]), (1, &["c"][..])] {
            let mut shard = file(names, Some(i), 1, 2);
            preview.inspect(&mut shard)?;
            assert_eq!(
                shard.position() + 64 * names.len() as u64,
                shard.get_ref().len() as u64
            );
            shard.set_position(0);
            (parent, _) = parent.add_parent(shard)?;
        }
        let minimum = preview.minimum_layout_bytes()?;
        assert_eq!(minimum, parent.minimum_layout_bytes()?);
        // 24 + 44 + 3 * 41 rounds up to 192. Final Q4 block needs only 18.
        assert_eq!(minimum, Some(192 + 64 + 18));
        let mut out = file(&["b", "c", "a"], None, 2, 2);
        out.get_mut().truncate(274);
        parent.check_output(out)?;
        Ok(())
    }

    #[test]
    fn explicit_alignment_and_small_auxiliaries() -> Result<()> {
        let mut h = ShrinkHeaders::default();
        h.tensor(41, 31, 32, 31 * 32 * 2)?;
        assert_eq!(h.minimum_layout_bytes()?, None);
        for _ in 0..12 {
            h.tensor(41, 256, 1, 512)?;
        }
        // Default alignment wastes more than the cost of an alignment field.
        let header = (24u64 + 44 + 33 + 13 * 41).next_multiple_of(8);
        assert_eq!(
            h.minimum_layout_bytes()?,
            Some(header + 31 * 32 * 2 + 11 * 88 + 84)
        );
        let mut overflow = ShrinkHeaders::default();
        assert!(overflow.tensor(41, 31, 1, u64::MAX).is_err());
        Ok(())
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
