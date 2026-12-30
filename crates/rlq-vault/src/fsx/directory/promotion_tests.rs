//! A process exit tests visible namespace transitions, not power-loss durability.
use super::*;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PAYLOAD: &[u8] = b"\x00disposable promotion fixture\xff";
const BEFORE: i32 = 81;
const AFTER: i32 = 82;

fn binding(base: &Directory, source: &Directory, dest: &Directory, stage: &Directory) -> String {
    [base, source, dest, stage]
        .map(|d| format!("{}:{}", d.identity().device, d.identity().inode))
        .join("/")
}

#[test]
#[ignore = "invoked by promotion_interrupted_before_and_after_rename"]
fn promotion_child() -> Result<()> {
    let Some(leaf) = std::env::var_os("RLQ_PROMOTION_LEAF") else {
        return Ok(());
    };
    let leaf = leaf.to_str().ok_or(INVALID)?;
    ensure(
        leaf.strip_prefix(".rlq-")
            .and_then(|s| s.strip_suffix(".tmp"))
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())),
    )?;
    let temp = Directory::absolute(&std::env::temp_dir().canonicalize()?)?;
    let base = temp.child(leaf)?;
    let source = base.child("source")?;
    let dest = base.child("destination")?;
    let stage = source.child("stage")?;
    ensure(
        std::env::var("RLQ_PROMOTION_BINDING").ok() == Some(binding(&base, &source, &dest, &stage)),
    )?;
    let expected = stage.identity();
    match std::env::var("RLQ_PROMOTION_PHASE").as_deref() {
        Ok("before") => source.promote_guarded("stage", expected, &dest, "final", || {
            std::process::exit(BEFORE)
        })?,
        Ok("after") => source.promote_observed(
            "stage",
            expected,
            &dest,
            "final",
            || stage.verify(),
            || std::process::exit(AFTER),
        )?,
        _ => return Err(INVALID),
    }
    panic!("promotion did not reach the interruption point")
}

fn interrupt(leaf: &str, identities: &str, phase: &str) -> Result<Option<i32>> {
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "fsx::directory::promotion_tests::promotion_child",
        ])
        .env("RLQ_PROMOTION_LEAF", leaf)
        .env("RLQ_PROMOTION_BINDING", identities)
        .env("RLQ_PROMOTION_PHASE", phase)
        .stdin(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.code()),
            Ok(None) if start.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            other => {
                let _ = child.kill();
                child.wait()?;
                return Err(other
                    .err()
                    .map_or_else(|| Failure::io(io::ErrorKind::TimedOut), Failure::from));
            }
        }
    }
}

#[test]
fn promotion_interrupted_before_and_after_rename() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let leaf = super::super::temporary()?;
    let path = tmp.join(&leaf);
    let (identities, payload) = {
        let base = Directory::absolute(&tmp)?.mkdir(&leaf)?;
        let source = base.mkdir("source")?;
        let dest = base.mkdir("destination")?;
        let stage = source.mkdir("stage")?;
        stage.put_new("payload", PAYLOAD)?;
        (
            binding(&base, &source, &dest, &stage),
            object(&stage.read("payload")?)?,
        )
    };
    // Retry the same stage after the first interruption. Open every handle
    // afresh so an orphaned but readable descriptor cannot mask a lost name.
    for (phase, code) in [("before", BEFORE), ("after", AFTER)] {
        assert_eq!(interrupt(&leaf, &identities, phase)?, Some(code));
        let base = Directory::absolute(&path)?;
        let source = base.child("source")?;
        let dest = base.child("destination")?;
        let (present, name, absent, missing) = if code == BEFORE {
            (&source, "stage", &dest, "final")
        } else {
            (&dest, "final", &source, "stage")
        };
        assert!(matches!(
            absent.child(missing),
            Err(Failure(io::ErrorKind::NotFound, ..))
        ));
        assert!(absent.entries()?.is_empty());
        assert_eq!(present.entries()?, [(name.to_owned(), true)]);
        let stage = present.child(name)?;
        assert_eq!(binding(&base, &source, &dest, &stage), identities);
        assert_eq!(stage.entries()?, [("payload".to_owned(), false)]);
        let file = stage.read("payload")?;
        assert_eq!(object(&file)?, payload);
        let mut bytes = Vec::new();
        file.take(PAYLOAD.len() as u64 + 1)
            .read_to_end(&mut bytes)?;
        assert_eq!(bytes, PAYLOAD);
        if code == AFTER {
            let recover = |expected, authorize: &mut dyn FnMut() -> Result<()>| {
                source.recover_promotion("stage", expected, &dest, "final", authorize)
            };
            let mut visits = 0;
            recover(stage.identity(), &mut || {
                visits += 1;
                Ok(())
            })?;
            assert_eq!(visits, 3);
            assert!(recover(source.identity(), &mut || Ok(())).is_err());
            let mut count = 0;
            assert!(
                recover(stage.identity(), &mut || {
                    count += 1;
                    if count == 2 {
                        source.mkdir("stage")?.put_new("different", b"keep")?;
                    }
                    Ok(())
                })
                .is_err()
            );
            assert_eq!(count, 2);
            assert_eq!(dest.child("final")?.identity(), stage.identity());
            assert_eq!(object(&stage.read("payload")?)?, payload);
            assert_eq!(
                source.child("stage")?.read("different")?.metadata()?.len(),
                4
            );
        }
    }
    std::fs::remove_dir_all(path)?;
    Ok(())
}
