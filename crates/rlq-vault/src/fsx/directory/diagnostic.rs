//! The watcher must start with stdio alone. Retain observations, never handles.
use super::*;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn diagnostic_message(binding: &[u8; 32]) -> Vec<u8> {
    [b"rlq-diagnostic-approval-v1\0".as_slice(), binding].concat()
}

impl Directory {
    fn with_diagnostic_identity<T>(
        &self,
        action: impl FnOnce(&Identity) -> Result<T>,
    ) -> Result<T> {
        // Keep the original file pinned through the operation. read_identity
        // rechecks its stamp, name, private owner and profile on both sides.
        self.private()?;
        let file = self.read("identity.key")?;
        self.read_identity("identity.key", file, 32, |file, len| {
            ensure(len == 32)?;
            self.check_private_file("identity.key", file)?;
            let identity = self.identity_key(false)?;
            self.same("identity.key", file)?;
            let result = action(&identity);
            ensure(self.identity_key(false)?.0.verifying_key() == identity.0.verifying_key())?;
            self.check_private_file("identity.key", file)?;
            result
        })
    }

    /// Sign only the fixed-size diagnostic handoff digest with an existing profile.
    pub fn sign_diagnostic(&self, binding: &[u8; 32]) -> Result<[u8; 64]> {
        use ed25519_dalek::Signer;
        self.with_diagnostic_identity(|identity| {
            Ok(identity.0.sign(&diagnostic_message(binding)).to_bytes())
        })
    }

    pub fn verify_diagnostic(
        &self,
        expected: &str,
        binding: &[u8; 32],
        proof: &[u8; 64],
    ) -> Result<()> {
        self.with_diagnostic_identity(|identity| {
            ensure(identity.public_key() == expected)?;
            identity
                .0
                .verifying_key()
                .verify_strict(
                    &diagnostic_message(binding),
                    &ed25519_dalek::Signature::from_bytes(proof),
                )
                .map_err(|_| INVALID)
        })
    }
}

// Inodes can be recycled between calls. Refuse a filesystem without birth times.
#[derive(Clone, Copy, PartialEq, Eq)]
struct IdentityStamp(Object, SystemTime);

fn identity(dir: &Directory) -> Result<IdentityStamp> {
    dir.verify()?;
    Ok(IdentityStamp(
        dir.identity(),
        dir.file.metadata()?.created()?,
    ))
}

fn private(dir: &Directory) -> Result<IdentityStamp> {
    dir.writer_folder()?;
    ensure(dir.file.metadata()?.mode() & 0o7777 == 0o700)?;
    identity(dir)
}

fn temporary_parent() -> Result<(PathBuf, Directory)> {
    let path = Path::new("/tmp").canonicalize()?;
    #[cfg(target_os = "macos")]
    ensure(path == Path::new("/private/tmp"))?;
    #[cfg(target_os = "linux")]
    ensure(path == Path::new("/tmp"))?;
    let parent = Directory::absolute(&path)?;
    parent.supported_filesystem()?;
    let meta = parent.file.metadata()?;
    ensure(meta.uid() == 0 && meta.mode() & 0o7000 == 0o1000)?;
    Ok((path, parent))
}

/// A single-use diagnostic workspace. No caller-selected path is accepted.
pub struct DiagnosticSession {
    path: PathBuf,
    name: String,
    parent: IdentityStamp,
    root: IdentityStamp,
    members: Vec<(&'static str, IdentityStamp)>,
    removed: bool,
}

impl DiagnosticSession {
    /// Parent identity, allocation for the session, current available bytes.
    /// Planning never creates a workspace.
    pub fn storage() -> Result<(Object, u64, u64)> {
        let (_, parent) = temporary_parent()?;
        let (unit, free) = parent.available()?;
        let bytes = unit.checked_mul(8).ok_or(INVALID)?;
        Ok((parent.identity(), bytes, free))
    }

    pub fn create() -> Result<Self> {
        Self::create_with(|_| Ok(()))
    }

