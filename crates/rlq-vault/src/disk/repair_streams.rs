//! New seals and reconstructed ones use the same private sequential sinks.
use super::*;
use crate::fsx::RepairOutput;
use rlq_repair::{Hash, Layout};

#[test]
fn reject_changed_repair_output_before_copying_an_index() -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let temp = std::env::temp_dir().canonicalize()?;
    let leaf = Uuid::now_v7().to_string();
    let root = Directory::absolute(&temp)?.mkdir(&leaf)?;
    let layout = Layout::new(&[1]).map_err(|_| BAD)?;
    for change in ["mode", "guard", "hash", "short"] {
        let dir = root.mkdir(change)?;
        let valid = std::cell::Cell::new(true);
        let outcome = write_repair(
            &dir,
            layout,
            &|| ensure(valid.get()),
            "test",
            |parity, index| {
                parity.write_all(&vec![0; layout.recovery_bytes() as usize])?;
                let data = vec![1; layout.index_bytes() as usize];
                if change != "short" {
                    index.write_all(&data)?;
                }
                if change == "mode" {
                    dir.read("recovery.bin")?
                        .set_permissions(std::fs::Permissions::from_mode(0o644))?;
                }
                valid.set(change != "guard");
                let hash = if change == "hash" {
                    [0; 32]
                } else {
                    Sha256::digest(&data).into()
                };
                Ok(((), hash))
            },
        );
        assert!(outcome.is_err(), "{change}");
        if change != "hash" {
            assert!(maybe(dir.read("index.copy.bin"))?.is_none());
        }
    }
    std::fs::remove_dir_all(temp.join(leaf))?;
    Ok(())
}

pub(super) fn write_repair<T>(
    repair: &Directory,
    layout: Layout,
    verify: &dyn Fn() -> Result<()>,
    #[cfg(test)] action: &str,
    encode: impl FnOnce(&mut RepairOutput<'_>, &mut RepairOutput<'_>) -> Result<(T, Hash)>,
) -> Result<T> {
    verify()?;
    let (unit, free) = repair.available()?;
    crate::fsx::space(
        [
            layout.recovery_bytes(),
            layout.index_bytes(),
            layout.index_bytes(),
            layout.index_bytes(),
        ],
        unit,
        free,
        false,
    )
    .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
    let remaining = std::cell::Cell::new(layout.payload_bytes());
    let mut recovery =
        repair.repair_output("recovery.bin", layout.recovery_bytes(), &remaining, verify)?;
    let mut index = repair.repair_output("index.bin", layout.index_bytes(), &remaining, verify)?;
    let (result, expected) = encode(&mut recovery, &mut index)?;
    verify()?;
    recovery.finish()?;
    #[cfg(test)]
    publish::crash(action, "recovery");
    index.finish()?;
    #[cfg(test)]
    publish::crash(action, "index");
    let mut duplicate =
        repair.repair_output("index.copy.bin", layout.index_bytes(), &remaining, verify)?;
    let mut original = repair.read("index.bin")?;
    let stamp = Stamp::read(&original)?;
    ensure(stamp.len == layout.index_bytes())?;
    ensure(io::copy(&mut original, &mut duplicate)? == stamp.len)?;
    repair.same("index.bin", &original)?;
    ensure(Stamp::read(&original)? == stamp && remaining.get() == 0)?;
    duplicate.finish()?;
    ensure(sha(repair.read("index.copy.bin")?)? == expected)?;
    verify()?;
    Ok(result)
}
