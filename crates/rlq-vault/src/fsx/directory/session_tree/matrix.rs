//! Stream only the reviewed, privacy-filtered matrix into a fresh session.
use super::*;

const NAME: &str = "imatrix.gguf";

fn reserve(root: &Directory, bytes: u64) -> Result<()> {
    let (unit, free) = root.available()?;
    crate::fsx::space([bytes], unit, free, false)
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
    Ok(())
}

struct MatrixWriter<'a> {
    root: &'a Directory,
    file: &'a mut File,
    remaining: u64,
    budget: u64,
    cancelled: &'a mut dyn FnMut() -> bool,
    failed: Option<Failure>,
}

impl MatrixWriter<'_> {
    fn part(&mut self, bytes: &[u8]) -> Result<usize> {
        ensure(bytes.len() as u64 <= self.remaining)?;
        if (self.cancelled)() {
            return Err(Failure::io(io::ErrorKind::Interrupted));
        }
        let n = bytes.len().min(65536);
        if self.budget < n as u64 {
            self.root.controlled()?;
            self.root.check_private_file(NAME, self.file)?;
            reserve(self.root, self.remaining)?;
            self.budget = 8 << 20;
        }
        self.file.write_all(bytes.get(..n).ok_or(INVALID)?)?;
        self.budget -= n as u64;
        self.remaining -= n as u64;
        Ok(n)
    }

    // write_all retries Interrupted. Stop the producer immediately, then
    // restore the original failure even if the producer swallowed the error.
    fn latch<T>(&mut self, result: Result<T>) -> io::Result<T> {
        result.map_err(|failure| io::Error::other(*self.failed.get_or_insert(failure)))
    }
}

impl Write for MatrixWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(failure) = self.failed {
            return Err(io::Error::other(failure));
        }
        let result = self.part(bytes);
        self.latch(result)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(failure) = self.failed {
            return Err(io::Error::other(failure));
        }
        let result = self.file.flush().map_err(Failure::from);
        self.latch(result)
    }
}

impl SessionTree {
    pub(crate) fn private_matrix(
        &mut self,
        bytes: u64,
        digest: &str,
        mut cancelled: impl FnMut() -> bool,
        produce: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<()> {
        ensure(
            !self.removed
                && !self.incomplete
                && !self.sealed
                && self.files.is_empty()
                && self.dirs.is_empty(),
        )?;
        self.incomplete = true;
        ensure(
            (1..=1 << 30).contains(&bytes)
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        )?;
        if cancelled() {
            return Err(Failure::io(io::ErrorKind::Interrupted));
        }
        self.root.require_local_write()?;
        ensure(self.root.entries()?.is_empty())?;
        reserve(&self.root, bytes)?;
        let mut file = self.root.fresh(NAME)?;
        let result = (|| {
            self.root.check_private_file(NAME, &file)?;
            let mut writer = MatrixWriter {
                root: &self.root,
                file: &mut file,
                remaining: bytes,
                budget: 0,
                cancelled: &mut cancelled,
                failed: None,
            };
            let result = produce(&mut writer);
            if let Some(failure) = writer.failed {
                return Err(failure);
            }
            result?;
            ensure(writer.remaining == 0)
        })();
        // Only the exact open file may be cleaned up, including a prefix
        // left by a cancelled producer or a write failure.
        let stamp = Stamp::read(&file)?;
        self.files.insert(NAME.to_owned(), stamp);
        result?;
        ensure(stamp.len == bytes)?;
        self.root.finish(NAME, file)?;
        self.root.checked_data_tree(&self.files)?;
        let mut check = || -> io::Result<()> {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        };
        let actual =
            crate::disk::digest_prefix_guarded(self.root.read(NAME)?, stamp, bytes, &mut check)?;
        ensure(crate::records::hex_digest(actual) == digest)?;
        check()?;
        self.root.checked_data_tree(&self.files)?;
        self.incomplete = false;
        Ok(())
    }
}

#[test]
fn matrix_is_private_bounded_and_reverified() -> Result<()> {
    let mut session = DiagnosticSession::create()?;
    let path = session.path().join("work");
    let home = Directory::absolute(&path)?;
    let bytes = vec![7; 150000];
    let len = bytes.len() as u64;
    let digest = crate::records::digest(&bytes);
    let mut tree = SessionTree::new(&home)?;
    tree.private_matrix(
        len,
        &digest,
        || false,
        |writer| Ok(writer.write_all(&bytes)?),
    )?;
    let root = path.join(tree.name());
    tree.verify_data(
        &root,
        &BTreeMap::from([(NAME.to_owned(), (len, digest.clone()))]),
    )?;
    assert_eq!(tree.data_stamp(NAME)?.len, len);
    assert!(
        tree.private_matrix(len, &digest, || false, |_| Ok(()))
            .is_err()
    );
    tree.remove()?;
    assert!(!root.exists());
    session.remove()
}

#[test]
fn matrix_failure_cleans_up_only_the_staged_file() -> Result<()> {
    use std::cell::Cell;
    let mut session = DiagnosticSession::create()?;
    let path = session.path().join("work");
    let home = Directory::absolute(&path)?;
    for mode in [
        "early", "partial", "cancel", "reread", "short", "overflow", "digest",
    ] {
        let mut tree = SessionTree::new(&home)?;
        let root = path.join(tree.name());
        let stop = Cell::new(mode == "early");
        let digest = crate::records::digest(if mode == "digest" { b"bad" } else { b"abc" });
        let result = tree.private_matrix(
            3,
            &digest,
            || stop.get(),
            |out| {
                out.write_all(b"a")?;
                match mode {
                    "partial" => return Err(INVALID),
                    "short" => return Ok(()),
                    "cancel" => stop.set(true),
                    "overflow" => assert!(out.write_all(b"bcd").is_err()),
                    _ => (),
                }
                let written = out.write_all(b"bc");
                if mode == "overflow" {
                    assert!(written.is_err());
                    return Ok(());
                }
                written?;
                stop.set(mode == "reread");
                Ok(())
            },
        );
        if matches!(mode, "early" | "cancel" | "reread") {
            assert_eq!(result, Err(Failure::io(io::ErrorKind::Interrupted)));
        } else {
            assert!(result.is_err());
        }
        assert!(tree.data_stamp(NAME).is_err());
        assert!(tree.verify(&root).is_err());
        if mode == "early" {
            assert!(tree.root.entries()?.is_empty());
        } else {
            let n = if matches!(mode, "reread" | "digest") {
                3
            } else {
                1
            };
            assert_eq!(Stamp::read(&tree.root.read(NAME)?)?.len, n);
        }
        tree.remove()?;
        assert!(!root.exists());
    }
    session.remove()
}
