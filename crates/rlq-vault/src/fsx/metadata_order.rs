//! A destination review cannot reserve a name. Create still requires an
//! atomic no-replace operation. Replacement requires an exclusive writer.
pub(super) fn publish<T, E, O>(
    mut review: impl FnMut() -> Result<(), E>,
    authorize: impl FnOnce() -> Result<(), E>,
    commit: impl FnOnce() -> Result<T, E>,
    readback: impl FnOnce(T) -> Result<O, E>,
) -> Result<O, E> {
    review()?;
    authorize()?;
    review()?;
    let result = commit()?;
    readback(result)
}

#[test]
fn publication_requires_stable_review_and_readback() {
    use std::cell::RefCell;
    for fail in 0..=5 {
        let trace = RefCell::new(Vec::new());
        let step = |label| {
            let mut log = trace.borrow_mut();
            log.push(label);
            if log.len() == fail {
                Err(label)
            } else {
                Ok(())
            }
        };
        let order = ["review", "approve", "review", "rename", "readback"];
        let result = publish(
            || step("review"),
            || step("approve"),
            || step("rename").map(|()| 42),
            |token| {
                assert_eq!(token, 42);
                step("readback")
            },
        );
        let end = if fail == 0 { order.len() } else { fail };
        assert_eq!(
            trace.borrow().as_slice(),
            order.get(..end).unwrap_or_default()
        );
        assert_eq!(
            result.err(),
            fail.checked_sub(1).and_then(|i| order.get(i)).copied()
        );
    }
}

/// The rename already happened. Still attempt the required parent sync
/// if the first observation fails, and never lose that earlier failure.
pub(super) fn sync_checked<E>(
    mut check: impl FnMut() -> Result<(), E>,
    sync: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let before = check();
    let flushed = sync();
    before.and(flushed)?;
    check()
}

#[test]
fn sync_requires_both_observations() {
    use std::cell::Cell;
    for mask in 0..8 {
        let calls = Cell::new(0);
        let step = |n| {
            assert_eq!(calls.get(), n);
            calls.set(n + 1);
            if mask & (1 << n) != 0 { Err(n) } else { Ok(()) }
        };
        let actual = sync_checked(|| step(calls.get()), || step(1));
        assert_eq!(actual.err(), (0..3).find(|n| mask & (1 << n) != 0));
        assert_eq!(calls.get(), if mask & 3 == 0 { 3 } else { 2 });
    }
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Restart {
    Staged,
    Published,
    Uncertain,
}

/// The arguments represent independent, complete observations including
/// file identities and bytes. A failed inspection must never become None.
#[cfg(test)]
pub(super) fn restart<T: Eq>(
    new: &T,
    old: Option<&T>,
    pending: Option<&T>,
    current: Option<&T>,
) -> Restart {
    if old == Some(new) {
        Restart::Uncertain
    } else if pending == Some(new) && current == old {
        Restart::Staged
    } else if pending.is_none() && current == Some(new) {
        Restart::Published
    } else {
        Restart::Uncertain
    }
}

#[test]
fn restart_requires_exact_records() {
    let new = (1, b"new");
    let old = (2, b"old");
    let options = [
        None,
        Some(&new),
        Some(&old),
        Some(&(3, b"new")),
        Some(&(1, b"bad")),
        Some(&(2, b"bad")),
    ];
    for prior in [None, Some(&old), Some(&new)] {
        for pending in options {
            for current in options {
                let expected = match (prior, pending, current) {
                    (Some((1, _)), _, _) => Restart::Uncertain,
                    (_, None, Some((1, b"new"))) => Restart::Published,
                    (None, Some((1, b"new")), None)
                    | (Some((2, _)), Some((1, b"new")), Some((2, b"old"))) => Restart::Staged,
                    _ => Restart::Uncertain,
                };
                assert_eq!(restart(&new, prior, pending, current), expected);
            }
        }
    }
}
