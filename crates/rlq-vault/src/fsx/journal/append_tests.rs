use super::append_checked;
use crate::fsx::{Directory, Event, Failure, Phase, replay};
use std::{
    cell::Cell,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::Path,
};
use uuid::Uuid;

fn journal(
    run: impl FnOnce(&mut File, &Path, &File) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let base = std::env::temp_dir().canonicalize()?;
    let name = Uuid::now_v7().to_string();
    Directory::absolute(&base)?.mkdir(&name)?;
    let root = base.join(name);
    let path = root.join("2020-01.jsonl");
    let mut file = OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .read(true)
        .append(true)
        .open(&path)?;
    let result = run(&mut file, &path, &File::open(&root)?);
    fs::remove_file(path)?;
    fs::remove_dir(root)?;
    result
}

fn event() -> Event {
    Event {
        time: "2020-01-01T00:00:00Z".into(),
        operation: Uuid::now_v7(),
        phase: Phase::Intent,
        host: Uuid::now_v7(),
        action: "save".into(),
        summary: "save".into(),
        caller: "cli".into(),
        inputs: vec![Uuid::now_v7()],
        result: "pending".into(),
        undo: None,
    }
}

#[test]
fn append_preserves_prior_events_and_rechecks_across_sync() -> Result<(), Failure> {
    journal(|file, path, parent| {
        let mut expected = String::new();
        let mut record = event();
        for phase in [Phase::Intent, Phase::Prepared, Phase::Promoted] {
            record.phase = phase;
            let line = record.line()?;
            let before = file.metadata()?.len();
            let after = before + line.len() as u64;
            let synced = Cell::new(false);
            let mut checks = Vec::new();
            append_checked(
                file,
                &line,
                |current| {
                    checks.push((current.metadata()?.len(), synced.get()));
                    Ok(())
                },
                || {
                    assert_eq!(fs::metadata(path)?.len(), after);
                    parent.sync_all()?;
                    synced.set(true);
                    Ok(())
                },
            )?;
            assert_eq!(checks.first(), Some(&(before, false)));
            assert!(checks.contains(&(after, false)));
            assert_eq!(checks.last(), Some(&(after, true)));
            expected.push_str(&line);
            assert_eq!(fs::read_to_string(path)?, expected);
        }
        let mut phases = Vec::new();
        assert!(!replay(fs::read(path)?.as_slice(), |item| {
            assert_eq!(item.operation, record.operation);
            phases.push(item.phase);
            Ok(())
        })?);
        assert_eq!(phases, [Phase::Intent, Phase::Prepared, Phase::Promoted]);
        Ok(())
    })
}

#[test]
fn append_refuses_malformed_records_and_torn_prior_tail() -> Result<(), Failure> {
    journal(|file, path, _| {
        let line = event().line()?;
        let too_long = format!("{}\n", "é".repeat(8 * 1024));
        for malformed in [
            "", "\n", "x", "x\n", "{}\n", "x\n\n", "x\ny\n", "x\r\n", &too_long,
        ] {
            assert_eq!(
                append_checked(file, malformed, |_| Ok(()), || unreachable!()),
                Err(Failure::io(ErrorKind::InvalidData))
            );
            assert!(fs::read(path)?.is_empty());
        }
        let torn = format!("{line}{{\"time\":");
        file.write_all(torn.as_bytes())?;
        assert!(append_checked(file, &line, |_| Ok(()), || unreachable!()).is_err());
        assert_eq!(fs::read_to_string(path)?, torn);
        Ok(())
    })
}

#[test]
fn append_rejects_changed_length_or_suffix_during_parent_sync() -> Result<(), Failure> {
    for resize in [true, false] {
        journal(|file, path, parent| {
            let first = event().line()?;
            file.write_all(first.as_bytes())?;
            let line = event().line()?;
            let result = append_checked(
                file,
                &line,
                |_| Ok(()),
                || {
                    parent.sync_all()?;
                    let other = OpenOptions::new().write(true).open(path)?;
                    if resize {
                        other.set_len(first.len() as u64)?;
                    } else {
                        // Leave the total length and trailing newline unchanged.
                        other.write_all_at(b"!", first.len() as u64)?;
                    }
                    Ok(())
                },
            );
            assert!(result.is_err());
            let observed = fs::read_to_string(path)?;
            let suffix = if resize {
                String::new()
            } else {
                line.replacen('{', "!", 1)
            };
            assert_eq!(observed, format!("{first}{suffix}"));
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn append_preserves_revocation_and_parent_error_without_retry() -> Result<(), Failure> {
    journal(|file, path, _| {
        let line = event().line()?;
        let revoked = Failure::io(ErrorKind::PermissionDenied);
        assert_eq!(
            append_checked(file, &line, |_| Err(revoked), || unreachable!()),
            Err(revoked)
        );
        assert!(fs::read(path)?.is_empty());
        let failed = Failure::io(ErrorKind::StorageFull);
        assert_eq!(
            append_checked(file, &line, |_| Ok(()), || Err(failed)),
            Err(failed)
        );
        assert_eq!(fs::read_to_string(path)?, line);
        Ok(())
    })
}
