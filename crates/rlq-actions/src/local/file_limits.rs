//! Apply per-file constraints independently of the aggregate free space.
//! These checks never expand the set of writable filesystems.
use super::*;

pub(super) fn files(fat: bool, lengths: impl IntoIterator<Item = u64>) -> Result<()> {
    if fat && lengths.into_iter().any(|n| n >= 1 << 32) {
        return Err(Fault::FatLimit);
    }
    Ok(())
}
pub(super) fn archive(fat: bool, sizes: &[u64]) -> Result<()> {
    if fat {
        files(true, sizes.iter().copied())?;
        let (parity, indexes) = disk::protection(sizes)?;
        files(true, [parity, indexes / 2])?;
    }
    Ok(())
}
pub(super) fn manifest(fat: bool, m: &Manifest) -> Result<()> {
    if !fat {
        return Ok(());
    }
    for row in m
        .data
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or(Fault::Damage)?
    {
        files(
            true,
            [row.get("size")
                .and_then(|v| v.as_u64())
                .ok_or(Fault::Damage)?],
        )?;
    }
    files(true, [m.layout.recovery_bytes(), m.layout.index_bytes()])
}
#[cfg(feature = "https")]
pub(super) fn remote(root: &Directory, details: &RemotePlan) -> Result<()> {
    if details.reuse.is_some() {
        return Ok(());
    }
    files(
        root.fat_file_limit()?,
        details
            .selected
            .iter()
            .map(|f| f.size)
            .chain([details.recovery_bytes, details.index_bytes / 2]),
    )
}

#[test]
fn individual_files_and_protection_have_separate_limits() -> Result<()> {
    let bound = 1u64 << 32;
    archive(true, &[bound - 1, bound - 1])?;
    archive(false, &[bound])?;
    assert_eq!(archive(true, &[bound]), Err(Fault::FatLimit));
    assert_eq!(archive(true, &[bound - 1; 20]), Err(Fault::FatLimit));
    assert_eq!(files(true, [1, bound, 1]), Err(Fault::FatLimit));
    assert_eq!(Fault::FatLimit.status(), (8, "NOT_ENOUGH_SPACE"));
    Ok(())
}
