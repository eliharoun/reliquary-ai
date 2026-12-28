//! Standalone recovery never borrows free space from a supplying drive.
use super::*;
const RESERVE: u64 = 2 << 30;
const FULL: Failure = Failure::io(io::ErrorKind::StorageFull);

#[derive(Clone, Copy)]
pub struct RestoreSpace {
    unit: u64,
    total: u64,
    intent: u64,
    data: u64,
    rebuild: u64,
}
impl RestoreSpace {
    fn calculate<'a>(
        files: impl Iterator<Item = (&'a str, u64)>,
        layout: rlq_repair::Layout,
        unit: u64,
    ) -> Result<Self> {
        ensure(unit != 0)?;
        let round = |n: u64| n.checked_next_multiple_of(unit).ok_or(FULL);
        // Stage, files and repair. The manifest is strictly sorted, so each
        // directory prefix is new exactly when the previous path lacks it.
        let mut directories = 3u64;
        let mut previous = "";
        let mut payload = 0u64;
        let mut data = 0u64;
        for (name, size) in files {
            let path = name.strip_prefix("files/").ok_or(BAD)?;
            ensure(path > previous)?;
            for (pos, _) in path.match_indices('/') {
                if !previous.starts_with(path.get(..=pos).ok_or(BAD)?) {
                    directories = directories.checked_add(1).ok_or(FULL)?;
                }
            }
            previous = path;
            data = data.checked_add(size).ok_or(FULL)?;
            payload = payload.checked_add(round(size)?).ok_or(FULL)?;
        }
        let rebuild = crate::fsx::space(
            [layout.index_bytes(); 3]
                .into_iter()
                .chain([layout.recovery_bytes(), 64 << 20]),
            unit,
            u64::MAX,
            false,
        )
        .map_err(|_| FULL)?;
        let intent = round(64)?;
        let total = directories
            .checked_mul(unit)
            .and_then(|n| n.checked_add(payload))
            .and_then(|n| n.checked_add(intent))
            .and_then(|n| n.checked_add(rebuild))
            .ok_or(FULL)?;
        Ok(Self {
            unit,
            total,
            intent,
            data,
            rebuild,
        })
    }
    pub(super) fn unit(&self) -> u64 {
        self.unit
    }
    pub fn peak_bytes(&self) -> u64 {
        self.total - RESERVE
    }
    fn require(&self, (unit, free): (u64, u64), bytes: u64) -> Result<()> {
        ensure(unit == self.unit)?;
        if free < bytes {
            return Err(FULL);
        }
        Ok(())
    }
    pub(super) fn before_intent(&self, parent: &Directory) -> Result<()> {
        // The temporary receipt is already synced. Its rename needs no
        // second copy of those bytes.
        self.require(parent.available()?, self.total - self.intent)
    }
    pub(super) fn writes(&self) -> Writes<'_> {
        Writes {
            space: self,
            remaining: std::cell::Cell::new(Some(self.data)),
            pending: Default::default(),
        }
    }
}

// The standalone sink never skips files. Count received bytes as pending
// until materialize checks the destination immediately before each patch.
pub(super) struct Writes<'a> {
    space: &'a RestoreSpace,
    remaining: std::cell::Cell<Option<u64>>,
    pending: std::cell::Cell<u64>,
}
impl Writes<'_> {
    pub(super) fn step(&self, parent: &Directory, step: TransferStep) -> Result<()> {
        match step {
            TransferStep::Payload(n) => {
                let pending = self.pending.get().checked_add(n).ok_or(BAD)?;
                ensure(pending <= self.remaining.get().ok_or(BAD)?)?;
                self.pending.set(pending);
            }
            TransferStep::Publish => {
                ensure(self.remaining.get() == Some(0) && self.pending.get() == 0)?;
                self.space
                    .require(parent.available()?, self.space.rebuild)?;
                self.remaining.set(None);
            }
        }
        Ok(())
    }
    pub(super) fn verify(&self, parent: &Directory) -> Result<()> {
        self.check(parent.available()?)
    }
    fn check(&self, available: (u64, u64)) -> Result<()> {
        if let Some(left) = self.remaining.get() {
            self.space
                .require(available, self.space.rebuild.checked_add(left).ok_or(FULL)?)?;
            self.remaining
                .set(Some(left.checked_sub(self.pending.replace(0)).ok_or(BAD)?));
            Ok(())
        } else {
            self.space.require(available, RESERVE)
        }
    }
}
impl Reference {
    /// Fresh managed copies rebuild every signed payload entry even when
    /// donors supply missing bytes. The caller accounts for the reserve once
    /// across the batch. No capacity is borrowed from a supplying drive.
    pub fn copy_peak(&self, unit: u64, history: u64) -> Result<u64> {
        let space = RestoreSpace::calculate(
            self.payload_hashes().map(|(name, size, _)| (name, size)),
            self.manifest().layout,
            unit,
        )?;
        // Replace the standalone intent with destination acceptance, a
        // possible model group, history and rounding slack for six separate
        // metadata files within the rebuild allowance.
        space
            .peak_bytes()
            .checked_sub(space.intent)
            .and_then(|n| n.checked_add(4096u64.checked_next_multiple_of(unit)?))
            .and_then(|n| n.checked_add(unit.checked_mul(7)?))
            .and_then(|n| n.checked_add(history.checked_next_multiple_of(unit)?))
            .ok_or(FULL)
    }
}

impl Proof {
    pub fn restore_space(&self, (unit, free): (u64, u64)) -> Result<RestoreSpace> {
        let space = RestoreSpace::calculate(
            self.reference
                .payload_hashes()
                .map(|(name, size, _)| (name, size)),
            self.reference.manifest().layout,
            unit,
        )?;
        space.require((unit, free), space.total)?;
        Ok(space)
    }
}

#[test]
fn nested_directories_and_changing_capacity() -> Result<()> {
    let files = [
        ("files/a/b/c", 1),
        ("files/a/b/d", 0),
        ("files/a/x", 4097),
        ("files/ab/y", 4),
    ];
    let layout = rlq_repair::Layout::new(&[1, 0, 4097, 4]).map_err(|_| BAD)?;
    for unit in [4096u64, 65536] {
        let space = RestoreSpace::calculate(files.into_iter(), layout, unit)?;
        let writes = space.writes();
        writes.pending.set(4097);
        assert_eq!(writes.check((unit, space.rebuild + 4101)), Err(FULL));
        writes.check((unit, space.rebuild + 4102))?;
        assert_eq!(writes.remaining.get(), Some(5));
        assert_eq!(writes.check((unit, space.rebuild + 4)), Err(FULL));
        writes.check((unit, space.rebuild + 5))?;
        let payload = unit * 2 + 4097u64.next_multiple_of(unit);
        assert_eq!(space.total, space.rebuild + payload + unit * (6 + 1));
        space.require((unit, space.total), space.total)?;
        assert_eq!(
            space.require((unit, space.total - 1), space.total),
            Err(FULL)
        );
        assert_eq!(
            space.require((unit, space.rebuild - 1), space.rebuild),
            Err(FULL)
        );
        assert!(space.require((unit * 2, u64::MAX), space.total).is_err());
    }
    assert!(RestoreSpace::calculate(files.into_iter().rev(), layout, 4096).is_err());
    assert!(RestoreSpace::calculate(files.into_iter(), layout, u64::MAX).is_err());
    Ok(())
}
