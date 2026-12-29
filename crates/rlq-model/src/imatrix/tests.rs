use super::*;
use std::io::Cursor;

fn text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}

fn prefix(tensors: u64, pairs: u64) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(tensors.to_le_bytes());
    out.extend(pairs.to_le_bytes());
    out
}

fn tensor(out: &mut Vec<u8>, name: &str, dims: &[u64], tag: u32, offset: u64) {
    text(out, name);
    out.extend((dims.len() as u32).to_le_bytes());
    for n in dims {
        out.extend(n.to_le_bytes());
    }
    out.extend(tag.to_le_bytes());
    out.extend(offset.to_le_bytes());
}

fn parent(dims: &[u64], tag: u32, split: bool) -> Cursor<Vec<u8>> {
    let mut p = prefix(2, if split { 2 } else { 0 });
    if split {
        for (key, value) in [("split.no", 0u16), ("split.count", 2)] {
            text(&mut p, key);
            p.extend(2u32.to_le_bytes());
            p.extend(value.to_le_bytes());
        }
    }
    tensor(&mut p, "block.w", dims, tag, 0);
    tensor(&mut p, "other", &[8, 2], 1, 1024);
    p.resize(p.len().next_multiple_of(32) + 1056, 0);
    Cursor::new(p)
}

type Item<'a> = (&'a str, &'a [u64], f32);

