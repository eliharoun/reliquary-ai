#![forbid(unsafe_code)]
use rlq_repair::{Index, Layout};
use sha2::{Digest, Sha256};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let kind = std::env::args().nth(1).ok_or("parser")?;
    if !matches!(
        kind.as_str(),
        "index" | "gguf" | "safetensors" | "record" | "sums"
    ) {
        return Err("kind".into());
    }
    let mut seed = std::fs::read(format!("fuzz/seeds/{kind}"))?;
    let layout = Layout::new(&[1])?;
    if kind == "index" {
        rlq_repair::encode(
            &[1],
            |_, _, _| Ok(()),
            &mut Vec::new(),
            &mut seed,
            &mut Cursor::new(Vec::new()),
        )?;
    }
    if std::env::args().nth(2).as_deref() == Some("--emit-seed") {
        std::io::Write::write_all(&mut std::io::stdout(), &seed)?;
        return Ok(());
    }
    let mut state = 42u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };
    let start = Instant::now();
    let mut count = 0u64;
    while start.elapsed() < Duration::from_secs(301) {
        let mut data = seed.clone();
        for _ in 0..next() % 10 {
            let pos = next() % (data.len() + 1);
            match next() % 6 {
                0 => data.truncate(pos),
                1 => data.insert(pos, next() as u8),
                2 => data.resize(next() % 2048, next() as u8),
                _ => {
                    if let Some(x) = data.get_mut(pos) {
                        *x ^= 1 << (next() % 8)
                    }
                }
            }
        }
        match kind.as_str() {
            "record" => {
                let _ = rlq_vault::records::Manifest::read(&data);
            }
            "sums" => {
                let _ = rlq_vault::records::validate_sums(&data);
            }
            "index" => {
                let _ = Index::verify(Cursor::new(&data), layout, Sha256::digest(&data).into());
            }
            "safetensors" => {
                let _ = rlq_model::safetensors(Cursor::new(data));
            }
            "gguf" => {
                let _ = rlq_model::gguf(Cursor::new(data));
            }
            _ => return Err("kind".into()),
        }
        count += 1;
    }
    eprintln!("{kind} {count} {:?}", start.elapsed());
    Ok(())
}
