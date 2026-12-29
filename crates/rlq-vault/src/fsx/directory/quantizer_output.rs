//! One precreated private file for a supervised quantizer. The child gets
//! only the path. Live checks complement the child's separate file-size cap.
use super::*;
use std::path::{Path, PathBuf};

const NAME: &str = "model.gguf";

pub struct QuantizerOutput {
    root: Directory,
    path: PathBuf,
    held: File,
    initial: Stamp,
    limit: u64,
    frozen: Option<Stamp>,
    removed: bool,
}

fn location(dir: &Directory, path: &Path) -> Result<()> {
    dir.require_local_write()?;
    ensure(Directory::absolute(path)?.identity() == dir.identity())?;
    ensure(path.canonicalize()?.as_os_str() == path.as_os_str())
}

fn reserve(dir: &Directory, sizes: impl IntoIterator<Item = u64>) -> Result<()> {
    let (unit, free) = dir.available()?;
    crate::fsx::space(sizes, unit, free, false)
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
    Ok(())
}

impl QuantizerOutput {
    pub fn new(home: &Directory, base: &Path, limit: u64) -> Result<Self> {
        ensure(limit > 0)?;
        location(home, base)?;
        reserve(home, [1, limit])?;
        let name = format!("session-{}", crate::fsx::temporary()?);
        let root = home.mkdir(&name)?;
        let folder = base.join(&name);
        let held = (|| {
            location(&root, &folder)?;
            ensure(root.entries()?.is_empty())?;
            root.fresh(NAME)
        })();
        let held = match held {
            Ok(file) => file,
            Err(error) => {
                if location(&root, &folder).is_ok() {
                    let _ = root.unlink_empty();
                }
                return Err(error);
            }
        };
        let output = Self {
            root,
            path: folder.join(NAME),
            initial: Stamp::read(&held)?,
            held,
            limit,
            frozen: None,
            removed: false,
        };
        output.root.file.sync_all()?;
        output.empty_stamp()?;
        Ok(output)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn verify_home(&self, home: &Directory) -> Result<()> {
        let (original, _) = self.root.parent.as_ref().ok_or(INVALID)?;
        home.verify()?;
        ensure(original.identity() == home.identity())?;
        self.verify()
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    fn folder(&self) -> Result<()> {
        ensure(!self.removed)?;
        let (home, _) = self.root.parent.as_ref().ok_or(INVALID)?;
        home.require_local_write()?;
        location(&self.root, self.path.parent().ok_or(INVALID)?)?;
        ensure(self.root.file.metadata()?.mode() & 0o7777 == 0o700)
    }

    // During a write the stamp can legitimately change. The open descriptor,
    // name, ownership, single link and exact inventory must still agree.
    fn observed(&self) -> Result<Stamp> {
        self.folder()?;
        ensure(matches!(self.root.entries()?.as_slice(), [(name, false)] if name == NAME))?;
        self.root.check_private_file(NAME, &self.held)?;
        let stamp = Stamp::read(&self.held)?;
        ensure(self.frozen.is_none_or(|expected| expected == stamp))?;
        Ok(stamp)
    }

    /// Only the untouched, precreated file may enter a launch or probe.
    /// Use the held handle even if a directory entry is replaced mid-check.
    pub fn empty_stamp(&self) -> Result<Stamp> {
        self.verify()?;
        ensure(self.frozen.is_none() && self.initial.len == 0 && self.observed()? == self.initial)?;
        Ok(self.initial)
    }

    pub fn verify(&self) -> Result<()> {
        let stamp = self.observed()?;
        if stamp.len > self.limit {
            return Err(Failure::io(io::ErrorKind::FileTooLarge));
        }
        // A seek can grow a sparse file without allocating its data blocks.
        let remaining = if self.frozen.is_some() {
            0
        } else {
            let allocated = self
                .held
                .metadata()?
                .blocks()
                .checked_mul(512)
                .ok_or(INVALID)?;
            self.limit - stamp.len.min(allocated)
        };
        reserve(&self.root, [remaining])
    }

    /// Check the file through the original descriptor after the writer exits.
    pub fn written_stamp(&self) -> Result<Stamp> {
        ensure(self.frozen.is_none())?;
        self.verify()?;
        let stamp = self.observed()?;
        ensure((1..=self.limit).contains(&stamp.len))?;
        Ok(stamp)
    }

    /// Call only after the supervised writer exits. Return a read-only handle
    /// and freeze the evidence used by subsequent checks and cleanup.
    pub fn finish(&mut self) -> Result<(File, Stamp)> {
        let before = self.written_stamp()?;
        self.root.finish(NAME, self.held.try_clone()?)?;
        let reader = self.root.read(NAME)?;
        ensure(Stamp::read(&reader)? == before && self.observed()? == before)?;
        self.frozen = Some(before);
        self.held = reader.try_clone()?;
        self.verify()?;
        Ok((reader, before))
    }

    /// Start at offset zero without sharing the original reader's cursor.
    /// Both the retained descriptor and the fresh one must still match.
    pub(crate) fn reopen_frozen(&self, home: &Directory, expected: Stamp) -> Result<File> {
        ensure(self.frozen == Some(expected))?;
        self.verify_home(home)?;
        let reader = self.root.read(NAME)?;
        self.root.check_private_file(NAME, &reader)?;
        ensure(Stamp::read(&reader)? == expected)?;
        self.verify_home(home)?;
        Ok(reader)
    }

    /// Interrupted, empty and oversize outputs must be removable even if
    /// the volume is now full. Never delete a replacement or extra entry.
    pub fn remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        let stamp = self.observed()?;
        self.root.unlink_reviewed(
            &std::collections::BTreeMap::from([(NAME.to_owned(), stamp)]),
            &Default::default(),
            |member| {
                if member.is_some() {
                    ensure(self.observed()? == stamp)
                } else {
                    self.folder()
                }
            },
        )?;
        self.removed = true;
        Ok(())
    }
}

impl Drop for QuantizerOutput {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn quantizer_output_freezes_one_read_only_result() -> Result<()> {
        let mut session = DiagnosticSession::create()?;
        let base = session.path().join("work");
        let home = Directory::absolute(&base)?;
        let mut output = QuantizerOutput::new(&home, &base, 3)?;
        assert_eq!(output.limit(), 3);
        output.verify_home(&home)?;
        assert!(
            output
                .verify_home(&Directory::absolute(session.path())?)
                .is_err()
        );
        let file = output.path().to_owned();
        assert_eq!(file.file_name(), Some(std::ffi::OsStr::new(NAME)));
        assert_eq!(file.metadata()?.mode() & 0o7777, 0o600);
        assert!(output.finish().is_err());
        assert_eq!(output.empty_stamp()?.len, 0);
        std::fs::write(&file, b"abc")?;
        assert!(output.empty_stamp().is_err());
        output.verify()?;
        assert!(
            output
                .reopen_frozen(&home, output.written_stamp()?)
                .is_err()
        );
        let (mut reader, stamp) = output.finish()?;
        assert!(reader.write_all(b"x").is_err());
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"abc");
        assert_eq!(Stamp::read(&reader)?, stamp);
        assert!(output.reopen_frozen(&home, output.initial).is_err());
        assert!(
            output
                .reopen_frozen(&Directory::absolute(session.path())?, stamp)
                .is_err()
        );
        let mut fresh = output.reopen_frozen(&home, stamp)?;
        assert!(fresh.write_all(b"x").is_err());
        let mut again = Vec::new();
        fresh.read_to_end(&mut again)?;
        assert_eq!(again, bytes);
        assert!(output.finish().is_err());
        output.verify()?;
        output.remove()?;
        output.remove()?;
        assert!(output.reopen_frozen(&home, stamp).is_err());
        assert!(output.verify().is_err());
        assert!(!file.parent().ok_or(INVALID)?.exists());
        session.remove()
    }

