//! Destination first. Never advance to removal durability or a success
//! receipt if the destination flush failed. Errors after the rename require
//! reconciliation, never automatic rollback or a second rename.
pub(super) fn commit<E>(
    sync_stage: impl FnOnce() -> Result<(), E>,
    guarded_rename: impl FnOnce() -> Result<(), E>,
    sync_destination: impl FnOnce() -> Result<(), E>,
    sync_source: impl FnOnce() -> Result<(), E>,
    readback: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    sync_stage()?;
    guarded_rename()?;
    sync_destination()?;
    sync_source()?;
    readback()
}

#[test]
fn all_stops_preserve_the_first_error() {
    use std::cell::RefCell;
    for stop in 0..=5 {
        let visited = RefCell::new(Vec::new());
        let step = |index| {
            visited.borrow_mut().push(index);
            if index == stop { Err(index) } else { Ok(()) }
        };
        let result = commit(|| step(0), || step(1), || step(2), || step(3), || step(4));
        assert_eq!(result, if stop < 5 { Err(stop) } else { Ok(()) });
        assert_eq!(visited.into_inner(), (0..=stop.min(4)).collect::<Vec<_>>());
    }
}
