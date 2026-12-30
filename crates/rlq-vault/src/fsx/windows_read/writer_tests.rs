//! Windows-only primitive checks with disposable, non-secret bytes. They
//! provide no ACL, promotion, directory durability or production write grant.
use super::*;
use std::{
    fs::{self, TryLockError},
    io::{Seek, Write},
    process::{Command, Stdio},
};

fn fixture(run: impl FnOnce(&Path, Directory) -> Result<()>) -> Result<()> {
    let path = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&path)?;
    let result = run(&path, test_root(&path)?);
    fs::remove_dir_all(path)?;
    result
}

fn exclusive(parent: &Directory, name: &str) -> Result<File> {
    if !paths::component(name) {
        return Err(BAD);
    }
    parent.check_chain()?;
    let file = fs_at::OpenOptions::default()
        .read(true)
        .write(fs_at::OpenOptionsWriteMode::Write)
        .follow(false)
        .create_new(true)
        .open_at(&parent.file, name)?;
    recheck(parent, name, &file)?;
    Ok(file)
}

fn recheck(parent: &Directory, name: &str, file: &File) -> Result<()> {
    let before = Stamp::read(file)?;
    if Stamp::read(&parent.read(name)?)? != before || Stamp::read(file)? != before {
        return Err(BAD);
    }
    Ok(())
}

fn readback(file: &mut File, bytes: &[u8]) -> Result<()> {
    let before = Stamp::read(file)?;
    assert_eq!(before.len, bytes.len() as u64);
    file.rewind()?;
    let mut actual = vec![0; bytes.len()];
    file.read_exact(&mut actual)?;
    assert_eq!(actual, bytes);
    assert_eq!(file.read(&mut [0])?, 0);
    assert!(Stamp::read(file)? == before);
    Ok(())
}

#[test]
fn windows_exclusive_sibling_sync_and_replacement() -> Result<()> {
    fixture(|path, dir| {
        let name = crate::fsx::temporary()?;
        let data = [0xa5; 8193];
        let mut sibling = exclusive(&dir, &name)?;
        sibling.write_all(&data)?;
        sibling.flush()?;
        sibling.sync_all()?;
        assert_eq!(
            exclusive(&dir, &name).err(),
            Some(Failure::io(io::ErrorKind::AlreadyExists))
        );
        readback(&mut sibling, &data)?;
        readback(&mut dir.read(&name)?, &data)?;
        recheck(&dir, &name, &sibling)?;

        // Simulate concurrent replacement, never use this path-based
        // operation as the production promotion primitive.
        fs::rename(path.join(&name), path.join("held"))?;
        let mut replacement = exclusive(&dir, &name)?;
        replacement.write_all(&data)?;
        replacement.sync_all()?;
        readback(&mut replacement, &data)?;
        assert_ne!(Stamp::read(&sibling)?.id, Stamp::read(&replacement)?.id);
        assert_eq!(recheck(&dir, &name, &sibling), Err(BAD));
        recheck(&dir, "held", &sibling)?;
        recheck(&dir, &name, &replacement)?;
        Ok(())
    })
}

const BUSY: i32 = 41;
const ACQUIRED: i32 = 42;

#[test]
#[ignore = "invoked only by windows_lock_lifetime"]
fn contender() -> Result<()> {
    let Ok(expected) = std::env::var("RLQ_TEST_LOCK_ID") else {
        return Ok(());
    };
    let dir = test_root(Path::new("."))?;
    let file = dir.read("lock")?;
    let Id(volume, index) = Stamp::read(&file)?.id;
    assert_eq!(expected, format!("{volume}:{index}"));
    match file.try_lock() {
        Err(TryLockError::WouldBlock) => std::process::exit(BUSY),
        Err(TryLockError::Error(e)) => Err(e.into()),
        // Deliberately exit without Rust cleanup. The parent must be able
        // to lock this same identity again after the OS closes the handle.
        Ok(()) => std::process::exit(ACQUIRED),
    }
}

#[test]
fn windows_lock_lifetime() -> Result<()> {
    fixture(|path, dir| {
        let mut lock = exclusive(&dir, "lock")?;
        lock.write_all(b"stale fixture")?;
        lock.sync_all()?;
        let Id(volume, index) = Stamp::read(&lock)?.id;
        let contend = || -> Result<Option<i32>> {
            use std::time::{Duration, Instant};
            let mut child = Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "fsx::windows_read::writer_tests::contender",
                ])
                .current_dir(path)
                .env("RLQ_TEST_LOCK_ID", format!("{volume}:{index}"))
                .stdin(Stdio::null())
                .spawn()?;
            let start = Instant::now();
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok(status.code());
                }
                if start.elapsed() >= Duration::from_secs(15) {
                    let _ = child.kill();
                    child.wait()?;
                    return Err(Failure::io(io::ErrorKind::TimedOut));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let acquire = || lock.try_lock().map_err(|_| BAD);
        acquire()?;
        assert_eq!(contend()?, Some(BUSY));
        recheck(&dir, "lock", &lock)?;
        lock.unlock()?;
        assert_eq!(contend()?, Some(ACQUIRED));
        acquire()?;
        assert_eq!(contend()?, Some(BUSY));

        // Holding the old file lock alone cannot prove name continuity.
        fs::rename(path.join("lock"), path.join("held"))?;
        let _replacement = exclusive(&dir, "lock")?;
        assert_eq!(recheck(&dir, "lock", &lock), Err(BAD));
        recheck(&dir, "held", &lock)?;
        Ok(())
    })
}

#[test]
fn windows_metadata_writes_remain_unavailable() -> Result<()> {
    fixture(|_, dir| {
        use crate::fsx::{Record, create, replace};
        let denied = Err(Failure::io(io::ErrorKind::Unsupported));
        assert_eq!(create(&dir.file, Record::State, b"inert"), denied);
        assert_eq!(replace(&dir.file, Record::State, b"inert"), denied);
        assert!(dir.entries()?.is_empty());
        Ok(())
    })
}

mod rollback;
