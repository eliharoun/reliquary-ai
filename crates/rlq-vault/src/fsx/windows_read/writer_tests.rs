//! Windows-only primitive checks with disposable, non-secret bytes. They
//! provide no production write grant, promotion or directory durability.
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
                .stdout(Stdio::null())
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

fn not_vacant(parent: &Directory, name: &str) {
    // Neither call may open the alternate spelling or report a vacant slot.
    for error in [parent.read(name).err(), parent.child(name).err()] {
        assert!(error.is_some_and(|e| e.0 != io::ErrorKind::NotFound));
    }
}

#[test]
fn windows_absence_requires_an_unresolved_name() -> Result<()> {
    fixture(|path, dir| {
        let absent = Some(Failure::io(io::ErrorKind::NotFound));
        fs::write(path.join("Sample.bin"), b"fixture")?;
        fs::create_dir(path.join("Collection"))?;
        assert_eq!(dir.read("missing").err(), absent);
        assert_eq!(dir.child("missing").err(), absent);
        assert!(!dir.present("missing")?);
        fs::write(path.join("missing"), b"other")?;
        assert!(dir.present("missing")?);
        assert!(exclusive(&dir, "missing").is_err());
        readback(&mut dir.read("missing")?, b"other")?;
        for alias in [
            "sample.BIN",
            "COLLECTION",
            "Ｓample.bin",
            "Collection.",
            "Sample.bin:extra",
        ] {
            not_vacant(&dir, alias);
        }
        for error in [dir.child("Sample.bin").err(), dir.read("Collection").err()] {
            assert!(error.is_some_and(|e| e.0 != io::ErrorKind::NotFound));
        }
        readback(&mut dir.read("Sample.bin")?, b"fixture")?;
        assert!(dir.child("Collection")?.entries()?.is_empty());
        Ok(())
    })
}

#[test]
fn windows_resolvable_dos_aliases_are_not_absent() -> Result<()> {
    use std::os::windows::process::CommandExt;
    fixture(|path, dir| {
        let document = "ReliquaryDocument.txt";
        let folder = "ReliquaryDirectory";
        fs::write(path.join(document), b"fixture")?;
        fs::create_dir(path.join(folder))?;

        // Query actual 8.3 spellings without changing the volume's short-name
        // policy. Only fixed ASCII names enter cmd. The disposable path travels
        // through the working directory, never through the command string.
        let root = std::env::var_os("SystemRoot").ok_or(BAD)?;
        let shell = Path::new(&root).join("System32").join("cmd.exe");
        assert!(shell.is_absolute());
        let output = Command::new(shell)
            .env_clear()
            .env("SystemRoot", root)
            .current_dir(path)
            .args(["/d", "/e:on", "/v:off", "/q", "/c"])
            .raw_arg("for %I in (ReliquaryDocument.txt ReliquaryDirectory) do @echo %~snxI")
            .output()?;
        assert!(output.status.success());
        let text = std::str::from_utf8(&output.stdout).map_err(|_| BAD)?;
        let mut names = text.lines();
        for (name, directory) in [(document, false), (folder, true)] {
            let short = names.next().ok_or(BAD)?.trim();
            assert!(paths::component(short));
            if short.eq_ignore_ascii_case(name) {
                // No short name assigned on this volume.
                continue;
            }
            // A genuine short alias does not appear as a separate long entry
            // but resolves to the same object through a relative native open.
            assert!(!Directory::exact(&dir.file, short)?);
            let direct = |leaf| {
                fs_at::OpenOptions::default()
                    .read(true)
                    .follow(false)
                    .open_at(&dir.file, leaf)
            };
            assert_eq!(
                info(&direct(name)?, directory)?.0,
                info(&direct(short)?, directory)?.0
            );
            assert!(dir.present(short).is_err());
            not_vacant(&dir, short);
        }
        assert!(names.next().is_none());
        readback(&mut dir.read(document)?, b"fixture")?;
        assert!(dir.child(folder)?.entries()?.is_empty());
        Ok(())
    })
}

mod private;
mod profile;

fn private_access(handle: &File, scope: crate::fsx::windows_acl::Scope) -> Result<()> {
    use windows_permissions::{
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
        utilities::current_process_sid,
        wrappers::{
            ConvertSecurityDescriptorToStringSecurityDescriptor, ConvertSidToStringSid,
            GetSecurityInfo,
        },
    };
    let user = current_process_sid()?;
    let sid = ConvertSidToStringSid(&user)?
        .into_string()
        .map_err(|_| BAD)?;
    let selection = Security::Owner | Security::Dacl;
    let descriptor = GetSecurityInfo(handle, SE_FILE_OBJECT, selection)?;
    // Inspect the entire owner and DACL. Never dereference a DACL obtained
    // from disk, including a descriptor with a present but NULL DACL.
    let rendered = ConvertSecurityDescriptorToStringSecurityDescriptor(&descriptor, selection)?
        .into_string()
        .map_err(|_| BAD)?;
    if !crate::fsx::windows_acl::matches_owner(&sid, &rendered, scope) {
        return Err(Failure::io(io::ErrorKind::PermissionDenied));
    }
    Ok(())
}

fn private_parent(parent: &File) -> Result<()> {
    info(parent, true)?;
    private_access(parent, crate::fsx::windows_acl::Scope::Parent)
}

fn private_file(file: &File) -> Result<()> {
    info(file, false)?;
    private_access(file, crate::fsx::windows_acl::Scope::File)
}

fn private_create(parent: &Directory, name: &str) -> Result<File> {
    parent.check_chain()?;
    private_parent(&parent.file)?;
    let file = exclusive(parent, name)?;
    private_file(&file)?;
    private_parent(&parent.file)?;
    recheck(parent, name, &file)?;
    if Stamp::read(&file)?.len != 0 {
        return Err(BAD);
    }
    Ok(file)
}
