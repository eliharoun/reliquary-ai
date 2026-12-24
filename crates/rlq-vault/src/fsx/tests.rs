use super::*;
#[cfg(unix)]
use std::fs;

#[test]
fn r11_errors_discard_private_details() {
    let err = Failure::from(io::Error::other("secret-sentinel"));
    assert!(!format!("{err:?} {err}").contains("sentinel"));
}

#[cfg(unix)]
#[test]
fn r02_private_sibling_sync_order_no_overwrite() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
    let root = std::env::temp_dir().join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = File::open(&root)?;
    let mut steps = Vec::new();
    install(&dir, Record::Checkpoint, b"one", false, |s| steps.push(s))?;
    assert_eq!(
        steps,
        [
            Step::Created,
            Step::Written,
            Step::Flushed,
            Step::Synced,
            Step::Renamed,
            Step::ParentSynced
        ]
    );
    let path = root.join("checkpoint.json");
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
    assert!(create(&dir, Record::Checkpoint, b"two").is_err());
    assert_eq!(fs::read(&path)?, b"one");
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    replace(&dir, Record::Checkpoint, b"two")?;
    assert_eq!(fs::read(&path)?, b"two");
    symlink("checkpoint.json", root.join("state.json"))?;
    assert!(replace(&dir, Record::State, b"three").is_err());
    assert_eq!(fs::read(path)?, b"two");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn random_single_component_names() -> Result<(), Failure> {
    let a = temporary()?;
    assert_ne!(a, temporary()?);
    assert_eq!(std::path::Path::new(&a).components().count(), 1);
    Ok(())
}