    fn create_with(mut after_create: impl FnMut(&Path) -> Result<()>) -> Result<Self> {
        let (base, parent) = temporary_parent()?;
        let name = crate::fsx::temporary()?;
        let path = base.join(&name);
        std::os::unix::net::SocketAddr::from_pathname(path.join("work/engine.sock"))?;
        let (unit, free) = parent.available()?;
        // Root, two directories, socket, credential, probe controls and scratch.
        crate::fsx::space([1; 8], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let original = identity(&parent)?;
        // Never enumerate unrelated names under the shared temporary directory.
        fs::mkdirat(&parent.file, name.as_str(), Mode::RWXU)?;
        let root = Directory::absolute(&path)?;
        parent.same(&name, &root.file)?;
        let mut session = Self {
            path,
            name,
            parent: original,
            root: private(&root)?,
            members: Vec::with_capacity(2),
            removed: false,
        };
        parent.file.sync_all()?;
        for leaf in ["keys", "work"] {
            session.reopen()?;
            fs::mkdirat(&root.file, leaf, Mode::RWXU)?;
            let child = root.child(leaf)?;
            session.members.push((leaf, private(&child)?));
            root.file.sync_all()?;
            after_create(&session.path)?;
        }
        session.verify()?;
        Ok(session)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    // During creation and removal only the already authenticated subset may exist.
    fn reopen(&self) -> Result<(Directory, Directory)> {
        ensure(!self.removed)?;
        let (base, parent) = temporary_parent()?;
        ensure(identity(&parent)? == self.parent && base.join(&self.name) == self.path)?;
        let root = Directory::absolute(&self.path)?;
        parent.same(&self.name, &root.file)?;
        ensure(private(&root)? == self.root)?;
        let entries = root.entries()?;
        ensure(entries.len() == self.members.len())?;
        for ((name, folder), (leaf, expected)) in entries.iter().zip(&self.members) {
            ensure(*folder && name.as_str() == *leaf)?;
            let child = root.child(leaf)?;
            ensure(private(&child)? == *expected && child.entries()?.is_empty())?;
            child.verify()?;
        }
        ensure(entries == root.entries()?)?;
        parent.same(&self.name, &root.file)?;
        Ok((parent, root))
    }

    pub fn verify(&self) -> Result<()> {
        ensure(self.members.len() == 2)?;
        self.reopen().map(drop)
    }

    pub fn remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        // Verify all remaining members before touching any of them. Never
        // recurse into a directory or remove a leftover credential or socket.
        while let Some(&(leaf, expected)) = self.members.last() {
            let (parent, root) = self.reopen()?;
            let child = root.child(leaf)?;
            ensure(private(&child)? == expected && child.entries()?.is_empty())?;
            parent.same(&self.name, &root.file)?;
            root.same(leaf, &child.file)?;
            fs::unlinkat(&root.file, leaf, AtFlags::REMOVEDIR)?;
            self.members.pop();
            root.file.sync_all()?;
        }
        let (parent, root) = self.reopen()?;
        parent.same(&self.name, &root.file)?;
        fs::unlinkat(&parent.file, self.name.as_str(), AtFlags::REMOVEDIR)?;
        self.removed = true;
        parent.file.sync_all()?;
        Ok(())
    }
}

impl Drop for DiagnosticSession {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub struct ConsentProgram {
    path: PathBuf,
    folder: Directory,
    handle: File,
    stamp: Stamp,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl ConsentProgram {
    const NAME: &'static str = "ReliquaryGallery";

    pub fn open(expected: &str) -> Result<Self> {
        let worker = trusted_worker_path()?;
        ensure(worker.ends_with("Contents/MacOS/gallery"))?;
        let dir = worker.parent().ok_or(INVALID)?;
        let folder = Directory::absolute(dir)?;
        let handle = folder.read(Self::NAME)?;
        let meta = handle.metadata()?;
        ensure(
            meta.len() > 0
                && meta.len() <= 64 * 1024 * 1024
                && meta.mode() & 0o7122 == 0o100
                && (meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw()),
        )?;
        let stamp = Stamp::read(&handle)?;
        ensure(crate::records::hex_digest(crate::disk::sha(handle.try_clone()?)?) == expected)?;
        let program = Self {
            path: dir.join(Self::NAME),
            folder,
            handle,
            stamp,
        };
        program.verify()?;
        Ok(program)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn verify(&self) -> Result<()> {
        let worker = trusted_worker_path()?;
        ensure(worker == self.path.with_file_name("gallery"))?;
        let named = Directory::absolute(self.path.parent().ok_or(INVALID)?)?;
        ensure(named.identity() == self.folder.identity())?;
        named.same(Self::NAME, &self.handle)?;
        ensure(Stamp::read(&self.handle)? == self.stamp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn diagnostic_proofs_require_existing_identity_and_exact_domain() -> Result<()> {
        use ed25519_dalek::Signer;
        let mut session = DiagnosticSession::create()?;
        let root = Directory::absolute(session.path())?;
        let profile = root.child("work")?;
        let other = root.child("keys")?;
        let binding = [43; 32];
        let expected = String::new();
        assert!(profile.sign_diagnostic(&binding).is_err());
        assert!(
            profile
                .verify_diagnostic(&expected, &binding, &[0; 64])
                .is_err()
        );
        session.verify()?;
        let identity = profile.identity_key(true)?;
        let expected = identity.public_key();
        let wrong = other.identity_key(true)?.public_key();
        let proof = profile.sign_diagnostic(&binding)?;
        profile.verify_diagnostic(&expected, &binding, &proof)?;
        assert!(profile.verify_diagnostic(&wrong, &binding, &proof).is_err());
        assert!(
            other
                .verify_diagnostic(&expected, &binding, &proof)
                .is_err()
        );
        assert!(
            profile
                .verify_diagnostic(&expected, &[44; 32], &proof)
                .is_err()
        );
        let raw = identity.0.sign(&binding).to_bytes();
        assert!(
            profile
                .verify_diagnostic(&expected, &binding, &raw)
                .is_err()
        );
        assert!(
            identity
                .0
                .verifying_key()
                .verify_strict(&binding, &ed25519_dalek::Signature::from_bytes(&proof))
                .is_err()
        );
        let work = session.path().join("work");
        fs::set_permissions(&work, fs::Permissions::from_mode(0o750))?;
        assert!(profile.sign_diagnostic(&binding).is_err());
        assert!(
            profile
                .verify_diagnostic(&expected, &binding, &proof)
                .is_err()
        );
        fs::set_permissions(&work, fs::Permissions::from_mode(0o700))?;
        let key = work.join("identity.key");
        let saved = work.join("saved");
        let changed = profile.with_diagnostic_identity(|_| {
            fs::rename(&key, &saved)?;
            profile.identity_key(true)?;
            Ok(())
        });
        assert!(changed.is_err());
        assert!(
            profile
                .verify_diagnostic(&expected, &binding, &proof)
                .is_err()
        );
        fs::remove_file(saved)?;
        fs::remove_file(key)?;
        fs::remove_file(session.path().join("keys/identity.key"))?;
        session.remove()
    }

    #[test]
    fn create_remove_and_interrupted_setup() -> Result<()> {
        let mut first = DiagnosticSession::create()?;
        let second = DiagnosticSession::create()?;
        let path = second.path().to_owned();
        assert_ne!(first.path(), path);
        second.verify()?;
        drop(second);
        assert!(!path.try_exists()?);
        first.verify()?;
        first.remove()?;
        first.remove()?;
        assert!(first.verify().is_err() && !first.path().try_exists()?);
        let mut partial = None;
        let result = DiagnosticSession::create_with(|root| {
            assert!(root.join("keys").is_dir() && !root.join("work").try_exists()?);
            partial = Some(root.to_owned());
            Err(INVALID)
        });
        assert!(result.is_err() && !partial.ok_or(INVALID)?.try_exists()?);
        Ok(())
    }

    #[test]
    fn cleanup_refuses_unexpected_files_permissions_and_replacements() -> Result<()> {
        let mut session = DiagnosticSession::create()?;
        let root = session.path().to_owned();
        let keys = root.join("keys");
        let work = root.join("work");
        for path in [
            root.join("extra"),
            keys.join("unexpected"),
            work.join("engine.sock"),
        ] {
            fs::write(&path, b"preserve")?;
            assert!(session.verify().is_err() && session.remove().is_err());
            assert!(work.is_dir() && keys.is_dir());
            assert_eq!(fs::read(&path)?, b"preserve");
            fs::remove_file(path)?;
        }
        for dir in [&keys, &work, &root] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o750))?;
            assert!(session.verify().is_err() && session.remove().is_err());
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            session.verify()?;
        }
        fs::rename(&keys, root.join("holding"))?;
        fs::rename(&work, &keys)?;
        fs::rename(root.join("holding"), &work)?;
        assert!(session.verify().is_err() && session.remove().is_err());
        fs::rename(&work, root.join("holding"))?;
        fs::rename(&keys, &work)?;
        fs::rename(root.join("holding"), &keys)?;
        session.verify()?;
        let mut other = DiagnosticSession::create()?;
        let saved = other.path().join("saved");
        fs::rename(&root, &saved)?;
        symlink(&saved, &root)?;
        assert!(session.verify().is_err() && session.remove().is_err());
        fs::remove_file(&root)?;
        let (_, base) = temporary_parent()?;
        rustix::fs::mkdirat(&base.file, session.name.as_str(), Mode::RWXU)?;
        let replacement = Directory::absolute(&root)?;
        replacement.mkdir("keys")?;
        replacement.mkdir("work")?;
        assert!(session.verify().is_err() && session.remove().is_err());
        assert!(work.is_dir() && keys.is_dir());
        fs::remove_dir(&work)?;
        fs::remove_dir(&keys)?;
        fs::remove_dir(&root)?;
        fs::rename(saved, &root)?;
        other.remove()?;
        session.remove()
    }
}
