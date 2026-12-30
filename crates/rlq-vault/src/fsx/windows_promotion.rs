//! Isolated qualification target only. The main workspace does not link
//! the candidate Windows backend. All filesystem changes use disposable data.
#![forbid(unsafe_code)]

mod metadata_order;
mod promotion_order;
#[cfg(windows)]
#[path = "../../../../tests/windows-promotion/report.rs"]
mod report;
mod windows_acl;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
    Confirmed,
    // The reviewed directory arrived but the caller lost the response.
    // Require reconciliation, never retry or remove anything on this basis.
    Unacknowledged,
    Collision,
    Uncertain,
}

fn reconcile<T: Eq>(
    expected: T,
    source: Option<T>,
    destination: Option<T>,
    result: std::io::Result<()>,
) -> Outcome {
    match (source, destination, result) {
        (None, Some(id), Ok(())) if id == expected => Outcome::Confirmed,
        (None, Some(id), Err(_)) if id == expected => Outcome::Unacknowledged,
        (Some(id), Some(other), Err(e))
            if id == expected
                && other != expected
                && e.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            Outcome::Collision
        }
        _ => Outcome::Uncertain,
    }
}

#[test]
fn promotion_requires_the_exact_transition() {
    use std::io::{Error, ErrorKind};
    for source in [None, Some(1), Some(2)] {
        for destination in [None, Some(1), Some(2)] {
            for status in [
                None,
                Some(ErrorKind::AlreadyExists),
                Some(ErrorKind::TimedOut),
            ] {
                let actual = reconcile(
                    1,
                    source,
                    destination,
                    status.map_or(Ok(()), |k| Err(Error::from(k))),
                );
                let expected = match (source, destination, status) {
                    (None, Some(1), None) => Outcome::Confirmed,
                    (None, Some(1), Some(_)) => Outcome::Unacknowledged,
                    (Some(1), Some(2), Some(ErrorKind::AlreadyExists)) => Outcome::Collision,
                    _ => Outcome::Uncertain,
                };
                assert_eq!(actual, expected);
            }
        }
    }
}

#[cfg(windows)]
use rlq_vault::{fsx::Failure, paths};
#[cfg(windows)]
#[path = "windows_path.rs"]
mod windows_path;

#[cfg(windows)]
mod windows {
    mod metadata {
        include!("windows_metadata.rs");
    }
    use super::*;
    use fs_at::os::windows::OpenOptionsExt as _;
    use std::{
        cell::Cell,
        ffi::OsStr,
        fs::{self, File},
        io::{self, Read, Write},
        path::Path,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_DEVICE,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_TRAVERSE,
    };

    type Id = (u64, u64);
    type Result<T = ()> = std::result::Result<T, Failure>;
    const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
    const PAYLOAD: &[u8] = b"staged trial";
    const DIR: u32 = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES;
    const CREATE: u32 = DIR | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY;
    const DIRECTORY_NO_FOLLOW: u32 = 1 | 0x0020_0000;

    fn id(file: &File) -> Result<Id> {
        let info = winapi_util::file::information(file)?;
        let key = (info.volume_serial_number(), info.file_index());
        let rejected = FILE_ATTRIBUTE_DEVICE
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_REPARSE_POINT;
        if key.0 == 0
            || key.1 == 0
            || !winapi_util::file::typ(file)?.is_disk()
            || info.file_attributes() & u64::from(rejected | FILE_ATTRIBUTE_DIRECTORY)
                != u64::from(FILE_ATTRIBUTE_DIRECTORY)
        {
            return Err(BAD);
        }
        Ok(key)
    }

    fn directory(parent: &File, name: &str, create: bool) -> Result<File> {
        if !paths::component(name) {
            return Err(BAD);
        }
        let file = fs_at::OpenOptions::default()
            .desired_access(if create { CREATE | DELETE } else { DIR })
            .create_options(DIRECTORY_NO_FOLLOW)
            .follow(false)
            .create_new(create)
            .open_dir_at(parent, name)?;
        if id(&file)?.0 != id(parent)?.0 {
            return Err(BAD);
        }
        Ok(file)
    }

