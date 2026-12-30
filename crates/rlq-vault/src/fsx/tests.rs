use super::*;
#[cfg(unix)]
use std::fs;

#[cfg(unix)]
#[test]
fn adoption_requires_authority_at_pin_publication() -> Result<(), Failure> {
    let base = std::env::temp_dir().canonicalize()?;
    let name = uuid::Uuid::now_v7().to_string();
    let local = Directory::absolute(&base)?.mkdir(&name)?;
    let pin = crate::records::Pin {
        vault: uuid::Uuid::now_v7(),
        model: uuid::Uuid::now_v7(),
        fingerprint: "a".repeat(64),
        record: "b".repeat(64),
        content: "c".repeat(64),
    };
    let mut invoked = false;
    let result = local.remember_new_guarded(&pin, || {
        invoked = true;
        assert!(local.pin(pin.vault, pin.model)?.is_none());
        Err(Failure::io(io::ErrorKind::Interrupted))
    });
    assert!(invoked && result.is_err());
    assert!(local.entries()?.is_empty());
    local.remember_new_guarded(&pin, || Ok(()))?;
    assert!(local.remember_new_guarded(&pin, || Ok(())).is_err());
    assert_eq!(local.pin(pin.vault, pin.model)?, Some(pin));
    fs::remove_dir_all(base.join(name))?;
    Ok(())
}

#[test]
fn r11_errors_discard_private_details() {
    let err = Failure::from(io::Error::other("secret-sentinel"));
    assert!(!format!("{err:?} {err}").contains("sentinel"));
}

#[cfg(windows)]
#[test]
fn windows_disk_errors_survive_inspection_and_repair() {
    use crate::inspect;
    use windows_sys::Win32::Foundation::*;
    for (code, issue) in [
        (ERROR_CRC, StorageIssue::DeviceIo),
        (ERROR_IO_DEVICE, StorageIssue::DeviceIo),
        (ERROR_READ_FAULT, StorageIssue::DeviceIo),
        (ERROR_WRITE_FAULT, StorageIssue::DeviceIo),
        (ERROR_SECTOR_NOT_FOUND, StorageIssue::DeviceIo),
        (ERROR_NOT_READY, StorageIssue::DeviceUnavailable),
        (ERROR_DEVICE_NOT_CONNECTED, StorageIssue::DeviceUnavailable),
        (ERROR_NO_MEDIA_IN_DRIVE, StorageIssue::DeviceUnavailable),
        (ERROR_INVALID_DRIVE, StorageIssue::DeviceUnavailable),
        (ERROR_MEDIA_CHANGED, StorageIssue::DeviceUnavailable),
        (ERROR_WRITE_PROTECT, StorageIssue::ReadOnly),
        (ERROR_ACCESS_DENIED, StorageIssue::Permission),
    ] {
        let native = || io::Error::from_raw_os_error(code as i32);
        let original = Failure::from(native());
        assert_eq!(original.storage_issue(), Some(issue));
        for err in [
            inspect::decoder_error(inspect::Error::from(original)),
            rlq_repair::Error::from(native()),
        ] {
            let recovered = Failure::from(inspect::Error::from(err));
            assert_eq!(recovered.storage_issue(), Some(issue));
            assert!(!matches!(
                recovered.0,
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ));
        }
    }
    let missing = Failure::from(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND as i32));
    assert_eq!(missing.0, io::ErrorKind::NotFound);
    assert_eq!(missing.storage_issue(), None);
    assert_eq!(missing.2, None);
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
    assert_eq!(fs::read(&path)?, b"two");
    let mut bytes = vec![42; 16385];
    if let Some(end) = bytes.last_mut() {
        *end = 13;
    }
    replace(&dir, Record::Checkpoint, &bytes)?;
    assert_eq!(fs::read(&path)?, bytes);
    replace(&dir, Record::Checkpoint, b"")?;
    assert!(fs::read(&path)?.is_empty());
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

