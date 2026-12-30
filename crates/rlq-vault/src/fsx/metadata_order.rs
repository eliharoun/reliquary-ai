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
