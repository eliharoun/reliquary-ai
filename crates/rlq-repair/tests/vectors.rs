#![forbid(unsafe_code)]
use rlq_repair::*;
use sha2::{Digest, Sha256};
use std::io::Cursor;

static LARGE: std::sync::Mutex<()> = std::sync::Mutex::new(());
type Test = Result<(), Box<dyn std::error::Error>>;

fn chunk(x: &mut u64) -> [u8; 8] {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    x.to_le_bytes()
}

#[test]
fn f11_v01_golden_vectors() -> Test {
    let _guard = LARGE.lock()?;
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../../../docs/repair-vectors.json"))?;
    for fixture in fixtures.as_array().ok_or("fixtures")? {
        let mut sums = String::new();
        let mut lengths = Vec::new();
        let mut generators = Vec::new();
        for file in fixture["files"].as_array().ok_or("files")? {
            let size = file["size"].as_u64().ok_or("length")?;
            let seed = file["seed"].as_u64().ok_or("seed")?;
            let mut state = seed;
            let mut digest = Sha256::new();
            let mut block = [0; BLOCK];
            let mut left = size;
            while left > 0 {
                for word in block.chunks_exact_mut(8) {
                    word.copy_from_slice(&chunk(&mut state));
                }
                let n = left.min(BLOCK as u64);
                digest.update(block.get(..n as usize).ok_or("slice")?);
                left -= n;
            }
            let hex = hex(&digest.finalize());
            assert_eq!(file["sha256"], hex);
            sums.push_str(&format!(
                "{hex}  {}\n",
                file["path"].as_str().ok_or("name")?
            ));
            lengths.push(size);
            generators.push(seed);
        }
        assert_eq!(fixture["content_id"], hex(&Sha256::digest(sums.as_bytes())));
        let mut index = Vec::new();
        let mut recovery = Vec::new();
        let mut spool = Cursor::new(Vec::new());
        let start = std::time::Instant::now();
        let seal = encode(
            &lengths,
            |i, _, buf| {
                let seed = generators.get_mut(i).ok_or(Error::Invalid)?;
                for word in buf.chunks_mut(8) {
                    word.copy_from_slice(chunk(seed).get(..word.len()).ok_or(Error::Invalid)?);
                }
                Ok(())
            },
            &mut recovery,
            &mut index,
            &mut spool,
        )?;
        eprintln!("vector {} encode {:?}", fixture["vector"], start.elapsed());
        assert_eq!(fixture["index_bytes"], index.len());
        assert_eq!(fixture["recovery_blocks"], recovery.len() / BLOCK);
        assert_eq!(fixture["data_blocks"], seal.layout.data());
        assert_eq!(fixture["windows"], seal.layout.windows());
        assert_eq!(
            fixture["index_blake3"],
            blake3::hash(&index).to_hex().as_str()
        );
        assert_eq!(
            fixture["recovery_blake3"],
            blake3::hash(&recovery).to_hex().as_str()
        );
        assert_eq!(
            seal.recovery_hash,
            <[u8; 32]>::from(Sha256::digest(&recovery))
        );
        let mut reader = Index::verify(Cursor::new(&index), seal.layout, seal.index_hash)?;
        for w in 0..seal.layout.windows() {
            reader.window(w)?;
        }
        assert!(reader.window(seal.layout.windows()).is_err());
    }
    Ok(())
}

