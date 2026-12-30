// Reconcile from new handles after process death. No retry or cleanup is
// authorized by these observations. The controller owns a disposable root.
use metadata_order::{Restart, restart};

const OLD: &[u8] = b"old record";

fn metadata_fingerprint(root: &File, parent: &File) -> Result<String> {
    exact_members(root, &["stage", "models"])?;
    if observed(root, "models")? != Some(id(parent)?) {
        return Err(BAD);
    }
    private_parent(root, parent)?;
    let fixture = fingerprint(root, parent, &directory(root, "stage", false)?)?;
    let (new, bytes) = inspect(parent, TEMP)?.ok_or(BAD)?;
    if bytes != DATA {
        return Err(BAD);
    }
    let prior = match inspect(parent, FINAL)? {
        Some((key, content)) if content == OLD && key != new => {
            exact_members(parent, &[TEMP, FINAL, LOCK])?;
            Some(key)
        }
        None => {
            exact_members(parent, &[TEMP, LOCK])?;
            None
        }
        _ => return Err(BAD),
    };
    let lock = lock_id(parent)?;
    Ok(format!("{fixture} {new:?} {prior:?} {lock:?}"))
}

fn interrupted_metadata(after: bool, replace: bool) -> Result<bool> {
    let mut unsupported = false;
    owned_trial("metadata", |path, t| {
        t.ready()?;
        let parent = &t.destination;
        let expected_parent = id(parent)?;
        let fixture = fingerprint(&t.root, parent, &t.stage)?;
        let writer = Guard::acquire(parent)?;
        let key = writer.key()?;
        let old = if replace {
            Some((identity(&stage(parent, FINAL, OLD)?)?, OLD.to_vec()))
        } else {
            None
        };
        let new = (identity(&stage(parent, TEMP, DATA)?)?, DATA.to_vec());
        let request = metadata_fingerprint(&t.root, parent)?;
        writer.verify(parent)?;
        drop(writer);
        drop(t.destination);
        drop(t.stage);
        exit_child(
            path,
            "windows::metadata::metadata_exit_worker",
            &request,
            after,
        )?;
        let verify = || -> Result {
            let root = open_root(path)?;
            exact_members(&root, &["stage", "models"])?;
            let models = open_profile(&root)?;
            if id(&root)? != id(&t.root)?
                || id(&models)? != expected_parent
                || lock_id(&models)? != key
                || fingerprint(&root, &models, &directory(&root, "stage", false)?)? != fixture
            {
                return Err(BAD);
            }
            let pending = inspect(&models, TEMP)?;
            let current = inspect(&models, FINAL)?;
            match (
                after,
                restart(&new, old.as_ref(), pending.as_ref(), current.as_ref()),
            ) {
                (true, Restart::Published) => exact_members(&models, &[FINAL, LOCK])?,
                (false, Restart::Staged) if metadata_fingerprint(&root, &models)? == request => (),
                _ => return Err(BAD),
            }
            if observed(&root, "models")? != Some(expected_parent) {
                return Err(BAD);
            }
            Ok(())
        };
        verify()?;
        // Only a verified, unchanged lock may be reacquired after process death.
        let recovered = open_profile(&t.root)?;
        if id(&recovered)? != expected_parent {
            return Err(BAD);
        }
        let writer = Guard::reacquire(&recovered, key)?;
        let checked = || {
            writer.verify(&recovered)?;
            verify()?;
            writer.verify(&recovered)
        };
        if !after {
            return checked();
        }
        let writable_parent = writable(&t.root, "models")?;
        let named = open_profile(&t.root)?;
        if id(&named)? != expected_parent || id(&writable_parent)? != expected_parent {
            return Err(BAD);
        }
        private_parent(&t.root, &writable_parent)?;
        use report::Directory::Destination;
        let blocked = Cell::new(None);
        metadata_order::sync_checked(checked, || {
            match flush(&blocked, Destination, &writable_parent, &named) {
                Err(_) if blocked.get() == Some(Destination) => {
                    unsupported = true;
                    Ok(()) // Observation only. The marker blocks qualification.
                }
                other => other,
            }
        })
    })?;
    Ok(unsupported)
}

#[test]
fn exit_before_metadata() -> Result {
    for replace in [false, true] {
        assert!(!interrupted_metadata(false, replace)?);
    }
    Ok(())
}

#[test]
fn exit_after_metadata() -> Result {
    let create = interrupted_metadata(true, false)?;
    let replace = interrupted_metadata(true, true)?;
    report::metadata_observation(create || replace);
    Ok(())
}
