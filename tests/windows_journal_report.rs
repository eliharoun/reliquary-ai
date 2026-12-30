//! Fixed evidence markers for the Windows-only disposable journal test.
pub fn observation(unsupported: bool) {
    let status = if unsupported {
        "unsupported"
    } else {
        "accepted"
    };
    println!("RLQ_JOURNAL_FLUSH={status}");
}
