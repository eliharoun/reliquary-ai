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

/// After a restart the move is already visible, but either parent sync
/// may be missing. Do not request a second rename or assume that opening
/// the destination proved durability. Revalidate across each blocking call.
pub(super) fn recover<E>(
    mut verify: impl FnMut() -> Result<(), E>,
    sync_destination: impl FnOnce() -> Result<(), E>,
    sync_source: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    verify()?;
    sync_destination()?;
    verify()?;
    sync_source()?;
    verify()
}

#[test]
fn recovery_never_repeats_rename_or_skips_a_check() {
    use std::cell::RefCell;
    let order = ["verify", "destination", "verify", "source", "verify"];
    for stop in 0..=order.len() {
        let visits = RefCell::new(Vec::new());
        let step = |name| {
            let mut trace = visits.borrow_mut();
            let index = trace.len();
            trace.push(name);
            if index == stop { Err(index) } else { Ok(()) }
        };
        let result = recover(|| step("verify"), || step("destination"), || step("source"));
        assert_eq!(
            result,
            if stop < order.len() {
                Err(stop)
            } else {
                Ok(())
            }
        );
        assert!(
            visits
                .into_inner()
                .into_iter()
                .eq(order.into_iter().take(stop + 1))
        );
    }
}