#[test]
fn f11_v15_malformed() -> Test {
    let mut index = Vec::new();
    let seal = encode(
        &[1],
        |_, _, _| Ok(()),
        &mut Vec::new(),
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    for n in [0, 8, 12, 16, 20, 24, 32, 40, 72, index.len() - 1] {
        let mut changed = index.clone();
        *changed.get_mut(n).ok_or("offset")? ^= 1;
        assert!(
            Index::verify(
                Cursor::new(&changed),
                seal.layout,
                Sha256::digest(&changed).into()
            )
            .is_err()
        );
    }
    for len in 0..index.len() {
        assert!(
            Index::verify(
                Cursor::new(index.get(..len).ok_or("slice")?),
                seal.layout,
                seal.index_hash
            )
            .is_err()
        );
    }
    assert!(Index::verify(Cursor::new(&index), seal.layout, [0; 32]).is_err());
    index.push(0);
    assert!(Index::verify(Cursor::new(index), seal.layout, seal.index_hash).is_err());
    assert!(Layout::new(&[u64::MAX, 1]).is_err());
    assert_eq!(Layout::new(&[1 << 40])?.index_bytes(), 563740744);
    Ok(())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::new();
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

#[test]
fn f11_v14_mixed_erasures() -> Test {
    let mut seed = 42;
    for round in 0..36 {
        let lengths = (0..round % 9)
            .map(|_| u64::from_le_bytes(chunk(&mut seed)) % 150000)
            .chain([0])
            .collect::<Vec<_>>();
        let mut data = Vec::new();
        let mut recovery = Vec::new();
        let mut index = Vec::new();
        let seal = encode(
            &lengths,
            |_, _, buf| {
                for x in buf.iter_mut() {
                    *x = u64::from_le_bytes(chunk(&mut seed)) as u8
                }
                let mut padded = vec![0; BLOCK];
                padded
                    .get_mut(..buf.len())
                    .ok_or(Error::Invalid)?
                    .copy_from_slice(buf);
                data.push(padded);
                Ok(())
            },
            &mut recovery,
            &mut index,
            &mut Cursor::new(Vec::new()),
        )?;
        let mut reader = Index::verify(Cursor::new(index), seal.layout, seal.index_hash)?;
        if data.is_empty() {
            assert_eq!(seal.layout.windows(), 0);
            continue;
        }
        let window = reader.window(0)?;
        let missing = (round % 4).min(data.len());
        let lost = round % 3;
        let offset = u64::from_le_bytes(chunk(&mut seed)) as usize % data.len();
        let damaged = |i: usize| (i + offset) % data.len() < missing;
        let result = window.restore(|id, buf| {
            match id {
                Shard::Data(i) if damaged(i) => return Ok(false),
                Shard::Data(i) => buf.copy_from_slice(data.get(i).ok_or(Error::Invalid)?),
                Shard::Recovery(j) if j < lost => buf.fill(0),
                Shard::Recovery(j) => buf.copy_from_slice(
                    recovery
                        .get(j * BLOCK..(j + 1) * BLOCK)
                        .ok_or(Error::Invalid)?,
                ),
            }
            Ok(true)
        });
        if missing + lost > 2 {
            assert!(matches!(result,Err(Error::Deficit(n)) if n==missing+lost-2))
        } else {
            let fixed = result?;
            assert_eq!(fixed.len(), missing);
            for (i, bytes) in fixed {
                assert!(damaged(i));
                assert_eq!(Some(&bytes), data.get(i));
            }
        }
    }
    Ok(())
}

#[test]
fn f11_full_window_memory() -> Test {
    let _guard = LARGE.lock()?;
    let mut recovery = Vec::new();
    let mut index = Vec::new();
    let seal = encode(
        &[4096 * BLOCK as u64],
        |_, offset, buf| {
            buf.fill((offset / BLOCK as u64 % 251 + 1) as u8);
            Ok(())
        },
        &mut recovery,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    let window = Index::verify(Cursor::new(index), seal.layout, seal.index_hash)?.window(0)?;
    let start = std::time::Instant::now();
    let restored = window.restore(|id, buf| {
        match id {
            Shard::Data(i) if i < 205 => return Ok(false),
            Shard::Data(i) => buf.fill((i % 251 + 1) as u8),
            Shard::Recovery(j) => buf.copy_from_slice(
                recovery
                    .get(j * BLOCK..(j + 1) * BLOCK)
                    .ok_or(Error::Invalid)?,
            ),
        }
        Ok(true)
    })?;
    eprintln!("205 erasures {:?}", start.elapsed());
    assert_eq!(restored.len(), 205);
    for (i, b) in restored {
        assert!(b.iter().all(|&x| x == (i + 1) as u8))
    }
    Ok(())
}

#[test]
fn f11_decoder_workspace_only() -> Test {
    let _guard = LARGE.lock()?;
    let mut decoder = reed_solomon_simd::ReedSolomonDecoder::new(4096, 205, BLOCK)?;
    let zero = [0; BLOCK];
    for i in 205..4096 {
        decoder.add_original_shard(i, zero.as_slice())?;
    }
    for j in 0..205 {
        decoder.add_recovery_shard(j, zero.as_slice())?;
    }
    let decoded = decoder.decode()?;
    assert_eq!(decoded.restored_original(0), Some(zero.as_slice()));
    Ok(())
}

#[test]
fn slices_reject_new_erasure_between_passes() -> Test {
    let mut parity = vec![];
    let mut index = vec![];
    let seal = encode(
        &[BLOCK as u64 * 3],
        |_, _, buf| {
            buf.fill(19);
            Ok(())
        },
        &mut parity,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    let window = Index::verify(Cursor::new(index), seal.layout, seal.index_hash)?.window(0)?;
    let mut round = 0;
    let result = window.restore(|id, buf| {
        match id {
            Shard::Data(0) => {
                round += 1;
                return Ok(false);
            }
            Shard::Data(1) if round > 1 => return Ok(false),
            Shard::Data(_) => buf.fill(19),
            Shard::Recovery(j) => buf.copy_from_slice(
                parity
                    .get(j * BLOCK..(j + 1) * BLOCK)
                    .ok_or(Error::Invalid)?,
            ),
        }
        Ok(true)
    });
    assert!(matches!(result, Err(Error::Invalid)));
    Ok(())
}
