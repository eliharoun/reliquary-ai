#![forbid(unsafe_code)]
use rlq_model::*;
use std::io::Cursor;

fn safe(header: &str, size: usize) -> Vec<u8> {
    let mut data = (header.len() as u64).to_le_bytes().to_vec();
    data.extend_from_slice(header.as_bytes());
    data.resize(data.len() + size, 0);
    data
}

#[test]
fn r06_safetensors() {
    let good = r#"{"x":{"shape":[2],"dtype":"F16","data_offsets":[0,4]},"y":{"shape":[0],"dtype":"I8","data_offsets":[4,4]}}"#;
    assert!(safetensors(Cursor::new(safe(good, 4))).is_ok());
    for bad in [
        good.replace("y", "x").replace("dtxpe", "dtype"),
        good.replace("[2]", "[18446744073709551615,2]"),
        good.replace("0,4", "1,5"),
        good.replace("F16", "F128"),
        good.replace("4,4", "2,2"),
        good.replace("[2]", "[2],\"shape\":[2]"),
    ] {
        assert!(safetensors(Cursor::new(safe(&bad, 4))).is_err());
    }
    assert!(safetensors(Cursor::new(safe(good, 5))).is_err());
    assert!(safetensors(Cursor::new(u64::MAX.to_le_bytes())).is_err());
}

fn string(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}
fn fixture(version: u32, offset: u64) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend(version.to_le_bytes());
    out.extend(1u64.to_le_bytes());
    out.extend(2u64.to_le_bytes());
    for (key, value) in [
        ("general.architecture", "llama"),
        ("tokenizer.chat_template", "{{ untrusted }}"),
    ] {
        string(&mut out, key);
        out.extend(8u32.to_le_bytes());
        string(&mut out, value);
    }
    string(&mut out, "x");
    out.extend(1u32.to_le_bytes());
    out.extend(2u64.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(offset.to_le_bytes());
    out.resize(out.len().next_multiple_of(32) + 8, 0);
    out
}
#[test]
fn f16_r06_gguf() -> Result<(), Error> {
    for version in [2, 3] {
        let input = fixture(version, 0);
        let facts = gguf(Cursor::new(&input))?;
        assert_eq!(facts.architecture.as_deref(), Some("llama"));
        assert!(facts.template);
        for n in 0..input.len() {
            assert!(gguf(Cursor::new(input.get(..n).ok_or(Error::Invalid)?)).is_err());
        }
    }
    for data in [
        fixture(1, 0),
        fixture(3, 1),
        fixture(3, u64::MAX),
        b"not a model".to_vec(),
    ] {
        assert!(gguf(Cursor::new(data)).is_err());
    }
    Ok(())
}

fn header(tensors: u64, pairs: u64) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(tensors.to_le_bytes());
    out.extend(pairs.to_le_bytes());
    out
}
fn tensor(out: &mut Vec<u8>, name: &str, width: u64, tag: u32, offset: u64) {
    string(out, name);
    out.extend(1u32.to_le_bytes());
    out.extend(width.to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(offset.to_le_bytes());
}
#[test]
fn r06_tensor_ranges_and_budgets() {
    for (name, width, tag, offset) in [
        ("x", 1, 0, 32),
        ("y", 1, 0, 0),
        ("y", 1, 0, 64),
        ("y", u64::MAX, 0, 32),
        ("y", 1, 12, 32),
        ("y", 2, 999, 32),
    ] {
        let mut input = header(2, 0);
        tensor(&mut input, "x", 1, 0, 0);
        tensor(&mut input, name, width, tag, offset);
        input.resize(input.len().next_multiple_of(32) + 64, 0);
        assert!(gguf(Cursor::new(input)).is_err());
    }
    for (t, m) in [(u64::MAX, 0), (1_000_001, 0), (0, 65537), (0, u64::MAX)] {
        assert!(gguf(Cursor::new(header(t, m))).is_err());
    }
    for name in ["gguf", "safetensors"] {
        let data = if name == "gguf" {
            include_bytes!("../../../fuzz/seeds/gguf").as_slice()
        } else {
            include_bytes!("../../../fuzz/seeds/safetensors").as_slice()
        };
        let mut reader = Cursor::new(data);
        if name == "gguf" {
            assert!(gguf(&mut reader).is_ok());
            assert_eq!(reader.position() + 8, data.len() as u64);
        } else {
            assert!(safetensors(&mut reader).is_ok());
            assert_eq!(reader.position() + 4, data.len() as u64);
        }
    }
}

#[test]
fn f16_per_layer_metadata() {
    for n in [1, 2, 3] {
        let mut input = header(0, 3);
        string(&mut input, "general.architecture");
        input.extend(8u32.to_le_bytes());
        string(&mut input, "test");
        string(&mut input, "test.block_count");
        input.extend(4u32.to_le_bytes());
        input.extend(2u32.to_le_bytes());
        string(&mut input, "test.attention.head_count");
        input.extend(9u32.to_le_bytes());
        input.extend(4u32.to_le_bytes());
        input.extend((n as u64).to_le_bytes());
        for _ in 0..n {
            input.extend(8u32.to_le_bytes());
        }
        assert_eq!(gguf(Cursor::new(input)).is_ok(), n == 2);
    }
}

#[test]
fn r06_duplicate_and_nested() {
    let mut dup = header(0, 2);
    for _ in 0..2 {
        string(&mut dup, "general.architecture");
        dup.extend(8u32.to_le_bytes());
        string(&mut dup, "x");
    }
    assert!(gguf(Cursor::new(dup)).is_err());
    let mut nested = header(0, 1);
    string(&mut nested, "test");
    nested.extend(9u32.to_le_bytes());
    nested.extend(9u32.to_le_bytes());
    nested.extend(0u64.to_le_bytes());
    assert!(gguf(Cursor::new(nested)).is_err());
    for bad in [
        r#"{"__metadata__":{"same":"x","same":"x"}}"#,
        r#"{"x":{"dtype":"I8","shape":[1],"data_offsets":[1,2]}}"#,
        r#"{"x":{"dtype":"I8","shape":[1],"data_offsets":[0,1]},"y":{"dtype":"I8","shape":[1],"data_offsets":[0,1]}}"#,
    ] {
        assert!(safetensors(Cursor::new(safe(bad, 2))).is_err());
    }
}

#[test]
fn f26_precision_from_tensor_descriptors() -> Result<(), Error> {
    for (tag, n, eligible) in [
        (0u32, 128, false),
        (1, 64, true),
        (30, 64, true),
        (8, 34, true),
        (2, 18, false),
        (6, 22, false),
        (14, 210, false),
    ] {
        let mut raw = b"GGUF".to_vec();
        raw.extend(3u32.to_le_bytes());
        raw.extend(1u64.to_le_bytes());
        raw.extend(1u64.to_le_bytes());
        string(&mut raw, "general.quantization_version");
        raw.extend(4u32.to_le_bytes());
        raw.extend(2u32.to_le_bytes());
        string(&mut raw, "blk.0.weight");
        raw.extend(2u32.to_le_bytes());
        raw.extend((if tag == 14 { 256u64 } else { 32u64 }).to_le_bytes());
        raw.extend(1u64.to_le_bytes());
        raw.extend(tag.to_le_bytes());
        raw.extend(0u64.to_le_bytes());
        raw.resize(raw.len().next_multiple_of(32) + n, 0);
        assert_eq!(gguf(Cursor::new(raw))?.shrinkable(), eligible);
    }
    Ok(())
}