    fn exact(parent: &File, name: &str) -> Result<bool> {
        let mut spelling = windows_path::ExactName::new(name);
        for (n, entry) in fs_at::read_dir(&mut parent.try_clone()?)?.enumerate() {
            if n >= 64 {
                return Err(BAD);
            }
            let entry = entry?;
            spelling.observe(entry.name().to_str().ok_or(BAD)?)?;
        }
        Ok(spelling.found())
    }

    fn observed(parent: &File, name: &str) -> Result<Option<Id>> {
        if !paths::component(name) {
            return Err(BAD);
        }
        if !exact(parent, name)? {
            let probe = fs_at::OpenOptions::default()
                .desired_access(FILE_READ_ATTRIBUTES)
                .open_path_at(parent, name)
                .map(drop);
            windows_path::confirm_missing(probe, || Ok(!exact(parent, name)?))?;
            return Ok(None);
        }
        let opened = directory(parent, name, false)?;
        let identity = id(&opened)?;
        if !exact(parent, name)? || id(&directory(parent, name, false)?)? != identity {
            return Err(BAD);
        }
        Ok(Some(identity))
    }

    struct Trial {
        root: File,
        stage: File,
        destination: File,
    }

    impl Trial {
        fn verify_parent(&self) -> Result {
            if observed(&self.root, "models")? != Some(id(&self.destination)?) {
                return Err(BAD);
            }
            Ok(())
        }

        fn ready(&self) -> Result {
            self.verify_parent()?;
            if observed(&self.root, "stage")? != Some(id(&self.stage)?)
                || observed(&self.destination, "final")?.is_some()
            {
                return Err(BAD);
            }
            Ok(())
        }

        fn publish(
            &self,
            authorize: impl FnOnce() -> Result,
            at_commit: impl FnOnce() -> Result,
            lose_reply: bool,
        ) -> Result<Outcome> {
            let expected = id(&self.stage)?;
            self.ready().inspect_err(|_| report::Step::Ready.note())?;
            authorize()?;
            self.ready().inspect_err(|_| report::Step::Ready.note())?;
            // Simulate a change in the gap after the last check. Only the
            // atomic no-replace call may decide whether the target is free.
            at_commit()?;
            let result = arcforge_platform_fs::publish_open_file(
                &self.stage,
                &self.destination,
                OsStr::new("final"),
            )
            .and_then(|()| {
                if lose_reply {
                    Err(io::ErrorKind::TimedOut.into())
                } else {
                    Ok(())
                }
            });
            self.verify_parent()?;
            let source = observed(&self.root, "stage")?;
            let target = observed(&self.destination, "final")?;
            self.verify_parent()?;
            let failed = result.is_err();
            let outcome = reconcile(expected, source, target, result);
            if outcome == Outcome::Uncertain {
                if failed {
                    report::Step::Rename.note();
                } else {
                    report::Step::Reconcile.note();
                }
            }
            Ok(outcome)
        }
    }

    fn payload(parent: &File, bytes: &[u8]) -> Result {
        let mut file = fs_at::OpenOptions::default()
            .write(fs_at::OpenOptionsWriteMode::Write)
            .create_new(true)
            .follow(false)
            .open_at(parent, "payload")?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }

    fn check(parent: &File, bytes: &[u8]) -> Result {
        let mut actual = Vec::new();
        fs_at::OpenOptions::default()
            .read(true)
            .follow(false)
            .open_at(parent, "payload")?
            .take(128)
            .read_to_end(&mut actual)?;
        assert_eq!(actual, bytes);
        Ok(())
    }

    fn trial(label: &str, run: impl FnOnce(&Path, &Trial) -> Result) -> Result {
        owned_trial(label, |path, trial| run(path, &trial))
    }

