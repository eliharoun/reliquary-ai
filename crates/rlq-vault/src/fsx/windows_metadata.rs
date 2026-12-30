// Controlled, single-writer fixtures. The replace API cannot condition the
// rename on the old file ID. Do not infer protection against a late swap.
use super::*;
mod handles {
    include!("windows_metadata_io.rs");
}
use handles::{identity, inspect, stage};

const TEMP: &str = "pending.tmp";
const FINAL: &str = "state.json";
const DATA: &[u8] = b"new record";

fn publish(
    t: &Trial,
    file: &File,
    replace: bool,
    authorize: impl FnOnce() -> Result,
    at_create: impl FnOnce() -> Result,
    lose_reply: bool,
) -> Result<Outcome> {
    let parent = &t.destination;
    let expected = identity(file)?;
    let prior = inspect(parent, FINAL)?;
    if prior.is_some() != replace {
        return Err(BAD);
    }
    metadata_order::publish(
        || {
            t.verify_parent()?;
            if inspect(parent, TEMP)? != Some((expected, DATA.to_vec()))
                || inspect(parent, FINAL)? != prior
            {
                return Err(BAD);
            }
            t.verify_parent()
        },
        authorize,
        || {
            let result = if replace {
                arcforge_platform_fs::replace_open_file(file, parent, FINAL)
            } else {
                at_create()?;
                arcforge_platform_fs::publish_open_file(file, parent, OsStr::new(FINAL))
            };
            Ok(result.and_then(|()| {
                if lose_reply {
                    Err(io::ErrorKind::TimedOut.into())
                } else {
                    Ok(())
                }
            }))
        },
        |result| {
            t.verify_parent()?;
            let source = inspect(parent, TEMP)?;
            let target = inspect(parent, FINAL)?;
            for (key, bytes) in source.iter().chain(target.iter()) {
                if *key == expected && bytes != DATA {
                    return Err(BAD);
                }
            }
            t.verify_parent()?;
            Ok(reconcile(
                expected,
                source.map(|s| s.0),
                target.map(|s| s.0),
                result,
            ))
        },
    )
}

#[test]
fn create_and_collision() -> Result {
    for collision in [false, true] {
        trial("create", |_, t| {
            let p = &t.destination;
            let file = stage(p, TEMP, DATA)?;
            let mut competing = None;
            let outcome = publish(
                t,
                &file,
                false,
                || Ok(()),
                || {
                    if collision {
                        competing = Some(identity(&stage(p, FINAL, b"keep")?)?);
                    }
                    Ok(())
                },
                false,
            )?;
            if let Some(other) = competing {
                assert_eq!(outcome, Outcome::Collision);
                assert_eq!(inspect(p, FINAL)?, Some((other, b"keep".to_vec())));
                assert_eq!(inspect(p, TEMP)?, Some((identity(&file)?, DATA.to_vec())));
            } else {
                assert_eq!(outcome, Outcome::Confirmed);
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn replace_reviewed_file() -> Result {
    trial("replace", |_, t| {
        let p = &t.destination;
        let old = identity(&stage(p, FINAL, b"old")?)?;
        let file = stage(p, TEMP, DATA)?;
        assert_ne!(old, identity(&file)?);
        assert_eq!(
            publish(t, &file, true, || Ok(()), || Err(BAD), false)?,
            Outcome::Confirmed
        );
        Ok(())
    })
}

#[test]
fn changed_review() -> Result {
    for name in [TEMP, FINAL] {
        trial("review", |path, t| {
            let p = &t.destination;
            drop(stage(p, FINAL, b"old")?);
            let file = stage(p, TEMP, DATA)?;
            let before = inspect(p, name)?.ok_or(BAD)?;
            let mut substituted = None;
            let result = publish(
                t,
                &file,
                true,
                || {
                    let dir = path.join("models");
                    fs::rename(dir.join(name), dir.join("saved"))?;
                    substituted = Some(identity(&stage(p, name, &before.1)?)?);
                    Ok(())
                },
                || Err(BAD),
                false,
            );
            assert_eq!(result, Err(BAD));
            assert_eq!(inspect(p, "saved")?, Some(before.clone()));
            let other = substituted.ok_or(BAD)?;
            assert_ne!(other, before.0);
            assert_eq!(inspect(p, name)?, Some((other, before.1)));
            assert!(inspect(p, TEMP)?.is_some());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn lost_response() -> Result {
    for replace in [false, true] {
        trial("reply", |_, t| {
            let p = &t.destination;
            if replace {
                drop(stage(p, FINAL, b"old")?);
            }
            let file = stage(p, TEMP, DATA)?;
            assert_eq!(
                publish(t, &file, replace, || Ok(()), || Ok(()), true)?,
                Outcome::Unacknowledged
            );
            Ok(())
        })?;
    }
    Ok(())
}

include!("windows_metadata_restart.rs");
include!("windows_metadata_worker.rs");
