// Single-owner gate for the disposable metadata fixture only. A stale token
// never authorizes a write. Every acquisition takes the OS lock first.
const LOCK: &str = "writer.lock";

fn lock_id(parent: &File) -> Result<Id> {
    private_access(parent, Scope::Parent)?;
    if !exact(parent, LOCK)? {
        return Err(BAD);
    }
    let reopen = || {
        fs_at::OpenOptions::default()
            .desired_access(FILE_READ_ATTRIBUTES | READ_CONTROL)
            .create_options(0x40 | 0x0020_0000)
            .follow(false)
            .open_at(parent, LOCK)
    };
    let held = reopen()?;
    let key = identity(&held)?;
    if key.0 != id(parent)?.0 || !exact(parent, LOCK)? || identity(&reopen()?)? != key {
        return Err(BAD);
    }
    private_access(parent, Scope::Parent)?;
    Ok(key)
}

struct Guard {
    file: File,
    parent: Id,
    held: Id,
    token: String,
}

impl Guard {
    fn open(parent: &File, create: bool) -> Result<File> {
        if create {
            use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE};
            return Ok(windows_acl::create_private_file(
                parent,
                LOCK,
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            )?);
        }
        // FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT
        Ok(fs_at::OpenOptions::default()
            .read(true)
            .write(fs_at::OpenOptionsWriteMode::Write)
            .create_options(0x40 | 0x0020_0000)
            .follow(false)
            .open_at(parent, LOCK)?)
    }

    fn acquire(parent: &File) -> Result<Self> {
        Self::take(parent, None)
    }

    fn reacquire(parent: &File, expected: Id) -> Result<Self> {
        Self::take(parent, Some(expected))
    }

    fn take(parent: &File, expected: Option<Id>) -> Result<Self> {
        let parent_id = id(parent)?;
        private_access(parent, Scope::Parent)?;
        let create = !exact(parent, LOCK)?;
        if let Some(key) = expected
            && (create || lock_id(parent)? != key)
        {
            return Err(BAD);
        }
        if create {
            let probe = fs_at::OpenOptions::default()
                .desired_access(FILE_READ_ATTRIBUTES)
                .follow(false)
                .open_path_at(parent, LOCK)
                .map(drop);
            windows_path::confirm_missing(probe, || Ok(!exact(parent, LOCK)?))?;
        }
        let file = Self::open(parent, create)?;
        let held = identity(&file)?;
        if held.0 != parent_id.0
            || expected.is_some_and(|key| held != key)
            || lock_id(parent)? != held
        {
            return Err(BAD);
        }
        match file.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(Failure::io(io::ErrorKind::WouldBlock));
            }
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
        }
        let mut guard = Self {
            file,
            parent: parent_id,
            held,
            token: uuid::Uuid::now_v7().to_string(),
        };
        guard.check_binding(parent)?;
        guard.file.set_len(0)?;
        guard.file.write_all(guard.token.as_bytes())?;
        guard.file.sync_all()?;
        guard.verify(parent)?;
        Ok(guard)
    }

    fn key(&self) -> Result<Id> {
        if identity(&self.file)? != self.held {
            return Err(BAD);
        }
        Ok(self.held)
    }

    fn check_binding(&self, parent: &File) -> Result {
        private_access(parent, Scope::Parent)?;
        if id(parent)? != self.parent || !exact(parent, LOCK)? {
            return Err(BAD);
        }
        let other = Self::open(parent, false)?;
        if identity(&other)? != self.key()? {
            return Err(BAD);
        }
        match other.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => (),
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
            Ok(()) => return Err(BAD),
        }
        if lock_id(parent)? != self.key()? {
            return Err(BAD);
        }
        private_access(parent, Scope::Parent)?;
        Ok(())
    }

    fn verify(&self, parent: &File) -> Result {
        use std::os::windows::fs::FileExt;
        self.check_binding(parent)?;
        // A second handle cannot read through the exclusive byte-range lock.
        let mut actual = [0; 36];
        if self.file.metadata()?.len() != actual.len() as u64
            || self.file.seek_read(&mut actual, 0)? != actual.len()
            || actual != self.token.as_bytes()
            || self.file.metadata()?.len() != actual.len() as u64
        {
            return Err(BAD);
        }
        self.check_binding(parent)
    }
}

#[test]
fn writer_contention() -> Result {
    trial("locking", |path, t| {
        let parent = &t.destination;
        let file = stage(parent, TEMP, DATA)?;
        let pending = inspect(parent, TEMP)?;
        assert!(Guard::reacquire(parent, identity(&file)?).is_err());
        assert_eq!(inspect(parent, LOCK)?, None);
        let guard = Guard::acquire(parent)?;
        let key = guard.key()?;
        assert_eq!(lock_id(parent)?, key);
        let token = guard.token.clone();
        let busy = Failure::io(io::ErrorKind::WouldBlock);
        assert_eq!(Guard::acquire(parent).err(), Some(busy));
        assert_eq!(
            publish(t, &file, false, || Err(BAD), || Err(BAD), false),
            Err(busy)
        );
        guard.verify(parent)?;
        drop(guard);
        let stale = inspect(parent, LOCK)?;
        assert!(Guard::reacquire(parent, identity(&file)?).is_err());
        assert_eq!(inspect(parent, LOCK)?, stale);
        let next = Guard::reacquire(parent, key)?;
        assert_eq!(next.key()?, key);
        assert_ne!(next.token, token);
        next.verify(parent)?;
        drop(next);

        let mut replacement = None;
        let result = publish(
            t,
            &file,
            false,
            || {
                // Disposable stimulus only. The former handle remains locked
                // but its registered name now holds another valid writer.
                let dir = path.join("models");
                fs::rename(dir.join(LOCK), dir.join("held"))?;
                replacement = Some(Guard::acquire(parent)?);
                Ok(())
            },
            || panic!("detached lock reached commit"),
            false,
        );
        assert_eq!(result, Err(BAD));
        let other = replacement.ok_or(BAD)?;
        assert_ne!(other.key()?, key);
        other.verify(parent)?;
        assert_eq!(inspect(parent, "held")?.ok_or(BAD)?.0, key);
        assert_eq!(inspect(parent, TEMP)?, pending);
        assert_eq!(inspect(parent, FINAL)?, None);
        private_parent(&t.root, parent)
    })
}