    fn open_root(path: &Path) -> Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        id(&root)?;
        Ok(root)
    }

    fn owned_trial(label: &str, run: impl FnOnce(&Path, Trial) -> Result) -> Result {
        fixture_with_destination(label, |root| directory(root, "models", true), run)
    }

    fn reopen(root: &File, leaf: &str, access: u32) -> Result<File> {
        if !paths::component(leaf) {
            return Err(BAD);
        }
        let file = fs_at::OpenOptions::default()
            .desired_access(access)
            .create_options(DIRECTORY_NO_FOLLOW)
            .follow(false)
            .open_dir_at(root, leaf)?;
        if id(&file)?.0 != id(root)?.0 {
            return Err(BAD);
        }
        Ok(file)
    }

    // Match the restart worker. The stage needs rename access, the
    // destination needs child creation rights but no delete access.
    fn publication_handles(root: &File, created: File, parent: File) -> Result<(File, File)> {
        use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;
        let stage = reopen(root, "stage", DIR | DELETE)?;
        let destination = reopen(root, "models", CREATE | READ_CONTROL)?;
        if id(&stage)? != id(&created)? || id(&destination)? != id(&parent)? {
            return Err(BAD);
        }
        Ok((stage, destination))
    }

    fn fixture_with_destination(
        label: &str,
        create_destination: impl FnOnce(&File) -> Result<File>,
        run: impl FnOnce(&Path, Trial) -> Result,
    ) -> Result {
        let path = std::env::temp_dir().join(format!("rlq-{}-{label}", uuid::Uuid::now_v7()));
        fs::create_dir(&path)?;
        let exercise = || {
            let root = open_root(&path).inspect_err(|_| report::Step::Root.note())?;
            let stage =
                directory(&root, "stage", true).inspect_err(|_| report::Step::Stage.note())?;
            let destination =
                create_destination(&root).inspect_err(|_| report::Step::Destination.note())?;
            payload(&stage, PAYLOAD).inspect_err(|_| report::Step::Payload.note())?;
            let (stage, destination) = publication_handles(&root, stage, destination)
                .inspect_err(|_| report::Step::Reopen.note())?;
            run(
                &path,
                Trial {
                    root,
                    stage,
                    destination,
                },
            )
        };
        let result = exercise().inspect_err(|_| report::Step::Exercise.note());
        fs::remove_dir_all(path).inspect_err(|_| report::Step::Cleanup.note())?;
        result
    }

    // The controller keeps only the non-delete-sharing fixture root open.
    // Reconciliation after the child exits must work from fresh handles alone.
    const BEFORE: i32 = 81;
    const AFTER: i32 = 82;
    const ROOT_NAME: &str = "RLQ_PROMOTION_EXIT_TRIAL";

    fn exact_members(parent: &File, expected: &[&str]) -> Result {
        let mut remaining = expected.to_vec();
        for (index, item) in fs_at::read_dir(&mut parent.try_clone()?)?.enumerate() {
            if index >= expected.len().checked_add(2).ok_or(BAD)? {
                return Err(BAD);
            }
            let item = item?;
            let name = item.name().to_str().ok_or(BAD)?;
            if matches!(name, "." | "..") {
                continue;
            }
            let index = remaining.iter().position(|s| *s == name).ok_or(BAD)?;
            remaining.swap_remove(index);
        }
        if !remaining.is_empty() {
            return Err(BAD);
        }
        Ok(())
    }

    fn fingerprint(root: &File, models: &File, staged: &File) -> Result<String> {
        exact_members(staged, &["payload"])?;
        let payload = fs_at::OpenOptions::default()
            .read(true)
            .follow(false)
            .open_at(staged, "payload")?;
        let metadata = winapi_util::file::information(&payload)?;
        let file_id = (metadata.volume_serial_number(), metadata.file_index());
        if metadata.number_of_links() != 1
            || file_id.0 != id(root)?.0
            || file_id.1 == 0
            || metadata.file_attributes()
                & u64::from(
                    FILE_ATTRIBUTE_DIRECTORY
                        | FILE_ATTRIBUTE_DEVICE
                        | FILE_ATTRIBUTE_REPARSE_POINT
                        | FILE_ATTRIBUTE_OFFLINE
                        | FILE_ATTRIBUTE_RECALL_ON_OPEN
                        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
                )
                != 0
            || !winapi_util::file::typ(&payload)?.is_disk()
        {
            return Err(BAD);
        }
        let mut content = Vec::new();
        payload.take(128).read_to_end(&mut content)?;
        if content != PAYLOAD {
            return Err(BAD);
        }
        Ok(format!(
            "{:?}",
            (id(root)?, id(models)?, id(staged)?, file_id)
        ))
    }

    #[test]
    #[ignore = "invoked by the disposable promotion controller only"]
    fn promotion_exit_worker() -> Result {
        let Some(name) = std::env::var_os(ROOT_NAME) else {
            return Ok(());
        };
        let name = name.to_str().ok_or(BAD)?;
        let uuid = name
            .strip_prefix("rlq-")
            .and_then(|s| s.strip_suffix("-exit"))
            .ok_or(BAD)?;
        let parsed = uuid::Uuid::parse_str(uuid).map_err(|_| BAD)?;
        if parsed.get_version_num() != 7 || parsed.to_string() != uuid {
            return Err(BAD);
        }
        let root = open_root(&std::env::temp_dir().join(name))?;
        let stage = reopen(&root, "stage", DIR | DELETE)?;
        let destination = reopen(&root, "models", CREATE)?;
        let t = Trial {
            root,
            stage,
            destination,
        };
        let fingerprint = fingerprint(&t.root, &t.destination, &t.stage)?;
        exact_members(&t.root, &["stage", "models"])?;
        exact_members(&t.destination, &[])?;
        let mut command = String::new();
        io::stdin().lock().take(256).read_to_string(&mut command)?;
        let before = match command.split_once(' ') {
            Some(("before", ids)) if ids == fingerprint => true,
            Some(("after", ids)) if ids == fingerprint => false,
            _ => return Err(BAD),
        };
        t.ready()?;
        if before {
            std::process::exit(BEFORE);
        }
        arcforge_platform_fs::publish_open_file(&t.stage, &t.destination, OsStr::new("final"))?;
        std::process::exit(AFTER);
    }

    fn exit_child(path: &Path, worker: &str, original: &str, after: bool) -> Result {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--ignored", "--exact", worker])
            .env(ROOT_NAME, path.file_name().ok_or(BAD)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut wait = || -> Result {
            let position = if after { "after" } else { "before" };
            child
                .stdin
                .take()
                .ok_or(BAD)?
                .write_all(format!("{position} {original}").as_bytes())?;
            let start = Instant::now();
            loop {
                if let Some(status) = child.try_wait()? {
                    return if status.code() == Some(if after { AFTER } else { BEFORE }) {
                        Ok(())
                    } else {
                        Err(BAD)
                    };
                }
                if start.elapsed() > Duration::from_secs(30) {
                    return Err(Failure::io(io::ErrorKind::TimedOut));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        if let Err(e) = wait() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(())
    }

    fn exit_trial(after: bool) -> Result {
        owned_trial("exit", |path, t| {
            t.ready()?;
            let expected = id(&t.stage)?;
            let models = id(&t.destination)?;
            let original = fingerprint(&t.root, &t.destination, &t.stage)?;
            drop(t.stage);
            drop(t.destination);
            exit_child(path, "windows::promotion_exit_worker", &original, after)?;
            let verify = || -> Result {
                let root = open_root(path)?;
                if id(&root)? != id(&t.root)? || observed(&root, "models")? != Some(models) {
                    return Err(BAD);
                }
                let destination = directory(&root, "models", false)?;
                let source = observed(&root, "stage")?;
                let target = observed(&destination, "final")?;
                let remaining = if after {
                    exact_members(&root, &["models"])?;
                    exact_members(&destination, &["final"])?;
                    if source.is_some() || target != Some(expected) {
                        return Err(BAD);
                    }
                    directory(&destination, "final", false)?
                } else {
                    exact_members(&root, &["models", "stage"])?;
                    exact_members(&destination, &[])?;
                    if source != Some(expected) || target.is_some() {
                        return Err(BAD);
                    }
                    directory(&root, "stage", false)?
                };
                if fingerprint(&root, &destination, &remaining)? != original {
                    return Err(BAD);
                }
                Ok(())
            };
            if !after {
                return verify();
            }
            // Recovery must never reissue the rename. Check the complete
            // transition from new handles on both sides of each flush.
            use report::Directory::{Destination, Source};
            let source = writable_root(path)?;
            if id(&source)? != id(&t.root)? {
                return Err(BAD);
            }
            let destination = writable(&source, "models")?;
            let named = directory(&t.root, "models", false)?;
            if id(&named)? != models || id(&destination)? != models {
                return Err(BAD);
            }
            let blocked = Cell::new(None);
            let result = promotion_order::recover(
                verify,
                || flush(&blocked, Destination, &destination, &named),
                || flush(&blocked, Source, &source, &t.root),
            );
            match (result, blocked.get()) {
                (Ok(()), None) => (),
                (Err(_), Some(Destination | Source)) => verify()?,
                (Err(error), _) => return Err(error),
                _ => return Err(BAD),
            }
            report::recovery_observation(blocked.get());
            Ok(())
        })
    }

    #[test]
    fn exit_before_promotion() -> Result {
        exit_trial(false)
    }

    #[test]
    fn exit_after_promotion() -> Result {
        exit_trial(true)
    }

    fn writable_root(path: &Path) -> Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        Ok(File::options()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?)
    }

    fn writable(parent: &File, name: &str) -> Result<File> {
        use windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_WRITE;
        if !paths::component(name) {
            return Err(BAD);
        }
        Ok(fs_at::OpenOptions::default()
            .desired_access(DIR | FILE_GENERIC_WRITE)
            .create_options(DIRECTORY_NO_FOLLOW)
            .follow(false)
            .open_dir_at(parent, name)?)
    }

    fn flush(
        blocked: &Cell<Option<report::Directory>>,
        role: report::Directory,
        handle: &File,
        original: &File,
    ) -> Result {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_INVALID_HANDLE, ERROR_NOT_SUPPORTED,
        };
        let identity = id(original)?;
        if id(handle)? != identity {
            return Err(BAD);
        }
        let result = handle.sync_all();
        if id(handle)? != identity || id(original)? != identity {
            return Err(BAD);
        }
        if let Err(error) = &result
            && matches!(
                error.raw_os_error().and_then(|n| u32::try_from(n).ok()),
                Some(
                    ERROR_INVALID_FUNCTION
                        | ERROR_NOT_SUPPORTED
                        | ERROR_ACCESS_DENIED
                        | ERROR_INVALID_HANDLE
                )
            )
        {
            blocked.set(Some(role));
        }
        result.map_err(Failure::from)
    }

    // Probe directory flushing separately from rename semantics. Only a
    // refusal from sync_all on a still-valid writable directory is a
    // capability observation. Setup, identity and device errors stay fatal.
    #[test]
    fn directory_flush_probe() -> Result {
        use report::Directory::{Destination, Source, Stage};
        owned_trial("flush", |path, t| {
            let expected = fingerprint(&t.root, &t.destination, &t.stage)?;
            let blocked = Cell::new(None);
            let source = writable_root(path)?;
            let destination = writable(&t.root, "models")?;
            let verify = |moved: bool| -> Result {
                let root = open_root(path)?;
                let models = directory(&root, "models", false)?;
                let stage = if moved {
                    exact_members(&root, &["models"])?;
                    exact_members(&models, &["final"])?;
                    if observed(&root, "stage")?.is_some() {
                        return Err(BAD);
                    }
                    directory(&models, "final", false)?
                } else {
                    exact_members(&root, &["models", "stage"])?;
                    exact_members(&models, &[])?;
                    t.ready()?;
                    directory(&root, "stage", false)?
                };
                if fingerprint(&root, &models, &stage)? != expected {
                    return Err(BAD);
                }
                Ok(())
            };
            t.ready()?;
            let result = promotion_order::commit(
                || flush(&blocked, Stage, &writable(&t.root, "stage")?, &t.stage),
                || {
                    t.ready()?;
                    if id(&source)? != id(&t.root)? || id(&destination)? != id(&t.destination)? {
                        return Err(BAD);
                    }
                    arcforge_platform_fs::publish_open_file(
                        &t.stage,
                        &t.destination,
                        OsStr::new("final"),
                    )?;
                    Ok(())
                },
                || flush(&blocked, Destination, &destination, &t.destination),
                || flush(&blocked, Source, &source, &t.root),
                || verify(true),
            );
            match (result, blocked.get()) {
                (Ok(()), None) => (),
                (Err(_), Some(role)) => verify(role != Stage)?,
                (Err(error), None) => return Err(error),
                _ => return Err(BAD),
            }
            report::observation(blocked.get());
            Ok(())
        })
    }

    #[test]
    fn published_identity_and_payload() -> Result {
        trial("success", |_, t| {
            // Same volume and valid directories are insufficient if either
            // original identity no longer matches the reopened name.
            for (stage, parent) in [(&t.destination, &t.destination), (&t.stage, &t.stage)] {
                assert_eq!(
                    publication_handles(&t.root, stage.try_clone()?, parent.try_clone()?).err(),
                    Some(BAD)
                );
            }
            assert_eq!(t.publish(|| Ok(()), || Ok(()), false)?, Outcome::Confirmed);
            check(&directory(&t.destination, "final", false)?, PAYLOAD)
        })
    }

    #[test]
    fn collision_after_review() -> Result {
        trial("collision", |_, t| {
            let mut other = None;
            let outcome = t.publish(
                || Ok(()),
                || {
                    let entry = directory(&t.destination, "final", true)?;
                    payload(&entry, b"existing")?;
                    other = Some(entry);
                    Ok(())
                },
                false,
            )?;
            assert_eq!(outcome, Outcome::Collision);
            assert_eq!(
                observed(&t.destination, "final")?,
                Some(id(&other.ok_or(BAD)?)?)
            );
            check(&directory(&t.destination, "final", false)?, b"existing")?;
            check(&t.stage, PAYLOAD)
        })
    }

    #[test]
    fn source_replaced_after_review() -> Result {
        trial("replacement", |path, t| {
            let outcome = t.publish(
                || Ok(()),
                || {
                    fs::rename(path.join("stage"), path.join("held"))?;
                    payload(&directory(&t.root, "stage", true)?, b"replacement")
                },
                false,
            )?;
            assert_eq!(outcome, Outcome::Uncertain);
            assert_eq!(observed(&t.destination, "final")?, Some(id(&t.stage)?));
            check(&directory(&t.destination, "final", false)?, PAYLOAD)?;
            check(&directory(&t.root, "stage", false)?, b"replacement")
        })
    }

    #[test]
    fn destination_detached_after_review() -> Result {
        trial("detached", |path, t| {
            let result = t.publish(
                || {
                    fs::rename(path.join("models"), path.join("held"))?;
                    directory(&t.root, "models", true)?;
                    Ok(())
                },
                || Err(Failure::io(io::ErrorKind::Interrupted)),
                false,
            );
            assert_eq!(result, Err(BAD));
            assert_eq!(observed(&t.destination, "final")?, None);
            assert_eq!(
                observed(&directory(&t.root, "models", false)?, "final")?,
                None
            );
            check(&t.stage, PAYLOAD)
        })
    }

    #[test]
    fn lost_acknowledgement() -> Result {
        trial("lost", |_, t| {
            assert_eq!(
                t.publish(|| Ok(()), || Ok(()), true)?,
                Outcome::Unacknowledged
            );
            assert!(t.publish(|| Ok(()), || Ok(()), false).is_err());
            check(&directory(&t.destination, "final", false)?, PAYLOAD)
        })
    }
}