fn matrix(items: &[Item<'_>], schema: bool) -> Vec<u8> {
    named_matrix(items, schema, &["private"], 32)
}

fn named_matrix(items: &[Item<'_>], schema: bool, datasets: &[&str], alignment: usize) -> Vec<u8> {
    let mut out = prefix(
        items.len() as u64,
        4 + u64::from(schema) + u64::from(alignment != 32),
    );
    text(&mut out, "general.type");
    out.extend(8u32.to_le_bytes());
    text(&mut out, "imatrix");
    for (key, val) in [("imatrix.chunk_count", 3u32), ("imatrix.chunk_size", 512)] {
        text(&mut out, key);
        out.extend(4u32.to_le_bytes());
        out.extend(val.to_le_bytes());
    }
    let mut array = |key: &str, values: &[&str]| {
        text(&mut out, key);
        out.extend(9u32.to_le_bytes());
        out.extend(8u32.to_le_bytes());
        out.extend((values.len() as u64).to_le_bytes());
        for s in values {
            text(&mut out, s);
        }
    };
    array("imatrix.datasets", datasets);
    if schema {
        array("imatrix.stats_schema", &SCHEMA);
    }
    // A writer must honor alignment even when it follows the dataset array.
    if alignment != 32 {
        text(&mut out, "general.alignment");
        out.extend(4u32.to_le_bytes());
        out.extend((alignment as u32).to_le_bytes());
    }
    let mut bytes = Vec::new();
    for &(name, dims, value) in items {
        tensor(&mut out, name, dims, 0, bytes.len() as u64);
        for _ in 0..dims.iter().product::<u64>() {
            bytes.extend(value.to_le_bytes());
        }
        bytes.resize(bytes.len().next_multiple_of(alignment), 0);
    }
    out.resize(out.len().next_multiple_of(alignment), 0);
    out.extend(bytes);
    out
}

const SQUARES: Item<'static> = ("block.w.in_sum2", &[8], 0.);
const COUNTS: Item<'static> = ("block.w.counts", &[1], 3.);

#[test]
fn private_copy_replaces_all_datasets_and_realigns_the_payload() -> Result<()> {
    let first = "private-folder/".repeat(120);
    let second = "資料".repeat(500);
    let items: &[Item<'_>] = &[
        ("block.w.in_sum2", &[8], 0.125),
        ("block.w.stats", &[12], -2.),
        ("block.w.in_sum", &[8, 1], -1.25),
        COUNTS,
    ];
    let model = || parent(&[8, 2], 1, false);
    for alignment in [8, 32, 256] {
        let mut original = named_matrix(items, true, &[&first, &second, "last"], alignment);
        let mut reference = named_matrix(items, true, &["x"], alignment);
        for trim in [0, alignment - 4] {
            // The last count may end exactly at EOF without its final padding.
            original.truncate(original.len() - trim);
            reference.truncate(reference.len() - trim);
            let summary = check_imatrix(model(), Cursor::new(&original))?;
            let mut output = Vec::new();
            assert_eq!(
                write_private_imatrix(model(), Cursor::new(&original), &mut output)?,
                summary
            );
            assert_eq!(output, reference);
            assert_eq!(check_imatrix(model(), Cursor::new(&output))?, summary);
            let mut repeated = Vec::new();
            write_private_imatrix(model(), Cursor::new(&output), &mut repeated)?;
            assert_eq!(repeated, output);
        }
    }
    Ok(())
}

#[test]
fn private_copy_rejects_invalid_originals_and_short_writes() -> Result<()> {
    let items = [SQUARES, COUNTS];
    let valid = matrix(&items, false);
    let mut bad_padding = valid.clone();
    *bad_padding.last_mut().ok_or(Error::Invalid)? = 1;
    for invalid in [
        named_matrix(&items, false, &[], 32),
        named_matrix(&items, false, &["first", "  "], 32),
        named_matrix(&items, false, &["first", "a\0b"], 32),
        matrix(&[SQUARES, ("block.w.counts", &[1], f32::NAN)], false),
        bad_padding,
    ] {
        let model = || parent(&[8, 2], 1, false);
        assert!(check_imatrix(model(), Cursor::new(&invalid)).is_err());
        assert!(write_private_imatrix(model(), Cursor::new(invalid), Vec::new()).is_err());
    }
    assert!(
        write_private_imatrix(parent(&[4, 2], 1, false), Cursor::new(&valid), Vec::new()).is_err()
    );
    let size = named_matrix(&items, false, &["x"], 32).len();
    for capacity in [0, size - 1] {
        let mut short = vec![0; capacity];
        assert_eq!(
            write_private_imatrix(
                parent(&[8, 2], 1, false),
                Cursor::new(&valid),
                short.as_mut_slice()
            ),
            Err(Error::Io(std::io::ErrorKind::WriteZero))
        );
    }
    Ok(())
}

#[test]
fn partial_coverage_and_expert_axes() -> Result<()> {
    for schema in [true, false] {
        let mut p = parent(&[8, 2], 1, false);
        let data = matrix(
            &[
                SQUARES,
                COUNTS,
                ("block.w.in_sum", &[8, 1], -1.),
                ("block.w.stats", &[12], -2.),
            ],
            schema,
        );
        let summary = check_imatrix(&mut p, Cursor::new(data))?;
        assert_eq!(
            summary,
            MatrixSummary {
                entries: 1,
                matched_tensors: 1,
                chunk_count: 3,
                chunk_size: 512
            }
        );
        assert_eq!(p.position() + 1056, p.get_ref().len() as u64);
    }
    let experts = matrix(
        &[
            ("block.w.in_sum2", &[8, 6], 0.),
            ("block.w.counts", &[1, 6], 2.),
            ("other.in_sum2", &[8, 1], 1.),
            ("other.counts", &[1], 1.),
        ],
        false,
    );
    let summary = check_imatrix(parent(&[8, 2, 2, 3], 30, false), Cursor::new(&experts))?;
    assert_eq!(summary.matched_tensors, 2);
    assert!(check_imatrix(parent(&[8, 2, 2], 1, false), Cursor::new(&experts)).is_err());
    Ok(())
}

#[test]
fn rejects_unsafe_or_unmatched_groups() {
    for items in [
        vec![SQUARES, COUNTS, COUNTS],
        vec![SQUARES, SQUARES],
        vec![SQUARES, ("unknown.counts", &[1], 3.)],
        vec![SQUARES, ("block.w.counts", &[1], 0.)],
        vec![SQUARES, ("block.w.counts", &[1], 0.5)],
        vec![SQUARES, ("block.w.counts", &[1], i64::MAX as f32)],
        vec![SQUARES, ("block.w.counts", &[2], 2.)],
        vec![("block.w.in_sum2", &[8], -1.), COUNTS],
        vec![("block.w.in_sum2", &[4, 2], 0.), COUNTS],
        vec![("block.w.in_sum2", &[8], f32::NAN), COUNTS],
        vec![SQUARES, COUNTS, ("block.w.in_sum", &[4], 1.)],
        vec![SQUARES, COUNTS, ("block.w.in_sum", &[8], f32::INFINITY)],
        vec![SQUARES, COUNTS, ("block.w.stats", &[11], 1.)],
        vec![SQUARES, COUNTS, ("block.w.extra", &[1], 1.)],
    ] {
        assert!(
            check_imatrix(
                parent(&[8, 2], 1, false),
                Cursor::new(matrix(&items, false))
            )
            .is_err()
        );
    }
    let data = matrix(&[SQUARES, COUNTS], false);
    for p in [
        parent(&[8, 2], 1, true),
        parent(&[8, 2], 0, false),
        parent(&[4, 2], 1, false),
        parent(&[8], 1, false),
    ] {
        assert!(check_imatrix(p, Cursor::new(&data)).is_err());
    }
}

#[test]
fn rejects_malformed_metadata_offsets_and_padding() -> Result<()> {
    let data = matrix(&[SQUARES, COUNTS], true);
    let valid = |raw: &[u8]| check_imatrix(parent(&[8, 2], 1, false), Cursor::new(raw)).is_ok();
    assert!(valid(&data));
    for (key, delta, value) in [
        ("GGUF", 0, 2),
        ("imatrix.chunk_count", 4, 0),
        ("imatrix.chunk_size", 0, 5),
        ("imatrix.datasets", 4, 4),
        ("imatrix.datasets", 8, 0),
        ("private", -1, 0),
        ("sum_sq", -1, 0),
        ("block.w.counts", 12, 1),
        ("block.w.counts", 16, 0),
    ] {
        let mut changed = data.clone();
        let end = data
            .windows(key.len())
            .position(|w| w == key.as_bytes())
            .ok_or(Error::Invalid)?
            + key.len();
        *changed
            .get_mut(end.checked_add_signed(delta).ok_or(Error::Invalid)?)
            .ok_or(Error::Invalid)? = value;
        assert!(!valid(&changed), "{key}");
    }
    let mut changed = data.clone();
    *changed.last_mut().ok_or(Error::Invalid)? = 1;
    assert!(!valid(&changed));
    changed.truncate(data.len() - 1);
    assert!(!valid(&changed));
    changed.truncate(data.len() - 28);
    assert!(valid(&changed));
    changed.pop();
    assert!(!valid(&changed));
    Ok(())
}