    #[test]
    fn quantizer_output_cancelled_or_over_limit() -> Result<()> {
        let mut session = DiagnosticSession::create()?;
        let base = session.path().join("work");
        let home = Directory::absolute(&base)?;
        assert!(QuantizerOutput::new(&home, &base, 0).is_err());
        assert!(QuantizerOutput::new(&home, &base, u64::MAX).is_err());
        assert!(QuantizerOutput::new(&home, session.path(), 5).is_err());
        assert!(QuantizerOutput::new(&home, &base.join("."), 5).is_err());
        assert!(home.entries()?.is_empty());
        for bytes in [b"".as_slice(), b"part", b"excess"] {
            let mut output = QuantizerOutput::new(&home, &base, 5)?;
            std::fs::write(output.path(), bytes)?;
            if bytes.len() > 5 {
                assert_eq!(
                    output.verify(),
                    Err(Failure::io(io::ErrorKind::FileTooLarge))
                );
                assert!(output.finish().is_err());
                output.remove()?;
            }
            drop(output);
            assert!(home.entries()?.is_empty());
        }
        session.remove()
    }

    #[test]
    fn quantizer_output_rejects_moved_or_tampered_files() -> Result<()> {
        let mut session = DiagnosticSession::create()?;
        let base = session.path().join("work");
        let home = Directory::absolute(&base)?;
        let mut output = QuantizerOutput::new(&home, &base, 32)?;
        let file = output.path().to_owned();
        let folder = file.parent().ok_or(INVALID)?;
        let alternate = base.join("other");
        std::fs::write(&file, b"original")?;
        let refused = |output: &mut QuantizerOutput| {
            assert!(output.verify().is_err());
            assert!(output.finish().is_err());
            assert!(output.remove().is_err());
        };
        std::fs::hard_link(&file, &alternate)?;
        refused(&mut output);
        std::fs::remove_file(&alternate)?;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
        refused(&mut output);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
        let extra = folder.join("extra");
        std::fs::write(&extra, b"keep")?;
        refused(&mut output);
        assert_eq!(std::fs::read(&extra)?, b"keep");
        std::fs::remove_file(extra)?;
        std::fs::rename(folder, &alternate)?;
        refused(&mut output);
        std::fs::rename(&alternate, folder)?;
        std::fs::rename(&file, &alternate)?;
        symlink(&alternate, &file)?;
        refused(&mut output);
        std::fs::remove_file(&file)?;
        let replacement =
            home.child(folder.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?)?;
        replacement.put_new(NAME, b"original")?;
        refused(&mut output);
        assert_eq!(std::fs::read(&file)?, b"original");
        std::fs::remove_file(&file)?;
        std::fs::rename(&alternate, &file)?;
        let (_, stamp) = output.finish()?;
        std::fs::write(&file, b"changed")?;
        assert!(output.reopen_frozen(&home, stamp).is_err());
        refused(&mut output);
        drop(output);
        assert_eq!(std::fs::read(&file)?, b"changed");
        std::fs::remove_file(file.as_path())?;
        std::fs::remove_dir(folder)?;
        session.remove()
    }
}
