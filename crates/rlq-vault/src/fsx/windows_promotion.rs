//! Isolated qualification target only. The main workspace does not link
//! the candidate Windows backend. All filesystem changes use disposable data.
#![forbid(unsafe_code)]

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
    use super::*;
    use fs_at::os::windows::OpenOptionsExt as _;
    use std::{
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
            self.ready()?;
            authorize()?;
            self.ready()?;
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
            Ok(reconcile(expected, source, target, result))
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
        use std::os::windows::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!("rlq-{}-{label}", uuid::Uuid::now_v7()));
        fs::create_dir(&path)?;
        let exercise = || {
            let root = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            id(&root)?;
            let stage = directory(&root, "stage", true)?;
            let destination = directory(&root, "models", true)?;
            payload(&stage, PAYLOAD)?;
            run(
                &path,
                &Trial {
                    root,
                    stage,
                    destination,
                },
            )
        };
        let result = exercise();
        fs::remove_dir_all(path)?;
        result
    }

    #[test]
    fn published_identity_and_payload() -> Result {
        trial("success", |_, t| {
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