#[cfg(unix)]
#[test]
fn c02_c03_c04() -> Result<(), Box<dyn std::error::Error>> {
    use std::{os::unix::fs::DirBuilderExt, process::Command};
    if let Some(root) = std::env::var_os("RLQ_TEST_PART_DIRECTORY") {
        let dir = Directory::trusted(File::open(root)?)?;
        dir.part()?.commit(4, b"last", b"eight")?;
        panic!("missed checkpoint boundary");
    }
    for step in ["written", "synced", "checkpoint"] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = Directory::trusted(File::open(&root)?)?;
        dir.part()?.commit(0, b"head", b"four")?;
        let status = Command::new(std::env::current_exe()?)
            .args(["--exact", "fsx::tests::c02_c03_c04"])
            .env("RLQ_TEST_PART_DIRECTORY", &root)
            .env("RLQ_TEST_PART_CRASH", step)
            .status()?;
        assert_eq!(status.code(), Some(78));
        for round in 0..2 {
            let mut part = dir.part()?;
            let mut data = [0; 4];
            part.read(0, &mut data)?;
            assert_eq!(&data, b"head");
            if round == 0 && step != "checkpoint" {
                assert_eq!(part.sidecar()?.as_deref(), Some(b"four".as_slice()));
                part.commit(4, b"last", b"eight")?;
            }
            assert_eq!(part.sidecar()?.as_deref(), Some(b"eight".as_slice()));
            part.read(4, &mut data)?;
            assert_eq!(&data, b"last");
        }
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn worker_claim_replacement_never_transfers_a_lease() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    for before_launch in [false, true] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = Directory::trusted(File::open(&root)?)?;
        let id = uuid::Uuid::now_v7();
        dir.agent_put(id, AgentRecord::Request, b"request")?;
        dir.agent_put(id, AgentRecord::Claimed, b"claim")?;
        let proof = dir.launch_proof(id)?;
        let lease = if before_launch {
            None
        } else {
            Some(dir.worker_lease(id, proof)?)
        };
        let name = root.join(format!("agent-{id}.claimed"));
        fs::rename(&name, root.join("old"))?;
        fs::copy(root.join("old"), &name)?;
        assert_eq!(dir.agent_read(id, AgentRecord::Claimed)?, b"claim");
        let refused = if let Some(active) = &lease {
            active.verify(&dir).is_err()
                && dir.worker_running(id).is_err()
                && dir.worker_started(id).is_err()
        } else {
            dir.worker_lease(id, proof).is_err()
        };
        drop(lease);
        fs::remove_dir_all(root)?;
        assert!(refused, "before launch: {before_launch}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn one_worker_per_claim_and_one_commit_decision() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::trusted(File::open(&root)?)?;
    let id = uuid::Uuid::now_v7();
    let other = uuid::Uuid::now_v7();
    dir.agent_put(id, AgentRecord::Request, b"request")?;
    for key in [id, other] {
        dir.agent_put(key, AgentRecord::Claimed, b"claim")?;
    }
    let proof = dir.launch_proof(id)?;
    assert!(dir.worker_lease(other, proof).is_err());
    assert!(dir.worker_lease(id, [0; 64]).is_err());
    let lease = dir.worker_lease(id, proof)?;
    assert!(dir.worker_running(id)?);
    assert!(dir.worker_lease(id, proof).is_err());
    drop(lease);
    assert!(!dir.worker_running(id)?);
    assert!(dir.worker_lease(id, proof).is_err());
    let race = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let decide = |bytes: &[u8]| {
            race.wait();
            dir.agent_put(id, AgentRecord::Decision, bytes).is_ok()
        };
        let a = scope.spawn(move || decide(b"cancelled"));
        let b = decide(b"applying");
        assert!(a.join().is_ok_and(|x| x != b));
    });
    assert!(matches!(
        dir.agent_read(id, AgentRecord::Decision)?.as_slice(),
        b"cancelled" | b"applying"
    ));
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn launch_probe_preserves_other_objects() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::{fs::DirBuilderExt, net::UnixListener};
    let root = std::path::Path::new("/tmp")
        .canonicalize()?
        .join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let expected = Directory::absolute(&root)?.identity();
    let path = root.join(ProbeSocket::NAME);
    drop(ProbeSocket::bind(&root, expected)?);
    assert!(!path.try_exists()?);
    let guard = ProbeSocket::bind(&root, expected)?;
    fs::rename(&path, root.join("old"))?;
    let _other = UnixListener::bind(&path)?;
    assert!(guard.finish().is_err());
    assert!(path.try_exists()?);
    fs::remove_file(root.join("old"))?;
    assert!(ProbeSocket::bind(&root, expected).is_err());
    fs::remove_file(&path)?;
    let guard = ProbeSocket::bind(&root, expected)?;
    fs::remove_file(&path)?;
    fs::write(&path, b"keep")?;
    assert!(guard.finish().is_err());
    assert_eq!(fs::read(&path)?, b"keep");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn engine_socket_cleanup_requires_original_directory_and_endpoint()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::{
        fs::{DirBuilderExt, symlink},
        net::UnixListener,
    };
    let root = std::path::Path::new("/tmp")
        .canonicalize()?
        .join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    let path = root.join("engine.sock");
    let _listener = UnixListener::bind(&path)?;
    let stamp = dir.engine_socket()?.ok_or("missing socket")?;
    let other = dir.mkdir("other")?;
    assert!(other.remove_engine_socket(stamp).is_err());
    fs::rename(&path, root.join("original"))?;
    symlink("original", &path)?;
    assert!(dir.remove_engine_socket(stamp).is_err());
    assert!(path.is_symlink());
    fs::remove_file(&path)?;
    fs::write(&path, b"keep")?;
    assert!(dir.remove_engine_socket(stamp).is_err());
    assert_eq!(fs::read(&path)?, b"keep");
    fs::remove_file(&path)?;
    dir.remove_engine_socket(stamp)?;
    let _new = UnixListener::bind(&path)?;
    let current = dir.engine_socket()?.ok_or("missing new socket")?;
    assert!(dir.remove_engine_socket(stamp).is_err());
    dir.remove_engine_socket(current)?;
    dir.remove_engine_socket(current)?;
    assert!(!path.try_exists()?);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn write_control_is_disposable_and_refuses_substitution() -> Result<(), Box<dyn std::error::Error>>
{
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let root = std::path::Path::new("/tmp")
        .canonicalize()?
        .join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    assert!(dir.write_control_denied().is_err());
    let mut key = dir.engine_file(&"a".repeat(64))?;
    assert!(dir.read_control_denied().is_err());
    let mut read = dir.read_control()?;
    assert!(!dir.read_control_denied()?);
    assert_eq!(read.read(&dir)?.as_ref(), &[b'0'; 64]);
    let read_path = root.join(read.name());
    fs::rename(&read_path, root.join("original"))?;
    symlink(root.join("original"), &read_path)?;
    assert!(dir.read_control_denied().is_err());
    assert!(read.remove().is_err());
    drop(read);
    fs::remove_file(read_path)?;
    fs::remove_file(root.join("original"))?;
    let mut probe = dir.write_control()?;
    assert!(!dir.write_control_denied()?);
    assert!(dir.write_control().is_err());
    let path = root.join(probe.name());
    let original = probe.identity()?;
    assert_ne!(original, key.identity()?);
    let held = root.join("saved");
    fs::rename(&path, &held)?;
    symlink(&held, &path)?;
    assert!(dir.write_control_denied().is_err());
    assert!(probe.remove().is_err());
    fs::remove_file(&path)?;
    fs::write(&path, [b'x'; 64])?;
    assert!(probe.identity().is_err());
    assert_ne!(
        std::os::unix::fs::MetadataExt::ino(&path.metadata()?),
        original.inode
    );
    assert!(dir.write_control_denied().is_err());
    assert!(probe.remove().is_err());
    drop(probe);
    assert_eq!(fs::read(&path)?, [b'x'; 64]);
    assert_eq!(fs::read(&held)?, [b'0'; 64]);
    fs::remove_file(path)?;
    fs::remove_file(held)?;
    let mut probe = dir.write_control()?;
    probe.remove()?;
    assert_eq!(key.read(&dir)?.as_ref(), &[b'a'; 64]);
    key.remove()?;
    fs::remove_dir(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn install_guarded_checks_synced_bytes_on_both_sides_of_authorization() -> Result<(), Failure> {
    use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt};
    for during_authorization in [false, true] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = File::open(&root)?;
        create(&dir, Record::State, b"original")?;
        let path = root.join("state.json");
        let original = fs::metadata(&path)?;
        let payload = vec![b'a'; 8193];
        let change = || -> Result<(), Failure> {
            let tmp = fs::read_dir(&root)?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|name| name.extension().is_some_and(|ext| ext == "tmp"))
                .ok_or(Failure::io(io::ErrorKind::NotFound))?;
            assert_eq!(fs::read(&tmp)?, payload);
            let file = fs::OpenOptions::new().write(true).open(&tmp)?;
            // Keep the inode and length, changing only the last readback chunk.
            file.write_all_at(b"b", 8192)?;
            assert_eq!(file.metadata()?.len(), payload.len() as u64);
            assert_ne!(fs::read(tmp)?, payload);
            Ok(())
        };
        let mut authorized = false;
        let mut synced = false;
        let result = install_guarded(
            &dir,
            "state.json",
            &payload,
            true,
            |step| {
                assert!(!matches!(step, Step::Renamed | Step::ParentSynced));
                if step == Step::Synced {
                    synced = true;
                    if !during_authorization {
                        assert!(change().is_ok());
                    }
                }
            },
            || {
                authorized = true;
                if during_authorization {
                    assert!(change().is_ok());
                }
                Ok(())
            },
        );
        assert!(synced);
        assert!(result.is_err());
        assert_eq!(fs::metadata(&path)?.ino(), original.ino());
        assert_eq!(fs::read(&path)?, b"original");
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::remove_dir_all(root)?;
        assert_eq!(authorized, during_authorization);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn install_guarded_refuses_stale_destination_before_authorization() -> Result<(), Failure> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    for (replace, preexisting) in [(false, true), (false, false), (true, true)] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = File::open(&root)?;
        let path = root.join("state.json");
        let moved = root.join("previous");
        let mut expected_inode = None;
        if preexisting {
            create(&dir, Record::State, b"original")?;
            expected_inode = Some(fs::metadata(&path)?.ino());
        }
        let mut authorized = false;
        let result = install_guarded(
            &dir,
            "state.json",
            b"publish",
            replace,
            |step| {
                if step == Step::Synced && (replace || !preexisting) {
                    if replace {
                        assert!(fs::rename(&path, &moved).is_ok());
                    }
                    assert!(create(&dir, Record::State, b"intervening").is_ok());
                    expected_inode = fs::metadata(&path).ok().map(|meta| meta.ino());
                }
            },
            || {
                authorized = true;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(Some(fs::metadata(&path)?.ino()), expected_inode);
        if replace || !preexisting {
            assert_eq!(fs::read(&path)?, b"intervening");
        } else {
            assert_eq!(fs::read(&path)?, b"original");
        }
        if replace {
            assert_eq!(fs::read(&moved)?, b"original");
        }
        assert_eq!(fs::read_dir(&root)?.count(), 1 + usize::from(replace));
        fs::remove_dir_all(root)?;
        assert!(!authorized, "replace={replace} preexisting={preexisting}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn install_guarded_refuses_reused_temp_name_after_rename() -> Result<(), Failure> {
    use std::{
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    };
    let root = std::env::temp_dir().join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = File::open(&root)?;
    let mut temp = None;
    let mut synced = false;
    let result = install_guarded(
        &dir,
        "state.json",
        b"published",
        false,
        |step| match step {
            Step::Synced => {
                temp = fs::read_dir(&root).ok().and_then(|mut entries| {
                    let path = entries.next()?.ok()?.path();
                    path.extension()
                        .is_some_and(|ext| ext == "tmp")
                        .then_some(path)
                });
            }
            Step::Renamed => {
                let Some(path) = &temp else {
                    panic!("missing temporary file")
                };
                let created = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(path)
                    .and_then(|mut file| file.write_all(b"unrelated"));
                assert!(created.is_ok());
            }
            Step::ParentSynced => synced = true,
            _ => (),
        },
        || Ok(()),
    );
    assert!(synced);
    assert_eq!(fs::read(root.join("state.json"))?, b"published");
    assert_eq!(
        fs::read(temp.ok_or(Failure::io(io::ErrorKind::NotFound))?)?,
        b"unrelated"
    );
    assert_eq!(fs::read_dir(&root)?.count(), 2);
    fs::remove_dir_all(root)?;
    assert!(result.is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn r02_metadata_refuses_stale_target_and_changed_sibling() -> Result<(), Box<dyn std::error::Error>>
{
    use std::os::unix::fs::DirBuilderExt;
    for attack in [
        "edit-temp",
        "swap-temp",
        "swap-target",
        "edit-target",
        "after-rename",
    ] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = File::open(&root)?;
        let path = root.join("state.json");
        create(&dir, Record::State, b"old")?;
        let alter = || -> Result<(), Failure> {
            let temp = fs::read_dir(&root)?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "tmp"))
                .ok_or(Failure::io(io::ErrorKind::NotFound))?;
            match attack {
                "edit-temp" => fs::write(temp, b"bad")?,
                "swap-temp" => {
                    fs::rename(&temp, root.join("moved"))?;
                    fs::write(temp, b"keep")?;
                }
                "swap-target" => {
                    fs::rename(&path, root.join("moved"))?;
                    fs::write(&path, b"keep")?;
                }
                "edit-target" => fs::write(&path, b"keep")?,
                _ => {}
            }
            Ok(())
        };
        let mut changed = false;
        let result = install_guarded(
            &dir,
            "state.json",
            b"new",
            true,
            |step| {
                if attack == "after-rename" && step == Step::Renamed {
                    changed = fs::write(&path, b"bad").is_ok();
                }
            },
            alter,
        );
        assert!(result.is_err(), "{attack}");
        match attack {
            "edit-temp" => assert_eq!(fs::read(&path)?, b"old"),
            "swap-temp" => {
                assert_eq!(fs::read(&path)?, b"old");
                assert_eq!(fs::read_dir(&root)?.count(), 3);
            }
            "after-rename" => {
                assert!(changed);
                assert_eq!(fs::read(&path)?, b"bad");
            }
            _ => assert_eq!(fs::read(&path)?, b"keep"),
        }
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn r02_metadata_privacy_at_each_boundary() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    for boundary in [
        Step::Created,
        Step::Synced,
        Step::Renamed,
        Step::ParentSynced,
    ] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = File::open(&root)?;
        let mut opened = None;
        let result = install(&dir, Record::State, b"private", false, |step| {
            if step == boundary {
                opened = fs::read_dir(&root)
                    .ok()
                    .and_then(|mut entries| entries.next()?.ok())
                    .and_then(|entry| File::open(entry.path()).ok())
                    .filter(|f| f.set_permissions(fs::Permissions::from_mode(0o644)).is_ok());
            }
        });
        let file = opened.ok_or(io::Error::from(io::ErrorKind::NotFound))?;
        assert!(result.is_err(), "{boundary:?}");
        if boundary == Step::Created {
            assert_eq!(file.metadata()?.len(), 0);
        }
        assert_eq!(
            root.join("state.json").exists(),
            matches!(boundary, Step::Renamed | Step::ParentSynced)
        );
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn usage_requires_the_reviewed_ledger_through_install() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let local = Directory::absolute(&root)?;
    let lock = local.lock(local.local_id(true)?)?;
    lock.save_usage(None, b"first", || Ok(()))?;
    assert!(lock.save_usage(None, b"other", || Ok(())).is_err());
    let stamp = Stamp::read(&local.read("usage.json")?)?;
    let calls = std::cell::Cell::new(0);
    let path = root.join("usage.json");
    let result = lock.save_usage(Some(stamp), b"stale", || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            fs::rename(&path, root.join("prior"))?;
            local.put_new("usage.json", b"newer")?;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&path)?, b"newer");
    assert_eq!(fs::read(root.join("prior"))?, b"first");
    assert!(lock.save_usage(Some(stamp), b"stale", || Ok(())).is_err());
    drop(lock);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
fn private_record_callback(change_at: usize) -> Result<(), Failure> {
    use std::{
        cell::Cell,
        os::unix::fs::{DirBuilderExt, FileExt, MetadataExt},
    };
    for name in ["usage.json", "drives.json"] {
        for replace in [false, true] {
            let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
            fs::DirBuilder::new().mode(0o700).create(&root)?;
            let local = Directory::absolute(&root)?;
            let writer = local.lock(local.local_id(true)?)?;
            let path = root.join(name);
            let expected = if replace {
                local.put_new(name, b"original")?;
                Some(Stamp::read(&local.read(name)?)?)
            } else {
                None
            };
            let calls = Cell::new(0);
            let changed = Cell::new(false);
            let profile = || -> Result<(), Failure> {
                calls.set(calls.get() + 1);
                if calls.get() == change_at {
                    if change_at == 2 {
                        // Even an identical owner record cannot replace the held lock.
                        let lock = root.join("lock");
                        let bytes = fs::read(&lock)?;
                        let prior = root.join("previous");
                        fs::rename(&lock, &prior)?;
                        local.put_new("lock", &bytes)?;
                        assert_ne!(fs::metadata(&prior)?.ino(), fs::metadata(&lock)?.ino());
                        assert!(writer.verify().is_err());
                    } else {
                        assert_eq!(fs::read(&path)?, b"updated");
                        let file = fs::OpenOptions::new().write(true).open(&path)?;
                        file.write_all_at(b"changed", 0)?;
                        file.sync_all()?;
                        assert_eq!(fs::read(&path)?, b"changed");
                    }
                    changed.set(true);
                }
                Ok(())
            };
            let result = if name == "usage.json" {
                writer.save_usage(expected, b"updated", profile)
            } else {
                writer.save_catalogue_checked(expected, b"updated", profile)
            };
            assert!(changed.get(), "{name} replace={replace}");
            assert_eq!(calls.get(), change_at);
            if change_at == 2 {
                if replace {
                    assert_eq!(fs::read(&path)?, b"original");
                    assert_eq!(Some(Stamp::read(&local.read(name)?)?), expected);
                } else {
                    assert!(!path.try_exists()?);
                }
            } else {
                assert_eq!(fs::read(&path)?, b"changed");
            }
            assert!(local.entries()?.iter().all(|(n, _)| !n.ends_with(".tmp")));
            drop(writer);
            fs::remove_dir_all(root)?;
            assert!(result.is_err(), "{name} replace={replace}");
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn private_record_rechecks_writer_after_publication_callback() -> Result<(), Failure> {
    private_record_callback(2)
}

#[cfg(unix)]
#[test]
fn private_record_rechecks_installed_bytes_after_final_callback() -> Result<(), Failure> {
    private_record_callback(3)
}

#[cfg(unix)]
#[test]
fn incoming_stops_when_private_mode_is_lost() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    let mut sink = dir.private_member("first.bin", 6)?;
    sink.append(0, b"one")?;
    let first = root.join("first.bin");
    fs::set_permissions(&first, fs::Permissions::from_mode(0o644))?;
    assert!(sink.append(3, b"two").is_err());
    assert_eq!(fs::read(first)?, b"one");
    let mut complete = dir.private_member("second.bin", 3)?;
    complete.append(0, b"end")?;
    fs::set_permissions(root.join("second.bin"), fs::Permissions::from_mode(0o700))?;
    assert!(complete.finish().is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn receipt_export_refuses_new_vault_marker() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let parent = Directory::absolute(&root)?;
    let dir = parent.mkdir("destination")?;
    let calls = std::cell::Cell::new(0);
    let result = dir.export_receipts("engine.json", b"receipts", || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            parent.mkdir(".reliquary")?;
        }
        Ok(())
    });
    let remaining = dir.entries()?.len();
    fs::remove_dir_all(root)?;
    assert_eq!(calls.get(), 2);
    assert!(result.is_err());
    assert_eq!(remaining, 0);
    Ok(())
}

#[cfg(unix)]
#[test]
fn receipt_export_rechecks_the_destination_before_rename() -> Result<(), Box<dyn std::error::Error>>
{
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let parent = Directory::absolute(&root)?;
    let dir = parent.mkdir("destination")?;
    let path = root.join("destination");
    let moved = root.join("moved");
    let calls = std::cell::Cell::new(0);
    let result = dir.export_receipts("engine.json", b"receipts", || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            fs::rename(&path, &moved)?;
            parent.mkdir("destination")?;
        }
        if Directory::absolute(&path)?.identity() != dir.identity() {
            return Err(Failure::io(io::ErrorKind::InvalidData));
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(calls.get(), 2);
    assert_eq!(fs::read_dir(path)?.count(), 0);
    assert_eq!(fs::read_dir(moved)?.count(), 0);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn cancelled_repair_preserves_only_substituted_siblings() -> Result<(), Box<dyn std::error::Error>>
{
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().canonicalize()?.join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    dir.put_new("sum", b"old")?;
    dir.put_new("source", b"new")?;
    let prior = Stamp::read(&dir.read("sum")?)?;
    for replace in [false, true] {
        let result = dir.swap_verified(
            "sum",
            dir.read("source")?,
            Some(prior),
            &crate::records::digest(b"new"),
            || {
                if replace {
                    let tmp = fs::read_dir(&root)?
                        .filter_map(Result::ok)
                        .map(|d| d.path())
                        .find(|p| p.extension().is_some_and(|e| e == "tmp"))
                        .ok_or(Failure::io(io::ErrorKind::NotFound))?;
                    fs::rename(&tmp, root.join("held"))?;
                    fs::write(tmp, b"unrelated")?;
                }
                Err(Failure::io(io::ErrorKind::Interrupted))
            },
        );
        assert!(matches!(
            result,
            Err(Failure(io::ErrorKind::Interrupted, ..))
        ));
        assert_eq!(fs::read(root.join("sum"))?, b"old");
        assert_eq!(fs::read_dir(&root)?.count(), if replace { 4 } else { 2 });
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn checkpoint_keeps_private_data_and_original_sidecar() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    for change in [
        "expose", "execute", "replace", "edit", "remove", "truncate", "inject",
    ] {
        let root = std::env::temp_dir().join(temporary()?);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let dir = Directory::trusted(File::open(&root)?)?;
        let mut part = dir.part()?;
        let data = root.join("data.part");
        let record = root.join("data.part.json");
        if change != "inject" {
            part.commit(0, b"head", b"first")?;
        }
        match change {
            "expose" => fs::set_permissions(&data, fs::Permissions::from_mode(0o644))?,
            "execute" => fs::set_permissions(&record, fs::Permissions::from_mode(0o700))?,
            "replace" => {
                fs::rename(&record, root.join("old"))?;
                fs::copy(root.join("old"), &record)?;
            }
            "edit" => fs::write(&record, b"changed")?,
            "remove" => fs::remove_file(&record)?,
            "truncate" => fs::write(&data, b"h")?,
            _ => dir.put_new("data.part.json", b"other")?,
        }
        let before = (fs::read(&data)?, fs::read(&record).ok());
        assert!(part.commit(4, b"tail", b"second").is_err(), "{change}");
        assert_eq!(before, (fs::read(&data)?, fs::read(&record).ok()));
        assert!(part.sidecar().is_err());
        assert!(part.read(0, &mut [0; 1]).is_err());
        drop(part);
        if matches!(change, "expose" | "execute") {
            assert!(dir.part().is_err());
        }
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn worker_profile_loss_is_permanent_for_the_active_lease() -> Result<(), Box<dyn std::error::Error>>
{
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().canonicalize()?;
    let name = temporary()?;
    let root = base.join(&name);
    let dir = Directory::absolute(&base)?.mkdir(&name)?;
    for moved in [true, false] {
        let id = uuid::Uuid::now_v7();
        dir.agent_put(id, AgentRecord::Request, b"request")?;
        dir.agent_put(id, AgentRecord::Claimed, b"claim")?;
        let lease = dir.worker_lease(id, dir.launch_proof(id)?)?;
        lease.begin_apply(&dir)?;
        let other = root.with_extension("moved");
        if moved {
            fs::rename(&root, &other)?;
        } else {
            fs::set_permissions(&root, fs::Permissions::from_mode(0o750))?;
        }
        let refused = std::thread::scope(|scope| {
            scope
                .spawn(|| lease.verify(&dir).is_err())
                .join()
                .is_ok_and(|v| v)
        });
        if moved {
            fs::rename(&other, &root)?;
        } else {
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        assert!(refused);
        assert!(lease.verify(&dir).is_err());
        drop(lease);
        assert!(dir.worker_started(id)?);
        assert!(!dir.worker_running(id)?);
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn metadata_change_before_parent_sync_invalidates_receipt() -> Result<(), Failure> {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().join(temporary()?);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = File::open(&root)?;
    let path = root.join("state.json");
    let mut synced = false;
    let result = install(&dir, Record::State, b"new", false, |step| match step {
        Step::Renamed => assert!(fs::write(&path, b"bad").is_ok()),
        Step::ParentSynced => {
            synced = true;
            assert!(fs::write(&path, b"new").is_ok());
        }
        _ => (),
    });
    assert!(synced);
    assert_eq!(fs::read(&path)?, b"new");
    fs::remove_dir_all(root)?;
    assert!(result.is_err());
    Ok(())
}
