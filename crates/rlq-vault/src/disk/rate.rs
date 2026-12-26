//! Observe verified GGUF reads in one inspection. No new payload reads,
//! portable identifiers or time-dependent input to an integrity decision.
use super::*;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

pub const SAMPLE_BYTES: u64 = 256 << 20;

#[derive(Clone, Copy, Default)]
pub(super) struct Meter {
    bytes: u64,
    elapsed: Duration,
}

impl Meter {
    fn rate(self) -> Option<u64> {
        if self.bytes != SAMPLE_BYTES {
            return None;
        }
        let rate = u128::from(self.bytes)
            .checked_mul(1_000_000_000)?
            .checked_div(self.elapsed.as_nanos())?;
        u64::try_from(rate).ok()
    }
}
pub(super) struct Observed<'a, S> {
    pub source: &'a S,
    pub meter: Option<&'a Cell<Meter>>,
    pub cancelled: Option<&'a dyn Fn() -> bool>,
}
impl<S: Snapshot> Snapshot for Observed<'_, S> {
    fn payload_names(&self) -> std::result::Result<BTreeSet<String>, scan::Error> {
        self.source.payload_names()
    }
    fn length(&self, path: &str) -> std::result::Result<Option<u64>, scan::Error> {
        self.source.length(path)
    }
    fn read_exact(
        &self,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> std::result::Result<(), scan::Error> {
        if self.cancelled.is_some_and(|cancel| cancel()) {
            return Err(scan::Error::Cancelled);
        }
        let Some(cell) = self.meter else {
            return self.source.read_exact(path, offset, out);
        };
        let mut sample = cell.get();
        if sample.bytes == SAMPLE_BYTES
            || !path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("gguf"))
        {
            return self.source.read_exact(path, offset, out);
        }
        let count = out.len().min((SAMPLE_BYTES - sample.bytes) as usize);
        let (first, tail) = out.split_at_mut(count);
        let start = Instant::now();
        self.source.read_exact(path, offset, first)?;
        sample.elapsed = sample.elapsed.saturating_add(start.elapsed());
        sample.bytes += count as u64;
        cell.set(sample);
        if !tail.is_empty() {
            self.source
                .read_exact(path, offset.checked_add(count as u64).ok_or(BAD)?, tail)?;
        }
        Ok(())
    }
}

/// One read-only inspection session on a single vault. Partial measurements
/// are committed only after the entire model and recovery data pass review.
pub struct RunReads<'a> {
    vault: &'a Vault,
    meter: Meter,
}
impl<'a> RunReads<'a> {
    pub fn new(vault: &'a Vault) -> Self {
        Self {
            vault,
            meter: Meter::default(),
        }
    }
    pub fn inspect(&mut self, local: &Directory, dir: &Directory) -> Result<Check> {
        ensure(dir.identity().device == self.vault.root.identity().device)?;
        if self.meter.bytes == SAMPLE_BYTES {
            // Keep all integrity checks, without timing the subsequent reads.
            return super::inspect(self.vault, local, dir);
        }
        let (r, _) = auth(self.vault, dir, None)?;
        let pin = local.pin(self.vault.id, r.pin().model)?;
        let meter = Cell::new(self.meter);
        let check = examine_progress(
            self.vault,
            dir,
            pin.as_ref(),
            Some(&meter),
            None,
            |_, _, _| Ok(()),
        )?;
        if check.intact() {
            self.meter = meter.get();
        }
        Ok(check)
    }
    pub fn rate(&self) -> Option<u64> {
        self.meter.rate()
    }
}

pub fn inspect_run(
    vault: &Vault,
    local: &Directory,
    dir: &Directory,
) -> Result<(Check, Option<u64>)> {
    let mut reads = RunReads::new(vault);
    let check = reads.inspect(local, dir)?;
    Ok((check, reads.rate()))
}

#[test]
fn rate_requires_complete_sample_and_nonzero_time() {
    let rate = |bytes, nanos| {
        Meter {
            bytes,
            elapsed: Duration::from_nanos(nanos),
        }
        .rate()
    };
    assert_eq!(rate(SAMPLE_BYTES - 1, 100), None);
    assert_eq!(rate(SAMPLE_BYTES, 0), None);
    assert_eq!(rate(SAMPLE_BYTES, SAMPLE_BYTES * 5), Some(200_000_000));
    assert_eq!(rate(SAMPLE_BYTES, SAMPLE_BYTES * 5 + 1), Some(199_999_999));
}

#[test]
fn sample_boundary_preserves_tail_and_excludes_other_files() -> Result<()> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| BAD)?;
    let base = std::env::temp_dir().canonicalize().map_err(Failure::from)?;
    let name = format!("read-{}", records::digest(&nonce));
    let root = Directory::absolute(&base)?.mkdir(&name)?;
    let files = root.mkdir("files")?;
    files.put_new("weights.GGUF", b"abcdefgh")?;
    files.put_new("notes.txt", b"ignored")?;
    let tree = Tree::open(&root)?;
    let meter = Cell::new(Meter {
        bytes: SAMPLE_BYTES - 3,
        elapsed: Duration::ZERO,
    });
    let sample = Observed {
        source: &tree,
        meter: Some(&meter),
        cancelled: None,
    };
    let mut bytes = [0u8; 6];
    sample.read_exact("files/notes.txt", 0, &mut bytes)?;
    assert_eq!(meter.get().bytes, SAMPLE_BYTES - 3);
    sample.read_exact("files/weights.GGUF", 2, &mut bytes)?;
    assert_eq!(&bytes, b"cdefgh");
    assert_eq!(meter.get().bytes, SAMPLE_BYTES);
    let elapsed = meter.get().elapsed;
    sample.read_exact("files/weights.GGUF", 0, &mut bytes)?;
    assert_eq!(elapsed, meter.get().elapsed);
    assert_eq!(&bytes, b"abcdef");
    meter.set(Meter {
        bytes: SAMPLE_BYTES - 1,
        elapsed: Duration::ZERO,
    });
    assert!(
        sample
            .read_exact("files/weights.GGUF", 7, &mut bytes)
            .is_err()
    );
    std::fs::remove_dir_all(base.join(name)).map_err(Failure::from)?;
    Ok(())
}
