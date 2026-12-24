#![cfg(feature = "https")]
#![forbid(unsafe_code)]
use rlq_source::{Error, RangeSource, Result, hub::Hub};
use std::io::Read;
#[test]
#[ignore = "owner-authorised public contract check, no weights"]
fn anonymous_pinned_license() -> Result<()> {
    let mut hub = Hub::new(false)?;
    let snap = hub.resolve(
        "Qwen/Qwen3-0.6B",
        "c1899de289a04d12100db370d81485cdf75e47ca",
    )?;
    assert_eq!(snap.licence.as_deref(), Some("apache-2.0"));
    let licence = snap
        .files
        .iter()
        .find(|f| f.path == "LICENSE")
        .ok_or(Error::Invalid)?;
    assert_eq!(licence.size, 11343);
    let mut r = hub.open(licence, 0..licence.size)?;
    let mut content = vec![];
    r.body
        .by_ref()
        .take(licence.size + 1)
        .read_to_end(&mut content)
        .map_err(|_| Error::Interrupted)?;
    assert_eq!(content.len() as u64, licence.size);
    assert!(std::str::from_utf8(&content).is_ok_and(|s| s.contains("Apache License")));
    Ok(())
}
