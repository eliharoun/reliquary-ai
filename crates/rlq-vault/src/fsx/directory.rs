//! Unix descriptor-relative primitives. The root handle must come from an
//! authorised directory. Do not use on media without reliable exclusion.
mod access;
mod cache_removal;
mod client_revision;
mod contention;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod diagnostic;
mod hub_shortcut;
pub use cache_removal::CacheRemoval;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use diagnostic::ConsentProgram;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod client_workspace;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use client_workspace::ClientWorkspace;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use diagnostic::DiagnosticSession;
#[cfg(any(target_os = "linux", test))]
mod exfat;
mod ollama;
#[cfg(test)]
mod promotion_tests;
#[cfg(target_os = "macos")]
mod quantizer_output;
#[cfg(target_os = "macos")]
pub use quantizer_output::QuantizerOutput;
mod recovery;
mod repair_output;
mod restore_location;
pub(crate) use repair_output::RepairOutput;
mod session_tree;
use super::{Failure, install_named};
use crate::{paths, records::Identity};
pub use access::AccessFile;
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags, RenameFlags};
pub use session_tree::SessionTree;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Failure>;
const INVALID: Failure = Failure::io(io::ErrorKind::InvalidData);
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(INVALID) }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
pub struct Object {
    pub device: u64,
    pub inode: u64,
}
#[cfg(target_os = "linux")]
fn mount(file: &File) -> Result<u64> {
    let stat = fs::statx(file, "", AtFlags::EMPTY_PATH, fs::StatxFlags::MNT_ID)?;
    ensure(stat.stx_mask & fs::StatxFlags::MNT_ID.bits() != 0)?;
    Ok(stat.stx_mnt_id)
}
fn object(file: &File) -> Result<Object> {
    let meta = file.metadata()?;
    Ok(Object {
        device: meta.dev(),
        inode: meta.ino(),
    })
}
pub struct Directory {
    #[cfg(target_os = "linux")]
    vault_mount: Option<u64>,
    file: File,
    identity: Object,
    // Descendants share immutable ancestor handles. Recursive traversal
    // retains a linear number of descriptors and still verifies every edge.
    parent: Option<(std::sync::Arc<Directory>, String)>,
}
impl Directory {
    pub fn trusted(file: File) -> Result<Self> {
        ensure(file.metadata()?.is_dir())?;
        Ok(Self {
            identity: object(&file)?,
            file,
            #[cfg(target_os = "linux")]
            vault_mount: None,
            parent: None,
        })
    }
    pub fn identity(&self) -> Object {
        self.identity
    }
    pub(crate) fn copy_handle(&self) -> Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            identity: self.identity,
            #[cfg(target_os = "linux")]
            vault_mount: self.vault_mount,
            parent: self.parent.clone(),
        })
    }
    pub fn verify(&self) -> Result<()> {
        if let Some((parent, name)) = &self.parent {
            parent.verify()?;
            parent.same(name, &self.file)?;
        }
        ensure(object(&self.file)? == self.identity)
    }
    pub(crate) fn same(&self, name: &str, file: &File) -> Result<()> {
        #[cfg(target_os = "linux")]
        ensure(mount(&self.file)? == mount(file)?)?;
        let current = fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let opened = fs::fstat(file)?;
        ensure(
            current.st_dev == opened.st_dev
                && current.st_ino == opened.st_ino
                && object(file)?.device == self.identity.device,
        )?;
        let meta = file.metadata()?;
        ensure(meta.is_dir() || (meta.is_file() && meta.nlink() == 1))
    }
    fn check_alias(&self, name: &str) -> Result<()> {
        use caseless::Caseless;
        use unicode_normalization::UnicodeNormalization;
        let fold = |s: &str| s.nfkc().default_case_fold().nfkc().collect::<String>();
        let key = fold(name);
        #[cfg(target_os = "linux")]
        let mut exact = false;
        for item in fs::Dir::read_from(&self.file)? {
            let item = item?;
            let text = item.file_name().to_str().map_err(|_| INVALID)?;
            #[cfg(target_os = "linux")]
            if text == name {
                exact = true;
            }
            if text != name && fold(text) == key {
                return Err(INVALID);
            }
        }
        // A volume-supplied case table may resolve names which do not
        // collide under Unicode folding. Never use such an alias.
        #[cfg(target_os = "linux")]
        if self.vault_mount.is_some() && !exact {
            match fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => return Err(INVALID),
                Err(rustix::io::Errno::NOENT) => (),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
    fn open(&self, name: &str, flags: OFlags) -> Result<File> {
        self.verify()?;
        ensure(paths::component(name))?;
        self.check_alias(name)?;
        if !flags.contains(OFlags::DIRECTORY) {
            match fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => ensure(
                    FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                        && st.st_nlink == 1,
                )?,
                Err(rustix::io::Errno::NOENT) if flags.contains(OFlags::CREATE) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let f = File::from(fs::openat(
            &self.file,
            name,
            flags | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            PRIVATE,
        )?);
        self.same(name, &f)?;
        ensure(f.metadata()?.is_dir() == flags.contains(OFlags::DIRECTORY))?;
        Ok(f)
    }
    pub fn child(&self, name: &str) -> Result<Self> {
        let file = self.open(name, OFlags::RDONLY | OFlags::DIRECTORY)?;
        Ok(Self {
            identity: object(&file)?,
            file,
            #[cfg(target_os = "linux")]
            vault_mount: self.vault_mount,
            parent: Some((std::sync::Arc::new(self.copy_handle()?), name.to_owned())),
        })
    }
    pub fn mkdir(&self, name: &str) -> Result<Self> {
        ensure(paths::component(name))?;
        self.verify()?;
        self.check_alias(name)?;
        fs::mkdirat(&self.file, name, Mode::RWXU)?;
        self.file.sync_all()?;
        self.child(name)
    }
    pub fn read(&self, name: &str) -> Result<File> {
        self.open(name, OFlags::RDONLY)
    }
    /// Publish a portable recovery record exclusively in a controlled folder.
    pub fn export_receipts(
        &self,
        name: &str,
        bytes: &[u8],
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        ensure(!bytes.is_empty() && bytes.len() <= 16384)?;
        let _lock = self.creation_lock()?;
        self.controlled()?;
        let (unit, free) = self.available()?;
        super::space([bytes.len() as u64], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        ensure(paths::component(name))?;
        self.check_alias(name)?;
        verify()?;
        self.require_restore_location(name)?;
        super::install_guarded(
            &self.file,
            name,
            bytes,
            false,
            |_| {},
            || {
                self.require_local_write()?;
                verify()?;
                self.require_restore_location(name)
            },
        )?;
        self.require_private_data(name)?;
        let file = self.read(name)?;
        let stamp = Stamp::read(&file)?;
        ensure(
            stamp.len == bytes.len() as u64
                && crate::disk::checked_digest(file, stamp)? == crate::records::digest(bytes),
        )?;
        ensure(Stamp::read(&self.read(name)?)? == stamp)?;
        verify()?;
        self.require_restore_location(name)
    }
    pub(crate) fn save_run(
        &self,
        model: uuid::Uuid,
        old: Option<Stamp>,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.save_observed(format!("{model}.json"), old, bytes, verify)
    }
    pub(crate) fn save_witness(
        &self,
        vault: uuid::Uuid,
        model: uuid::Uuid,
        old: Option<Stamp>,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure(bytes.len() == 64)?;
        let name = format!("{vault}-{model}.runs");
        self.save_observed(name.clone(), old, bytes, verify)?;
        self.require_private_data(&name)
    }
    fn save_observed(
        &self,
        name: String,
        old: Option<Stamp>,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.controlled()?;
        super::install_guarded(
            &self.file,
            &name,
            bytes,
            old.is_some(),
            |_| {},
            || {
                verify()?;
                self.controlled()?;
                self.check_alias(&name)?;
                if let Some(expected) = old {
                    ensure(Stamp::read(&self.read(&name)?)? == expected)?;
                }
                Ok(())
            },
        )?;
        self.verify()
    }
    pub fn put_new(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.put_new_guarded(name, bytes, || Ok(()))
    }
    pub fn put_new_guarded(
        &self,
        name: &str,
        bytes: &[u8],
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure(paths::component(name))?;
        self.verify()?;
        self.check_alias(name)?;
        super::install_guarded(
            &self.file,
            name,
            bytes,
            false,
            |_| {},
            || {
                authorize()?;
                self.verify()
            },
        )?;
        self.verify()
    }
    pub fn available(&self) -> Result<(u64, u64)> {
        self.verify()?;
        let stats = fs::fstatvfs(&self.file)?;
        ensure(stats.f_frsize != 0)?;
        Ok((
            stats.f_frsize,
            stats.f_frsize.checked_mul(stats.f_bavail).ok_or(INVALID)?,
        ))
    }
    pub fn promote(
        &self,
        name: &str,
        expected: Object,
        destination: &Directory,
        final_name: &str,
    ) -> Result<()> {
        self.promote_guarded(name, expected, destination, final_name, || Ok(()))
    }
    /// Refresh the caller's authority after syncing the stage. Recheck both
    /// named directories before committing the exclusive rename.
    pub fn promote_guarded(
        &self,
        name: &str,
        expected: Object,
        destination: &Directory,
        final_name: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.promote_observed(
            name,
            expected,
            destination,
            final_name,
            authorize,
            #[cfg(test)]
            || Ok(()),
        )
    }

    pub(crate) fn promote_observed(
        &self,
        name: &str,
        expected: Object,
        destination: &Directory,
        final_name: &str,
        authorize: impl FnOnce() -> Result<()>,
        #[cfg(test)] after_rename: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure(
            paths::component(final_name) && self.identity.device == destination.identity.device,
        )?;
        let staged = self.child(name)?;
        ensure(staged.identity == expected)?;
        super::promotion_order::commit(
            || Ok(staged.file.sync_all()?),
            || {
                destination.verify()?;
                destination.check_alias(final_name)?;
                staged.verify()?;
                authorize()?;
                destination.verify()?;
                destination.check_alias(final_name)?;
                staged.verify()?;
                fs::renameat_with(
                    &self.file,
                    name,
                    &destination.file,
                    final_name,
                    RenameFlags::NOREPLACE,
                )?;
                #[cfg(test)]
                after_rename()?;
                Ok(())
            },
            || Ok(destination.file.sync_all()?),
            || Ok(self.file.sync_all()?),
            || self.check_promoted(name, expected, destination, final_name),
        )
    }

    pub(crate) fn check_promoted(
        &self,
        name: &str,
        expected: Object,
        destination: &Directory,
        final_name: &str,
    ) -> Result<()> {
        // Arrival alone does not establish a clean move. If the old name
        // was reused or a parent detached, leave both trees for review.
        ensure(paths::component(name) && self.identity.device == destination.identity.device)?;
        self.verify()?;
        self.check_alias(name)?;
        match fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => (),
            Err(error) => return Err(error.into()),
            Ok(_) => return Err(INVALID),
        }
        let published = destination.child(final_name)?;
        ensure(published.identity == expected)?;
        self.verify()?;
        published.verify()
    }

    /// Only for a previously authenticated, already visible promotion.
    /// A restart cannot tell which parent reached stable storage.
    pub(crate) fn recover_promotion(
        &self,
        name: &str,
        expected: Object,
        destination: &Directory,
        final_name: &str,
        mut authorize: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        super::promotion_order::recover(
            || {
                authorize()?;
                self.controlled()?;
                destination.controlled()?;
                self.check_promoted(name, expected, destination, final_name)
            },
            || Ok(destination.file.sync_all()?),
            || Ok(self.file.sync_all()?),
        )
    }
    /// A previously moved repair directory can become visible in staging
    /// before the old work directory has recorded its removal. Never create
    /// a replacement until the two parent directories have been synced.
    pub(crate) fn recover_retention_parent(
        &self,
        work: &Directory,
        job: &str,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<()> {
        super::promotion_order::recover(
            || {
                authorize()?;
                self.controlled()?;
                work.controlled()?;
                ensure(self.child(job)?.identity == work.identity)?;
                work.check_alias("repair")?;
                match fs::statat(&work.file, "repair", AtFlags::SYMLINK_NOFOLLOW) {
                    Err(rustix::io::Errno::NOENT) => Ok(()),
                    Err(error) => Err(error.into()),
                    Ok(_) => Err(INVALID),
                }
            },
            || Ok(self.file.sync_all()?),
            || Ok(work.file.sync_all()?),
        )
    }

    /// Flush a verified staging parent before cleanup. If the work folder
    /// already left staging, its own publication synced it before rename.
    pub(crate) fn recover_retained(
        &self,
        work: Option<&Directory>,
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        super::promotion_order::recover(
            || {
                verify()?;
                self.controlled()?;
                if let Some(parent) = work {
                    parent.controlled()?;
                    ensure(parent.identity.device == self.identity.device)?;
                }
                Ok(())
            },
            || Ok(self.file.sync_all()?),
            || {
                if let Some(parent) = work {
                    parent.file.sync_all()?;
                }
                Ok(())
            },
        )
    }

    pub fn identity_key(&self, create: bool) -> Result<Identity> {
        self.private()?;
        let mut secret = Zeroizing::new([0u8; 32]);
        let file = match self.read("identity.key") {
            Err(Failure(io::ErrorKind::NotFound, ..)) if create => {
                getrandom::fill(secret.as_mut()).map_err(|_| INVALID)?;
                self.put_new("identity.key", secret.as_ref())?;
                self.read("identity.key")?
            }
            result => result?,
        };
        self.read_identity("identity.key", file, 32, |mut input, len| {
            ensure(len == 32)?;
            input.read_exact(secret.as_mut())?;
            Ok(())
        })?;
        Ok(Identity(ed25519_dalek::SigningKey::from_bytes(&secret)))
    }
    pub fn lock(&self, host: uuid::Uuid) -> Result<Writer<'_>> {
        self.require_local_write()?;
        self.lock_record(host, false)
    }
    pub(crate) fn vault_lock(&self, host: uuid::Uuid) -> Result<Writer<'_>> {
        self.lock_record(host, true)
    }
    fn lock_record(&self, host: uuid::Uuid, vault: bool) -> Result<Writer<'_>> {
        crate::records::id(&host.to_string()).map_err(|_| INVALID)?;
        self.controlled()?;
        let file = self.open("lock", OFlags::RDWR | OFlags::CREATE)?;
        self.check_private_file("lock", &file)?;
        match file.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) if vault => {
                return Err(Failure(
                    io::ErrorKind::WouldBlock,
                    self.contended_writer(&file).ok(),
                    None,
                ));
            }
            Err(e) => return Err(io::Error::from(e).into()),
        }
        let mut locked = ExclusiveFile(file);
        let owner = super::writer_record::Ownership::publish(&mut locked.0, host, |handle| {
            self.controlled()?;
            self.check_alias("lock")?;
            self.check_private_file("lock", handle)
        })?;
        self.file.sync_all()?;
        let writer = Writer {
            handle: locked,
            dir: self,
            host,
            owner,
        };
        writer.verify()?;
        Ok(writer)
    }
}
pub struct Writer<'a> {
    owner: super::writer_record::Ownership,
    host: uuid::Uuid,
    handle: ExclusiveFile,
    dir: &'a Directory,
}
impl Writer<'_> {
    pub fn verify(&self) -> Result<()> {
        self.dir.controlled()?;
        self.dir.check_alias("lock")?;
        self.dir.check_private_file("lock", &self.handle.0)?;
        self.owner.verify(&self.handle.0)
    }
    pub fn append(&self, journal: &Directory, event: &super::Event) -> Result<()> {
        self.append_observed(
            journal,
            event,
            #[cfg(test)]
            || Ok(()),
        )
    }

    fn append_observed(
        &self,
        journal: &Directory,
        event: &super::Event,
        #[cfg(test)] after_sync: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.verify()?;
        journal.controlled()?;
        ensure(event.host == self.host && journal.identity.device == self.dir.identity.device)?;
        let line = event.line()?;
        let month = event.month()?;
        let mut f = journal.open(&month, OFlags::RDWR | OFlags::APPEND | OFlags::CREATE)?;
        super::journal::append_checked(
            &mut f,
            &line,
            |current| {
                self.verify()?;
                journal.controlled()?;
                journal.check_alias(&month)?;
                journal.check_private_file(&month, current)
            },
            || {
                journal.file.sync_all()?;
                #[cfg(test)]
                after_sync()?;
                Ok(())
            },
        )
    }
}

impl Directory {
    fn private(&self) -> Result<()> {
        self.supported_filesystem()?;

        self.verify()?;
        let meta = self.file.metadata()?;
        ensure(meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0)
    }
    /// Only the current user's private, single-link token can be disclosed.
    /// Resolve the fixed suffix under a descriptor, never an arbitrary file.
    pub fn hub_token(&self) -> Result<Zeroizing<String>> {
        self.supported_filesystem()?;
        let owner = rustix::process::geteuid().as_raw();
        let check = |dir: &Self| -> Result<()> {
            let m = dir.file.metadata()?;
            ensure(m.uid() == owner && m.mode() & 0o022 == 0)
        };
        check(self)?;
        let cache = self.child(".cache")?;
        check(&cache)?;
        let provider = cache.child("huggingface")?;
        check(&provider)?;
        let mut file = provider.read("token")?;
        let validate = |file: &File| -> Result<()> {
            provider.verify()?;
            provider.same("token", file)?;
            let m = file.metadata()?;
            ensure(m.uid() == owner && m.mode() & 0o077 == 0 && (1..=1026).contains(&m.len()))
        };
        validate(&file)?;
        let mut value = Zeroizing::new(String::new());
        Read::by_ref(&mut file)
            .take(1027)
            .read_to_string(&mut value)?;
        validate(&file)?;
        ensure(value.len() as u64 == file.metadata()?.len())?;
        Ok(value)
    }
    /// Optional local library organization, never part of a vault or its portable records.
    pub fn organizer(&self) -> Result<Option<(String, Stamp)>> {
        self.read_settings("organizer.json", 1 << 20)
    }
    pub fn local_config(&self) -> Result<Option<String>> {
        Ok(self
            .read_settings("config.toml", 4096)?
            .map(|(text, _)| text))
    }
    pub fn client_config(&self, config: ClientConfig) -> Result<Option<(String, Stamp)>> {
        self.read_settings(config.name(), 1 << 20)
    }
    fn read_settings(&self, name: &str, limit: u64) -> Result<Option<(String, Stamp)>> {
        self.require_local_write()?;
        let file = match self.read(name) {
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Ok(None),
            result => result?,
        };
        let before = Stamp::read(&file)?;
        let meta = file.metadata()?;
        ensure(
            before.len <= limit
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o077 == 0,
        )?;
        let mut text = String::new();
        (&file).take(limit + 1).read_to_string(&mut text)?;
        self.same(name, &file)?;
        self.require_local_write()?;
        ensure(text.len() as u64 == before.len && Stamp::read(&file)? == before)?;
        Ok(Some((text, before)))
    }
    // Once opened, disappearance is a changed record. Callers may treat
    // only initial absence as permission to initialize a new identity.
    fn read_identity<T>(
        &self,
        name: &str,
        file: File,
        limit: u64,
        read: impl FnOnce(&File, u64) -> Result<T>,
    ) -> Result<T> {
        let check = || -> Result<Stamp> {
            self.private()?;
            let stamp = Stamp::read(&file)?;
            let meta = file.metadata()?;
            ensure(
                stamp.len <= limit
                    && meta.uid() == rustix::process::geteuid().as_raw()
                    && meta.mode() & 0o077 == 0,
            )?;
            self.same(name, &file)?;
            Ok(stamp)
        };
        let observed = || {
            check().map_err(|e| {
                if e.0 == io::ErrorKind::NotFound {
                    INVALID
                } else {
                    e
                }
            })
        };
        let before = observed()?;
        // A nested NotFound can mean an optional record is absent. Only
        // report that absence while the enclosing identity is still valid.
        let result = read(&file, before.len);
        ensure(observed()? == before)?;
        result
    }
    pub fn local_id(&self, create: bool) -> Result<uuid::Uuid> {
        self.private()?;
        let file = match self.read("host.id") {
            Err(Failure(io::ErrorKind::NotFound, ..)) if create => {
                let id = uuid::Uuid::now_v7();
                self.put_new("host.id", id.to_string().as_bytes())?;
                self.read("host.id")?
            }
            result => result?,
        };
        self.read_identity("host.id", file, 36, |input, len| {
            ensure(len == 36)?;
            let mut bytes = String::new();
            input.take(37).read_to_string(&mut bytes)?;
            crate::records::id(&bytes).map_err(|_| INVALID)
        })
    }
    pub fn pin(&self, vault: uuid::Uuid, model: uuid::Uuid) -> Result<Option<crate::records::Pin>> {
        self.private()?;
        let name = format!("{vault}-{model}.pin");
        let file = match self.read(&name) {
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Ok(None),
            result => result?,
        };
        self.read_identity(&name, file, 4096, |input, len| {
            let mut buf = Vec::new();
            input.take(4097).read_to_end(&mut buf)?;
            ensure(buf.len() as u64 == len)?;
            let json = crate::records::parse(&buf).map_err(|_| INVALID)?;
            let pin: crate::records::Pin = serde_json::from_value(json).map_err(|_| INVALID)?;
            ensure(pin.vault == vault && pin.model == model)?;
            Ok(Some(pin))
        })
    }
    /// Persist only after independent confirmation by the caller. Never replace a pin.
    pub fn remember(&self, pin: &crate::records::Pin) -> Result<()> {
        self.private()?;
        if let Some(known) = self.pin(pin.vault, pin.model)? {
            return ensure(known == *pin);
        }
        self.remember_new_guarded(pin, || Ok(()))
    }
    /// Authorize publication after syncing the temporary record. This
    /// operation always requires a new pin, even for an identical record.
    pub(crate) fn remember_new_guarded(
        &self,
        pin: &crate::records::Pin,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.private()?;
        ensure(self.pin(pin.vault, pin.model)?.is_none())?;
        let bytes = serde_json::to_vec(pin).map_err(|_| INVALID)?;
        self.put_new_guarded(&format!("{}-{}.pin", pin.vault, pin.model), &bytes, || {
            authorize()?;
            self.private()
        })?;
        ensure(self.pin(pin.vault, pin.model)?.as_ref() == Some(pin))
    }
}

// Explicit unlock also releases a description temporarily inherited across
// a concurrent fork before the child's close-on-exec descriptors disappear.
#[must_use]
pub struct ExclusiveFile(File);
impl ExclusiveFile {
    fn acquire(file: File) -> Result<Self> {
        file.try_lock()
            .map_err(|e| Failure::from(io::Error::from(e)))?;
        Ok(Self(file))
    }
}
impl Drop for ExclusiveFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
impl Directory {
    /// Acquire an independent open description so closing the guard releases
    /// this lock even when the caller retains its parent handle.
    pub(crate) fn creation_lock(&self) -> Result<ExclusiveFile> {
        self.verify()?;
        let lock = File::from(fs::openat(
            &self.file,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        ensure(object(&lock)? == self.identity)?;
        ExclusiveFile::acquire(lock)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
pub struct Stamp {
    pub device: u64,
    pub inode: u64,
    pub len: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}
impl Stamp {
    pub fn read(file: &File) -> Result<Self> {
        let m = file.metadata()?;
        ensure(m.is_file() && m.nlink() == 1)?;
        Ok(Self::from_metadata(&m))
    }
    fn from_metadata(m: &std::fs::Metadata) -> Self {
        Self {
            device: m.dev(),
            inode: m.ino(),
            len: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}

impl Directory {
    #[cfg(target_os = "linux")]
    pub(super) fn single_device_format(&self) -> bool {
        fs::fstatfs(&self.file)
            .is_ok_and(|info| matches!(info.f_type as u64, 0xef53 | exfat::MAGIC))
    }
    #[cfg(target_os = "linux")]
    pub(super) fn writable_hint(&self) -> bool {
        fs::fstatfs(&self.file).is_ok_and(|info| matches!(info.f_type as u64, 0xef53 | 0x58465342))
            && fs::fstatvfs(&self.file)
                .is_ok_and(|info| !info.f_flag.contains(fs::StatVfsMountFlags::RDONLY))
    }
    // Only vault roots and their descriptor-relative descendants may use
    // this mount. A fresh path lookup never inherits that authority.
    pub(crate) fn into_vault(self) -> Self {
        #[cfg(target_os = "linux")]
        {
            let mut dir = self;
            dir.vault_mount = exfat::review(&dir).ok();
            dir
        }
        #[cfg(not(target_os = "linux"))]
        self
    }
    pub(crate) fn controlled(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(id) = self.vault_mount {
            self.verify()?;
            return ensure(exfat::check(self)? == id);
        }
        self.private()
    }
    pub fn require_vault_write(&self) -> Result<()> {
        self.controlled()
    }
    /// Check the mount before creating any vault files. The selected parent
    /// may be a volume root. Only the new subtree needs private permissions.
    pub fn require_vault_mount(&self) -> Result<()> {
        self.verify()?;
        if fs::fstatvfs(&self.file)?
            .f_flag
            .contains(fs::StatVfsMountFlags::RDONLY)
        {
            return Err(Failure::io(io::ErrorKind::ReadOnlyFilesystem));
        }
        let policy = |e: Failure| {
            if e.0 == io::ErrorKind::InvalidData {
                Failure::io(io::ErrorKind::Unsupported)
            } else {
                e
            }
        };
        #[cfg(target_os = "linux")]
        if fs::fstatfs(&self.file)?.f_type as u64 == exfat::MAGIC {
            exfat::review(self).map_err(policy)?;
            return Ok(());
        }
        self.supported_filesystem().map_err(policy)?;
        Ok(())
    }
    pub(crate) fn writer_folder(&self) -> Result<()> {
        let meta = self.file.metadata()?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o777 != 0o700 {
            return Err(Failure::io(io::ErrorKind::PermissionDenied));
        }
        self.controlled()
    }
    pub(crate) fn existing_writer_file(&self, name: &str) -> Result<()> {
        match self.read(name) {
            Ok(file) => self.check_private_file(name, &file),
            Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(()),
            Err(error) => Err(error),
        }
    }
    fn supported_filesystem(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        ensure(self.apple_filesystem()? == b"apfs")?;
        #[cfg(target_os = "linux")]
        ensure(matches!(
            fs::fstatfs(&self.file)?.f_type as u64,
            0xef53 | 0x9123683e | 0x58465342 | 0x794c7630 | 0x01021994
        ))?;
        Ok(())
    }
    /// Read-only generation evidence. Query metadata relative to the held
    /// directory in one pass. Never open, replay or trust the journal here.
    pub(crate) fn journal_stamps(&self) -> Result<Vec<(String, Stamp)>> {
        self.verify()?;
        let before = fs::fstat(&self.file)?;
        let mut files = Vec::new();
        let time = |value: i128| i64::try_from(value).map_err(|_| INVALID);
        for item in fs::Dir::read_from(&self.file)? {
            let item = item?;
            let name = item.file_name().to_str().map_err(|_| INVALID)?;
            if matches!(name, "." | "..") {
                continue;
            }
            ensure(files.len() < 1024 && paths::component(name))?;
            let st = fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
            ensure(
                FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                    && st.st_nlink == 1
                    && st.st_dev == before.st_dev,
            )?;
            files.push((
                name.to_owned(),
                Stamp {
                    device: self.identity.device,
                    inode: st.st_ino,
                    len: st.st_size.try_into().map_err(|_| INVALID)?,
                    modified: (time(st.st_mtime.into())?, time(st.st_mtime_nsec.into())?),
                    changed: (time(st.st_ctime.into())?, time(st.st_ctime_nsec.into())?),
                },
            ));
        }
        let after = fs::fstat(&self.file)?;
        ensure(
            (
                before.st_ctime,
                before.st_ctime_nsec,
                before.st_mtime,
                before.st_mtime_nsec,
            ) == (
                after.st_ctime,
                after.st_ctime_nsec,
                after.st_mtime,
                after.st_mtime_nsec,
            ),
        )?;
        self.verify()?;
        ensure(paths::distinct(files.iter().map(|(n, _)| n.as_str())))?;
        files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(files)
    }
    /// Diagnostic only. Never open an unverified staging folder or grant reuse.
    pub(crate) fn matches_child_inode(&self, name: &str, inode: u64) -> Result<bool> {
        self.verify()?;
        ensure(paths::component(name))?;
        let parent = fs::fstat(&self.file)?;
        let child = fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
        ensure(FileType::from_raw_mode(child.st_mode) == FileType::Directory)?;
        self.verify()?;
        Ok(child.st_dev == parent.st_dev && child.st_ino == inode)
    }
    pub fn entries(&self) -> Result<Vec<(String, bool)>> {
        self.enumerate(false)
    }
    fn enumerate(&self, links: bool) -> Result<Vec<(String, bool)>> {
        self.enumerate_with(links, 100_000, |_| Ok(()))
            .map(|names| names.into_iter().map(|(n, d, ())| (n, d)).collect())
    }
    pub(crate) fn staging_members(&self) -> Result<Vec<(String, bool, Object)>> {
        self.identified_members(1024)
    }
    pub(crate) fn identified_members(&self, limit: usize) -> Result<Vec<(String, bool, Object)>> {
        let parent = fs::fstat(&self.file)?;
        self.enumerate_with(false, limit, |st| {
            ensure(st.st_dev == parent.st_dev)?;
            Ok(Object {
                device: self.identity.device,
                inode: st.st_ino,
            })
        })
    }
    fn enumerate_with<T>(
        &self,
        links: bool,
        limit: usize,
        observe: impl Fn(&fs::Stat) -> Result<T>,
    ) -> Result<Vec<(String, bool, T)>> {
        self.verify()?;
        let mut names = Vec::new();
        for item in fs::Dir::read_from(&self.file)? {
            let item = item?;
            let name = item.file_name().to_str().map_err(|_| INVALID)?;
            if matches!(name, "." | "..") {
                continue;
            }
            ensure(paths::component(name) && names.len() < limit)?;
            let st = fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let is_dir = match FileType::from_raw_mode(st.st_mode) {
                FileType::Directory => true,
                FileType::RegularFile if st.st_nlink == 1 => false,
                FileType::Symlink if links => false,
                _ => return Err(INVALID),
            };
            names.push((name.to_owned(), is_dir, observe(&st)?));
        }
        ensure(paths::distinct(names.iter().map(|(n, ..)| n.as_str())))?;
        names.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        self.verify()?;
        Ok(names)
    }
    pub(crate) fn relative(&self, path: &str, create: bool) -> Result<Self> {
        ensure(paths::valid(path) && path.split('/').count() <= 64)?;
        let mut dir = self.copy_handle()?;
        for part in path.split('/') {
            dir = match dir.child(part) {
                Err(Failure(io::ErrorKind::NotFound, ..)) if create => {
                    dir.controlled()?;
                    dir.mkdir(part)?
                }
                res => res?,
            };
        }
        Ok(dir)
    }
    pub(crate) fn parent_of<'a>(&self, path: &'a str, create: bool) -> Result<(Self, &'a str)> {
        ensure(paths::valid(path))?;
        match path.rsplit_once('/') {
            Some((p, n)) => Ok((self.relative(p, create)?, n)),
            None => Ok((self.copy_handle()?, path)),
        }
    }
    pub fn read_path(&self, path: &str) -> Result<File> {
        let (p, n) = self.parent_of(path, false)?;
        p.read(n)
    }
    pub(crate) fn fresh(&self, name: &str) -> Result<File> {
        self.controlled()?;
        self.open(name, OFlags::RDWR | OFlags::CREATE | OFlags::EXCL)
    }
    pub(crate) fn finish(&self, name: &str, mut file: File) -> Result<()> {
        file.flush()?;
        file.sync_all()?;
        self.verify()?;
        self.same(name, &file)?;
        self.file.sync_all()?;
        Ok(())
    }
    pub(crate) fn scratch(&self) -> Result<File> {
        let name = super::temporary()?;
        let file = self.fresh(&name)?;
        fs::unlinkat(&self.file, &name, AtFlags::empty())?;
        ensure(file.metadata()?.nlink() == 0)?;
        Ok(file)
    }
    /// Copy exactly the reviewed byte count into a private, new data file.
    /// Never propagate executable bits or source metadata.
    pub fn copy_private_data(
        &self,
        path: &str,
        source: File,
        size: u64,
        expected: &str,
    ) -> Result<()> {
        self.copy_private_data_guarded(path, source, size, expected, &|| Ok(()))
    }
    pub fn copy_private_data_guarded(
        &self,
        path: &str,
        source: File,
        size: u64,
        expected: &str,
        guard: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        guard()?;
        self.controlled()?;
        ensure(Stamp::read(&source)?.len == size)?;
        let mut remaining = size;
        let mut until_check = 0u64;
        self.copy_tracked(path, source, expected, |bytes| {
            if until_check < bytes {
                guard()?;
                if self.available()?.1 < remaining.saturating_add(2 << 30) {
                    return Err(Failure::io(io::ErrorKind::StorageFull));
                }
                until_check = 8 << 20;
            }
            until_check = until_check.checked_sub(bytes).ok_or(INVALID)?;
            remaining = remaining.checked_sub(bytes).ok_or(INVALID)?;
            Ok(())
        })?;
        ensure(remaining == 0)?;
        guard()
    }
    pub fn require_private_data(&self, name: &str) -> Result<()> {
        self.controlled()?;
        self.check_private_file(name, &self.read(name)?)
    }
    pub(super) fn check_private_file(&self, name: &str, file: &File) -> Result<()> {
        let meta = file.metadata()?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o7777 != 0o600 {
            return Err(Failure::io(io::ErrorKind::PermissionDenied));
        }
        self.same(name, file)
    }
    pub(crate) fn copy_tracked(
        &self,
        path: &str,
        source: File,
        expected: &str,
        transferred: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let stamp = Stamp::read(&source)?;
        self.copy_payload(path, source, stamp, stamp.len, expected, transferred)
    }
    pub(crate) fn copy_payload(
        &self,
        path: &str,
        source: File,
        stamp: Stamp,
        length: u64,
        expected: &str,
        transferred: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        ensure(length <= stamp.len && Stamp::read(&source)? == stamp)?;
        let (p, name) = self.parent_of(path, true)?;
        let mut dst = p.fresh(name)?;
        Self::copy_bytes(source, &mut dst, stamp, length, expected, transferred)?;
        p.finish(name, dst)
    }
    fn copy_into(
        source: File,
        dst: &mut File,
        stamp: Stamp,
        expected: &str,
        transferred: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        Self::copy_bytes(source, dst, stamp, stamp.len, expected, transferred)
    }
    fn copy_bytes(
        mut source: File,
        dst: &mut File,
        stamp: Stamp,
        mut left: u64,
        expected: &str,
        mut transferred: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        let mut sha = Sha256::new();
        let mut buf = [0u8; 65536];
        while left != 0 {
            let n = left.min(buf.len() as u64);
            let part = buf.get_mut(..n as usize).ok_or(INVALID)?;
            source.read_exact(part)?;
            transferred(n)?;
            sha.update(&*part);
            dst.write_all(part)?;
            left -= n;
        }
        ensure(
            Stamp::read(&source)? == stamp
                && crate::records::hex_digest(sha.finalize().into()) == expected,
        )
    }
    /// Resume only a matching private file at its exact end. Never seek
    /// into an existing prefix, even if the file grows during approval.
    pub(crate) fn append_payload(
        &self,
        path: &str,
        old: Stamp,
        bytes: &[u8],
        verify: impl Fn() -> Result<()>,
    ) -> Result<Stamp> {
        ensure(!bytes.is_empty() && bytes.len() <= 8 << 20)?;
        let (parent, name) = self.parent_of(path, false)?;
        parent.controlled()?;
        let mut lock = ExclusiveFile::acquire(parent.open(name, OFlags::WRONLY | OFlags::APPEND)?)?;
        let f = &mut lock.0;
        let size = old.len.checked_add(bytes.len() as u64).ok_or(INVALID)?;
        let (unit, free) = parent.available()?;
        super::space([bytes.len() as u64], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        verify()?;
        parent.controlled()?;
        parent.check_private_file(name, f)?;
        ensure(Stamp::read(f)? == old)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        parent.file.sync_all()?;
        parent.controlled()?;
        parent.check_private_file(name, f)?;
        let result = Stamp::read(f)?;
        ensure(result.len == size)?;
        verify()?;
        Ok(result)
    }
    /// Recheck a zero-filled gap under the file lock. No matching block
    /// outside this range is rewritten, even when the file is already full.
    pub(crate) fn fill_gap(
        &self,
        path: &str,
        old: Stamp,
        offset: u64,
        bytes: &[u8],
        verify: impl Fn() -> Result<()>,
    ) -> Result<Stamp> {
        use std::os::unix::fs::FileExt;
        ensure(!bytes.is_empty() && bytes.len() <= 8 << 20)?;
        let end = offset.checked_add(bytes.len() as u64).ok_or(INVALID)?;
        let (parent, name) = self.parent_of(path, false)?;
        parent.controlled()?;
        let lock = ExclusiveFile::acquire(parent.open(name, OFlags::RDWR)?)?;
        let f = &lock.0;
        ensure(Stamp::read(f)? == old)?;
        let mut at = offset;
        let mut buf = [0; 65536];
        while at < old.len.min(end) {
            let n = (old.len.min(end) - at).min(buf.len() as u64);
            let part = buf.get_mut(..n as usize).ok_or(INVALID)?;
            f.read_exact_at(part, at)?;
            ensure(part.iter().all(|b| *b == 0))?;
            at += n;
        }
        let (unit, free) = parent.available()?;
        super::space([bytes.len() as u64], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        verify()?;
        parent.controlled()?;
        parent.check_private_file(name, f)?;
        ensure(Stamp::read(f)? == old)?;
        f.write_all_at(bytes, offset)?;
        f.sync_all()?;
        parent.file.sync_all()?;
        parent.controlled()?;
        parent.check_private_file(name, f)?;
        let result = Stamp::read(f)?;
        ensure(result.len == old.len.max(end))?;
        verify()?;
        Ok(result)
    }

    pub(crate) fn patch(
        &self,
        path: &str,
        old: Option<Stamp>,
        offset: u64,
        bytes: &[u8],
    ) -> Result<Stamp> {
        use std::os::unix::fs::FileExt;
        let (p, name) = self.parent_of(path, old.is_none())?;
        p.controlled()?;
        let f = match old {
            Some(stamp) => {
                let f = p.open(name, OFlags::RDWR)?;
                ensure(Stamp::read(&f)? == stamp)?;
                f
            }
            None => p.fresh(name)?,
        };
        let locked = ExclusiveFile::acquire(f)?;
        let f = &locked.0;
        let m = f.metadata()?;
        ensure(m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0)?;
        p.verify()?;
        p.same(name, f)?;
        f.write_all_at(bytes, offset)?;
        f.sync_all()?;
        p.same(name, f)?;
        p.file.sync_all()?;
        Stamp::read(f)
    }
}

impl Directory {
    #[cfg(target_os = "macos")]
    pub(crate) fn direct_child_of(&self, root: &Directory) -> Result<()> {
        let (parent, _) = self.parent.as_ref().ok_or(INVALID)?;
        ensure(parent.identity() == root.identity())?;
        root.verify()?;
        self.controlled()
    }

    pub(crate) fn belongs_to(&self, root: &Directory) -> Result<()> {
        self.controlled()?;
        if self.identity == root.identity {
            return root.verify();
        }
        self.parent.as_ref().ok_or(INVALID)?.0.belongs_to(root)
    }
    pub(crate) fn save_patch(file: &mut File, path: &str, offset: u64, bytes: &[u8]) -> Result<()> {
        let len = u16::try_from(path.len()).map_err(|_| INVALID)?;
        let n = u32::try_from(bytes.len()).map_err(|_| INVALID)?;
        file.write_all(&len.to_le_bytes())?;
        file.write_all(path.as_bytes())?;
        file.write_all(&offset.to_le_bytes())?;
        file.write_all(&n.to_le_bytes())?;
        file.write_all(super::patch_hash(path, offset, bytes).as_bytes())?;
        file.write_all(bytes)?;
        Ok(())
    }
    pub(crate) fn swap_verified(
        &self,
        name: &str,
        file: File,
        old: Option<Stamp>,
        expected: &str,
        guard: impl Fn() -> Result<()>,
    ) -> Result<()> {
        use io::Seek;
        self.controlled()?;
        ensure(paths::component(name))?;
        let prior = old
            .map(|stamp| -> Result<_> {
                let file = self.read(name)?;
                ensure(Stamp::read(&file)? == stamp)?;
                Ok((file, stamp))
            })
            .transpose()?;
        let mut input = file;
        input.rewind()?;
        let tmp = super::temporary()?;
        let mut out = self.fresh(&tmp)?;
        let mut verified = None;
        let result = (|| -> Result<()> {
            self.check_private_file(&tmp, &out)?;
            io::copy(&mut input, &mut out)?;
            self.finish(&tmp, out.try_clone()?)?;
            let stamp = Stamp::read(&out)?;
            ensure(crate::disk::checked_digest(out.try_clone()?, stamp)? == expected)?;
            verified = Some(stamp);
            guard()?;
            self.controlled()?;
            self.check_private_file(&tmp, &out)?;
            ensure(Stamp::read(&out)? == stamp)?;
            if let Some((file, original)) = prior {
                self.same(name, &file)?;
                ensure(Stamp::read(&file)? == original)?;
                fs::renameat(&self.file, &tmp, &self.file, name)?;
            } else {
                fs::renameat_with(&self.file, &tmp, &self.file, name, RenameFlags::NOREPLACE)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            // A refused commit must not strand an unexpected inventory member.
            // Only the exact sibling we still hold is ours to remove.
            if self.controlled().is_ok()
                && self.check_private_file(&tmp, &out).is_ok()
                && verified.is_none_or(|stamp| Stamp::read(&out) == Ok(stamp))
            {
                fs::unlinkat(&self.file, &tmp, AtFlags::empty())?;
                self.file.sync_all()?;
            }
            return Err(error);
        }
        self.file.sync_all()?;
        self.check_private_file(name, &out)?;
        let stamp = Stamp::read(&out)?;
        ensure(crate::disk::checked_digest(out.try_clone()?, stamp)? == expected)?;
        self.same(name, &out)
    }
}

/// One private job subdirectory per file. The exclusive part lock also
/// serialises sidecar replacement. Never open a path supplied by the sidecar.
pub struct Part<'a> {
    dir: &'a Directory,
    file: ExclusiveFile,
    stamp: Stamp,
    record: Option<(File, Stamp)>,
}
const SIDECAR: &str = "data.part.json";
impl Directory {
    fn checkpoint_file(&self) -> Result<Option<(File, Stamp)>> {
        let file = match self.read(SIDECAR) {
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Ok(None),
            r => r?,
        };
        self.check_private_file(SIDECAR, &file)?;
        let stamp = Stamp::read(&file)?;
        ensure(stamp.len <= 16 << 20)?;
        Ok(Some((file, stamp)))
    }
    pub fn part(&self) -> Result<Part<'_>> {
        self.controlled()?;
        let file = self.open("data.part", OFlags::RDWR | OFlags::CREATE)?;
        let file = ExclusiveFile::acquire(file)?;
        let stamp = Stamp::read(&file.0)?;
        self.file.sync_all()?;
        let part = Part {
            dir: self,
            file,
            stamp,
            record: self.checkpoint_file()?,
        };
        part.verify()?;
        Ok(part)
    }
}
impl Part<'_> {
    fn verify(&self) -> Result<()> {
        self.dir.controlled()?;
        self.dir.check_private_file("data.part", &self.file.0)?;
        ensure(Stamp::read(&self.file.0)? == self.stamp)?;
        if let Some((file, stamp)) = &self.record {
            self.dir.check_private_file(SIDECAR, file)?;
            ensure(Stamp::read(file)? == *stamp)
        } else {
            ensure(self.dir.checkpoint_file()?.is_none())
        }
    }
    /// Capture only the checkpoint held by this locked transfer.
    pub fn checkpoint_stamp(&self) -> Result<Option<Stamp>> {
        self.verify()?;
        Ok(self.record.as_ref().map(|(_, stamp)| *stamp))
    }
    pub fn stored_len(&self) -> Result<u64> {
        self.verify()?;
        Ok(self.stamp.len)
    }
    pub fn sidecar(&self) -> Result<Option<Vec<u8>>> {
        use std::os::unix::fs::FileExt;
        self.verify()?;
        let Some((file, stamp)) = &self.record else {
            return Ok(None);
        };
        let mut buf = vec![0; stamp.len as usize];
        file.read_exact_at(&mut buf, 0)?;
        self.verify()?;
        Ok(Some(buf))
    }
    pub fn read(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        use std::os::unix::fs::FileExt;
        self.verify()?;
        self.file.0.read_exact_at(buf, offset)?;
        self.verify()
    }
    pub fn commit(&mut self, offset: u64, bytes: &[u8], checkpoint: &[u8]) -> Result<()> {
        use std::os::unix::fs::FileExt;
        self.verify()?;
        ensure(bytes.len() <= 8 << 20 && checkpoint.len() <= 16 << 20)?;
        let (unit, free) = self.dir.available()?;
        super::space(
            [bytes.len() as u64, checkpoint.len() as u64],
            unit,
            free,
            false,
        )
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let end = offset.checked_add(bytes.len() as u64).ok_or(INVALID)?;
        ensure(offset <= self.stamp.len)?;
        self.verify()?;
        self.file.0.write_all_at(bytes, offset)?;
        #[cfg(test)]
        part_crash("written");
        self.file.0.sync_all()?;
        #[cfg(test)]
        part_crash("synced");
        let stamp = Stamp::read(&self.file.0)?;
        ensure(stamp.len == self.stamp.len.max(end))?;
        self.stamp = stamp;
        self.verify()?;
        super::install_guarded(
            &self.dir.file,
            SIDECAR,
            checkpoint,
            self.record.is_some(),
            |_| {},
            || self.verify(),
        )?;
        self.record = self.dir.checkpoint_file()?;
        ensure(self.sidecar()?.as_deref() == Some(checkpoint))?;
        #[cfg(test)]
        part_crash("checkpoint");
        Ok(())
    }
}
#[cfg(test)]
fn part_crash(point: &str) {
    if std::env::var("RLQ_TEST_PART_CRASH").as_deref() == Ok(point) {
        std::process::exit(78)
    }
}

impl Directory {
    /// Traverse from the filesystem root without following any symlink.
    /// Treat the selected directory as the volume boundary for later operations.
    pub fn absolute(path: &std::path::Path) -> Result<Self> {
        use std::path::Component;
        ensure(path.is_absolute() && path.components().count() <= 64)?;
        let mut file = File::open("/")?;
        for item in path.components() {
            let name = match item {
                Component::RootDir => continue,
                Component::Normal(s) => s.to_str().ok_or(INVALID)?,
                _ => return Err(INVALID),
            };
            ensure(paths::component(name))?;
            file = File::from(fs::openat(
                &file,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
        }
        Self::trusted(file)
    }
    pub fn require_local_write(&self) -> Result<()> {
        self.private()
    }
}

impl Directory {
    /// Interpret a cache link as an object ID. Never follow the link itself.
    pub fn snapshot_objects(
        &self,
        commit: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        fn walk(
            dir: &Directory,
            root: &str,
            path: &str,
            depth: usize,
            out: &mut std::collections::BTreeMap<String, String>,
        ) -> Result<()> {
            ensure(depth <= 64)?;
            for (name, folder) in dir.enumerate(true)? {
                let logical = format!("{path}{name}");
                ensure(out.len() < 65536 && paths::valid(&logical))?;
                if folder {
                    walk(
                        &dir.child(&name)?,
                        root,
                        &format!("{logical}/"),
                        depth + 1,
                        out,
                    )?;
                    continue;
                }
                let stat = fs::statat(&dir.file, &name, AtFlags::SYMLINK_NOFOLLOW)?;
                let origin = if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
                    let link = fs::readlinkat(&dir.file, &name, Vec::new())?;
                    let prefix = format!("{}blobs/", "../".repeat(depth + 2));
                    let hash = link
                        .to_str()
                        .map_err(|_| INVALID)?
                        .strip_prefix(&prefix)
                        .ok_or(INVALID)?;
                    ensure(
                        matches!(hash.len(), 40 | 64)
                            && hash
                                .bytes()
                                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                    )?;
                    format!("blobs/{hash}")
                } else {
                    format!("{root}/{logical}")
                };
                out.insert(logical, origin);
            }
            Ok(())
        }
        ensure(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let root = format!("snapshots/{commit}");
        let mut out = std::collections::BTreeMap::new();
        walk(&self.relative(&root, false)?, &root, "", 0, &mut out)?;
        Ok(out)
    }
}

impl Directory {
    pub(crate) fn record_fault(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure(name.ends_with(".fault"))?;
        self.write_local_record(name, bytes)
    }
    pub(crate) fn record_pass(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure(name.ends_with(".pass"))?;
        self.write_local_record(name, bytes)
    }
    pub(crate) fn scan_progress(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure(name.ends_with(".scan"))?;
        self.write_local_record(name, bytes)
    }
    pub(crate) fn finish_discard(
        &self,
        name: &str,
        expected: Stamp,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<()> {
        ensure(
            paths::component(name) && name.starts_with("discard-") && name.ends_with(".pending"),
        )?;
        let check = || {
            authorize()?;
            self.controlled()?;
            let file = self.read(name)?;
            self.check_private_file(name, &file)?;
            ensure(Stamp::read(&file)? == expected)
        };
        check()?;
        super::install_guarded(&self.file, name, b"done", true, |_| {}, check)?;
        self.verify()
    }
    pub(crate) fn publication(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure(name.ends_with(".pending"))?;
        self.write_local_record(name, bytes)
    }
    fn write_local_record(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.controlled()?;
        ensure(paths::component(name) && bytes.len() <= 4096)?;
        let replace = match self.read(name) {
            Ok(_) => true,
            Err(Failure(io::ErrorKind::NotFound, ..)) => false,
            Err(e) => return Err(e),
        };
        install_named(&self.file, name, bytes, replace, |_| {})
    }
}

/// One-shot input for an uncommitted archive. No offset may be skipped or
/// repeated. Reopen only after sync, then compare an independent digest.
pub struct Incoming {
    dir: Directory,
    name: String,
    file: File,
    position: u64,
    size: u64,
}
impl Directory {
    pub fn incoming(&self, size: u64) -> Result<Incoming> {
        self.private_member("data.part", size)
    }
    /// Write one reviewed regular file below a private staging root.
    /// Archive permissions and special file types are never propagated.
    pub fn private_member(&self, path: &str, size: u64) -> Result<Incoming> {
        self.controlled()?;
        let (unit, free) = self.available()?;
        super::space([size], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let (dir, name) = self.parent_of(path, true)?;
        let file = dir.fresh(name)?;
        Ok(Incoming {
            dir,
            name: name.to_owned(),
            file,
            position: 0,
            size,
        })
    }
}
impl Incoming {
    pub fn append(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        let end = offset.checked_add(bytes.len() as u64).ok_or(INVALID)?;
        ensure(offset == self.position && end <= self.size && !bytes.is_empty())?;
        let (unit, free) = self.dir.available()?;
        super::space([bytes.len() as u64], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        self.dir.controlled()?;
        self.dir.check_private_file(&self.name, &self.file)?;
        self.file.write_all(bytes)?;
        self.position = end;
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        ensure(self.position == self.size && self.file.metadata()?.len() == self.size)?;
        self.dir.check_private_file(&self.name, &self.file)?;
        self.dir.finish(&self.name, self.file)?;
        self.dir.require_private_data(&self.name)
    }
}

/// A private tree must contain only the exact authenticated files and
/// directories leading to them. No recursive path deletion or link following.
impl Directory {
    pub(crate) fn checked_tree(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
    ) -> Result<()> {
        self.check_tree(files, false)
    }
    /// New data files must have the exact private mode used at creation.
    /// Other trees can include reviewed executable programs.
    pub(crate) fn checked_data_tree(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
    ) -> Result<()> {
        self.check_tree(files, true)
    }
    fn check_tree(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        data_only: bool,
    ) -> Result<()> {
        let mut dirs = std::collections::BTreeSet::new();
        for path in files.keys() {
            let mut part = path.as_str();
            while let Some((prefix, _)) = part.rsplit_once('/') {
                dirs.insert(prefix);
                part = prefix;
            }
        }
        fn check(
            dir: &Directory,
            prefix: &str,
            files: &std::collections::BTreeMap<String, Stamp>,
            dirs: &std::collections::BTreeSet<&str>,
            data_only: bool,
        ) -> Result<usize> {
            dir.controlled()?;
            let mut seen = 0;
            for (name, folder) in dir.entries()? {
                let path = format!("{prefix}{name}");
                if folder {
                    ensure(dirs.contains(path.as_str()))?;
                    seen += check(
                        &dir.child(&name)?,
                        &format!("{path}/"),
                        files,
                        dirs,
                        data_only,
                    )?;
                } else {
                    let file = dir.read(&name)?;
                    let meta = file.metadata()?;
                    ensure(
                        meta.uid() == rustix::process::geteuid().as_raw()
                            && meta.mode() & 0o077 == 0
                            && (!data_only || meta.mode() & 0o7777 == 0o600),
                    )?;
                    ensure(files.get(&path) == Some(&Stamp::read(&file)?))?;
                    seen += 1;
                }
            }
            Ok(seen)
        }
        ensure(!files.is_empty() && check(self, "", files, &dirs, data_only)? == files.len())
    }

    pub(crate) fn completed_transfer_root(&self, staging: Object, hub: bool) -> Result<()> {
        let (parent, name) = self.parent.as_ref().ok_or(INVALID)?;
        ensure(
            parent.identity() == staging
                && if hub {
                    name.strip_prefix("transfer-")
                        .is_some_and(|s| crate::records::hex(s, 64))
                } else {
                    name.starts_with("web-")
                },
        )?;
        self.verify()
    }

    pub(crate) fn unlink_checked(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.unlink_checked_with(files, |_| verify())
    }
    fn unlink_checked_with(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        verify: impl Fn(Option<&str>) -> Result<()>,
    ) -> Result<()> {
        self.checked_tree(files)?;
        let mut dirs = std::collections::BTreeMap::new();
        for path in files.keys() {
            let mut part = path.as_str();
            while let Some((prefix, _)) = part.rsplit_once('/') {
                if !dirs.contains_key(prefix) {
                    dirs.insert(prefix.to_owned(), self.relative(prefix, false)?.identity());
                }
                part = prefix;
            }
        }
        self.unlink_reviewed(files, &dirs, verify)
    }

    // Only called after validating the full remaining membership, including
    // empty directories left by an interrupted unlink.
    pub(crate) fn unlink_reviewed(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        dirs: &std::collections::BTreeMap<String, Object>,
        verify: impl Fn(Option<&str>) -> Result<()>,
    ) -> Result<()> {
        ensure(files.keys().all(|path| paths::valid(path)))?;
        self.unlink_members(files, dirs, &verify, |path| self.relative(path, false))?;
        verify(None)?;
        self.unlink_empty()
    }
    fn unlink_members(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        dirs: &std::collections::BTreeMap<String, Object>,
        verify: impl Fn(Option<&str>) -> Result<()>,
        open_dir: impl Fn(&str) -> Result<Directory>,
    ) -> Result<()> {
        for (path, stamp) in files {
            let (parent, name) = match path.rsplit_once('/') {
                Some((prefix, name)) => (open_dir(prefix)?, name),
                None => (self.copy_handle()?, path.as_str()),
            };
            let file = parent.read(name)?;
            parent.controlled()?;
            verify(Some(path))?;
            ensure(Stamp::read(&file)? == *stamp)?;
            parent.same(name, &file)?;
            fs::unlinkat(&parent.file, name, AtFlags::empty())?;
            parent.file.sync_all()?;
        }
        for (path, identity) in dirs.iter().rev() {
            verify(None)?;
            let dir = open_dir(path)?;
            ensure(dir.identity() == *identity)?;
            dir.unlink_empty()?;
        }
        Ok(())
    }
    fn unlink_empty(&self) -> Result<()> {
        let (parent, name) = self.parent.as_ref().ok_or(INVALID)?;
        parent.controlled()?;
        self.controlled()?;
        ensure(self.entries()?.is_empty())?;
        parent.same(name, &self.file)?;
        fs::unlinkat(&parent.file, name.as_str(), AtFlags::REMOVEDIR)?;
        parent.file.sync_all()?;
        Ok(())
    }
}

impl Writer<'_> {
    /// The private accounting record is replaceable only while the caller
    /// holds the per-user writer. No caller-selected path is accepted.
    pub fn save_usage(
        &self,
        expected: Option<Stamp>,
        data: &[u8],
        profile: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.save_private_record("usage.json", expected, data, profile)
            .map(drop)
    }

    pub fn save_organizer(&self, expected: Option<Stamp>, data: &[u8]) -> Result<()> {
        ensure(data.len() <= 1 << 20)?;
        self.dir.require_local_write()?;
        self.dir.check_alias("organizer.json")?;
        self.save_private_record("organizer.json", expected, data, || {
            self.dir.verify()?;
            self.dir.require_local_write()
        })
        .map(drop)
    }

    pub fn catalogue_revision(&self, local: &Directory) -> Result<Option<Stamp>> {
        self.verify()?;
        local.require_local_write()?;
        ensure(self.dir.identity() == local.identity())?;
        let stamp = match local.read("drives.json") {
            Ok(file) => {
                local.check_private_file("drives.json", &file)?;
                Some(Stamp::read(&file)?)
            }
            Err(Failure(io::ErrorKind::NotFound, ..)) => None,
            Err(e) => return Err(e),
        };
        self.verify()?;
        Ok(stamp)
    }

    pub fn save_catalogue_checked(
        &self,
        expected: Option<Stamp>,
        data: &[u8],
        profile: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.publish_catalogue(expected, data, profile).map(drop)
    }

    /// Return the stamp of the original held publication, never a later reopen.
    pub fn publish_catalogue(
        &self,
        expected: Option<Stamp>,
        data: &[u8],
        profile: impl Fn() -> Result<()>,
    ) -> Result<Stamp> {
        self.dir.require_local_write()?;
        self.save_private_record("drives.json", expected, data, profile)
    }

    fn save_private_record(
        &self,
        name: &str,
        expected: Option<Stamp>,
        data: &[u8],
        profile: impl Fn() -> Result<()>,
    ) -> Result<Stamp> {
        let check = || {
            self.verify()?;
            self.dir.check_alias(name)
        };
        let verify = || {
            check()?;
            profile()?;
            check()?;
            let current = match self.dir.read(name) {
                Ok(file) => {
                    self.dir.check_private_file(name, &file)?;
                    Some(Stamp::read(&file)?)
                }
                Err(Failure(io::ErrorKind::NotFound, ..)) => None,
                Err(e) => return Err(e),
            };
            ensure(current == expected)
        };
        verify()?;
        super::install_checked(
            &self.dir.file,
            name,
            data,
            expected.is_some(),
            |_| {},
            verify,
            |step| {
                if step == super::Step::ParentSynced {
                    check()?;
                    profile()?;
                }
                check()
            },
        )
    }

    pub fn save_config(&self, expected: Option<&str>, text: &str) -> Result<()> {
        ensure(text.len() <= 4096)?;
        let check = || {
            self.verify()?;
            self.dir.require_local_write()?;
            self.dir.check_alias("config.toml")
        };
        let review = || {
            check()?;
            ensure(self.dir.local_config()?.as_deref() == expected)
        };
        review()?;
        super::install_checked(
            &self.dir.file,
            "config.toml",
            text.as_bytes(),
            expected.is_some(),
            |_| {},
            review,
            |_| check(),
        )?;
        ensure(self.dir.local_config()?.as_deref() == Some(text))?;
        check()
    }
}

/// Private orchestration records never share the portable signing identity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AgentRecord {
    Request,
    Approved,
    Declined,
    Claimed,
    Started,
    Decision,
    Outcome,
    Checking,
    Repairing,
    TransferGate,
    Measured,
    Progress,
    Comparison,
}
impl AgentRecord {
    fn domain(self) -> &'static [u8] {
        match self {
            Self::Comparison => b"rlq-comparison-receipt-v1\0",
            _ => b"rlq-agent-v1\0",
        }
    }
    fn name(self, id: uuid::Uuid) -> String {
        let kind = match self {
            Self::Request => "request",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::Claimed => "claimed",
            Self::Started => "started",
            Self::Decision => "decision",
            Self::Outcome => "outcome",
            Self::Checking => "checking",
            Self::Repairing => "repairing",
            Self::TransferGate => "transfer-gate",
            Self::Measured => "measured",
            Self::Progress => "progress",
            Self::Comparison => return format!("comparison-{id}.receipt"),
        };
        format!("agent-{id}.{kind}")
    }
}
impl Directory {
    /// Directory stamps are transient approval evidence. Moving the same
    /// report through trash must invalidate an outstanding review.
    pub fn comparison_stamp(&self) -> Result<Stamp> {
        self.private()?;
        let stamp = Stamp::from_metadata(&self.file.metadata()?);
        self.verify()?;
        Ok(stamp)
    }
    /// Only a previously retired comparison can be purged. The caller
    /// refreshes its authority before each unlink and final directory removal.
    pub fn purge_comparison(
        &self,
        files: &std::collections::BTreeMap<String, Stamp>,
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let (parent, name) = self.parent.as_ref().ok_or(INVALID)?;
        let id = name.strip_prefix(".purging-comparison-").ok_or(INVALID)?;
        crate::records::id(id).map_err(|_| INVALID)?;
        ensure(
            files
                .keys()
                .all(|n| matches!(n.as_str(), "report.json" | "report.html")),
        )?;
        parent.private()?;
        self.private()?;
        // An interruption can leave only the authenticated empty folder.
        // Never relax the nonempty invariant for other checked trees.
        if files.is_empty() {
            ensure(self.entries()?.is_empty())?;
            verify()?;
            parent.private()?;
            self.private()?;
            return self.unlink_empty();
        }
        self.checked_data_tree(files)?;
        self.unlink_checked(files, || {
            verify()?;
            parent.private()?;
            self.private()
        })
    }
    fn with_agent_key<T>(
        &self,
        create: bool,
        use_key: impl FnOnce(&ed25519_dalek::SigningKey) -> Result<T>,
    ) -> Result<T> {
        self.require_local_write()?;
        let mut secret = Zeroizing::new([0; 32]);
        let name = "agent-signing.key";
        let file = match self.read(name) {
            Err(Failure(io::ErrorKind::NotFound, ..)) if create => {
                getrandom::fill(secret.as_mut()).map_err(|_| INVALID)?;
                self.put_new(name, secret.as_ref())?;
                self.read(name)?
            }
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Err(INVALID),
            result => result?,
        };
        self.read_identity(name, file, 32, |mut input, len| {
            ensure(len == 32)?;
            input.read_exact(secret.as_mut())?;
            use_key(&ed25519_dalek::SigningKey::from_bytes(&secret))
        })
    }
    pub fn agent_put(&self, id: uuid::Uuid, kind: AgentRecord, body: &[u8]) -> Result<()> {
        use ed25519_dalek::Signer;
        ensure(!body.is_empty() && body.len() <= 16 << 20)?;
        let name = kind.name(id);
        let signed = [kind.domain(), name.as_bytes(), b"\0", body].concat();
        let signature = self.with_agent_key(
            matches!(kind, AgentRecord::Request | AgentRecord::Comparison),
            |key| Ok(key.sign(&signed).to_bytes()),
        )?;
        let data = [signature.as_slice(), body].concat();
        if kind == AgentRecord::Progress {
            self.verify()?;
            let replace = match self.read(&name) {
                Ok(_) => true,
                Err(Failure(io::ErrorKind::NotFound, ..)) => false,
                Err(e) => return Err(e),
            };
            install_named(&self.file, &name, &data, replace, |_| {})?;
            self.verify()
        } else {
            self.put_new(&name, &data)
        }
    }
    pub fn agent_read(&self, id: uuid::Uuid, kind: AgentRecord) -> Result<Vec<u8>> {
        let name = kind.name(id);
        self.with_agent_key(false, |key| {
            self.read_identity(
                &name,
                self.read(&name)?,
                (16 << 20) + 64,
                |mut file, len| {
                    ensure(len >= 65)?;
                    let mut signature = [0; 64];
                    file.read_exact(&mut signature)?;
                    let mut body = vec![];
                    file.take(len - 64).read_to_end(&mut body)?;
                    ensure(body.len() as u64 + 64 == len)?;
                    let signed = [kind.domain(), name.as_bytes(), b"\0", &body].concat();
                    key.verifying_key()
                        .verify_strict(&signed, &ed25519_dalek::Signature::from_bytes(&signature))
                        .map_err(|_| INVALID)?;
                    Ok(body)
                },
            )
        })
    }
}

/// A locked descriptor is authoritative only while its original claim
/// remains at the approved private name.
#[must_use]
pub struct WorkerLease {
    lock: ExclusiveFile,
    id: uuid::Uuid,
    stamp: Stamp,
    profile: Object,
    rejected: std::sync::OnceLock<()>,
    started: std::sync::OnceLock<(File, Stamp)>,
    applying: std::sync::OnceLock<(File, Stamp)>,
}
impl WorkerLease {
    fn bind(
        &self,
        dir: &Directory,
        kind: AgentRecord,
        body: &[u8],
        held: &std::sync::OnceLock<(File, Stamp)>,
    ) -> Result<()> {
        self.verify(dir)?;
        dir.agent_put(self.id, kind, body)?;
        let file = dir.read(&kind.name(self.id))?;
        let stamp = Stamp::read(&file)?;
        ensure(dir.agent_read(self.id, kind)? == body)?;
        held.set((file, stamp)).map_err(|_| INVALID)?;
        self.verify(dir)
    }
    pub fn begin_apply(&self, dir: &Directory) -> Result<()> {
        ensure(self.started.get().is_some() && self.applying.get().is_none())?;
        self.bind(dir, AgentRecord::Decision, b"applying", &self.applying)
    }
    pub fn verify(&self, dir: &Directory) -> Result<()> {
        // A callback may already have received bytes when it loses the
        // profile. Neither the monitor nor the worker may later settle a
        // partial measurement just because the original name returned.
        ensure(self.rejected.get().is_none())?;
        if let Err(error) = self.inspect(dir) {
            let _ = self.rejected.set(());
            return Err(error);
        }
        ensure(self.rejected.get().is_none())
    }
    fn inspect(&self, dir: &Directory) -> Result<()> {
        dir.private()?;
        dir.check_private_file(&AgentRecord::Claimed.name(self.id), &self.lock.0)?;
        for (kind, held) in [
            (AgentRecord::Started, &self.started),
            (AgentRecord::Decision, &self.applying),
        ] {
            if let Some((file, stamp)) = held.get() {
                dir.check_private_file(&kind.name(self.id), file)?;
                ensure(Stamp::read(file)? == *stamp)?;
            }
        }
        ensure(dir.identity() == self.profile && Stamp::read(&self.lock.0)? == self.stamp)
    }
}

// Only the private pipe carries this proof. Bind the same observed file
// to the signed start record so status and accounting can check it too.
impl Directory {
    fn claim_binding(&self, stamp: Stamp) -> Result<Vec<u8>> {
        serde_json::to_vec(&("rlq-worker-v2", self.identity(), stamp)).map_err(|_| INVALID)
    }
    fn launch_message(&self, id: uuid::Uuid, file: &File, stamp: Stamp) -> Result<Vec<u8>> {
        let claim = self.agent_read(id, AgentRecord::Claimed)?;
        self.check_private_file(&AgentRecord::Claimed.name(id), file)?;
        ensure(Stamp::read(file)? == stamp)?;
        let binding = self.claim_binding(stamp)?;
        Ok([
            b"rlq-agent-launch-v2\0".as_slice(),
            id.as_bytes(),
            &binding,
            b"\0",
            &claim,
        ]
        .concat())
    }
    pub fn launch_proof(&self, id: uuid::Uuid) -> Result<[u8; 64]> {
        use ed25519_dalek::Signer;
        let file = self.read(&AgentRecord::Claimed.name(id))?;
        self.with_agent_key(false, |key| {
            Ok(key
                .sign(&self.launch_message(id, &file, Stamp::read(&file)?)?)
                .to_bytes())
        })
    }
    pub fn worker_lease(&self, id: uuid::Uuid, proof: [u8; 64]) -> Result<WorkerLease> {
        let file = self.read(&AgentRecord::Claimed.name(id))?;
        let stamp = Stamp::read(&file)?;
        self.with_agent_key(false, |key| {
            key.verifying_key()
                .verify_strict(
                    &self.launch_message(id, &file, stamp)?,
                    &ed25519_dalek::Signature::from_bytes(&proof),
                )
                .map_err(|_| INVALID)
        })?;
        let lease = WorkerLease {
            lock: ExclusiveFile::acquire(file)?,
            stamp,
            profile: self.identity(),
            id,
            rejected: Default::default(),
            started: Default::default(),
            applying: Default::default(),
        };
        lease.bind(
            self,
            AgentRecord::Started,
            &self.claim_binding(stamp)?,
            &lease.started,
        )?;
        Ok(lease)
    }
    pub fn worker_started(&self, id: uuid::Uuid) -> Result<bool> {
        let name = AgentRecord::Started.name(id);
        let file = match self.read(&name) {
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Ok(false),
            other => other?,
        };
        let record = self.agent_read(id, AgentRecord::Started)?;
        self.same(&name, &file)?;
        // Legacy signed starts are readable, never issued by new workers.
        let claim = self.read(&AgentRecord::Claimed.name(id))?;
        self.check_private_file(&AgentRecord::Claimed.name(id), &claim)?;
        ensure(record == b"started" || record == self.claim_binding(Stamp::read(&claim)?)?)?;
        Ok(true)
    }
    pub fn worker_running(&self, id: uuid::Uuid) -> Result<bool> {
        let name = AgentRecord::Claimed.name(id);
        let f = self.read(&name)?;
        let stamp = Stamp::read(&f)?;
        self.worker_started(id)?;
        let verify = |file: &File| {
            self.check_private_file(&name, file)?;
            ensure(Stamp::read(file)? == stamp)
        };
        match f.try_lock() {
            Ok(()) => {
                let lock = ExclusiveFile(f);
                verify(&lock.0)?;
                Ok(false)
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                verify(&f)?;
                Ok(true)
            }
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
}
pub fn trusted_worker_path() -> Result<std::path::PathBuf> {
    let path = std::env::current_exe()?;
    let me = rustix::process::geteuid().as_raw();
    for entry in path.ancestors() {
        let meta = entry.symlink_metadata()?;
        ensure(
            (meta.uid() == 0 || meta.uid() == me)
                && meta.mode() & 0o022 == 0
                && if entry == path {
                    meta.is_file()
                } else {
                    meta.is_dir()
                },
        )?;
    }
    Ok(path)
}

pub fn trusted_program() -> Result<(std::path::PathBuf, String, Object, Stamp)> {
    let path = trusted_worker_path()?;
    let folder = Directory::absolute(path.parent().ok_or(INVALID)?)?;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    let file = folder.read(name)?;
    let stamp = Stamp::read(&file)?;
    let hash = crate::records::hex_digest(crate::disk::sha(file.try_clone()?)?);
    ensure(trusted_worker_path()? == path)?;
    let current = Directory::absolute(path.parent().ok_or(INVALID)?)?;
    ensure(current.identity() == folder.identity())?;
    current.same(name, &file)?;
    ensure(Stamp::read(&file)? == stamp)?;
    Ok((path, hash, folder.identity(), stamp))
}

/// Client registrations from the desktop must start the bundled CLI. The
/// gallery worker is a different program and must never be registered itself.
#[cfg(target_os = "macos")]
pub fn trusted_client_program(pin: &str) -> Result<(std::path::PathBuf, String, Object, Stamp)> {
    ensure(crate::records::hex(pin, 64))?;
    let worker = trusted_worker_path()?;
    ensure(worker.ends_with("Contents/MacOS/gallery"))?;
    let app = worker.ancestors().nth(3).ok_or(INVALID)?;
    ensure(app.extension() == Some(std::ffi::OsStr::new("app")))?;
    let open = || Directory::absolute(app)?.child("Contents")?.child("MacOS");
    let folder = open()?;
    let gallery = folder.read("gallery")?;
    let worker_stamp = client_executable(&gallery)?;
    let file = folder.read("rlq")?;
    let stamp = client_executable(&file)?;
    let hash = crate::records::hex_digest(crate::disk::sha(file.try_clone()?)?);
    ensure(hash == pin && trusted_worker_path()? == worker)?;
    let current = open()?;
    ensure(current.identity() == folder.identity())?;
    current.same("gallery", &gallery)?;
    current.same("rlq", &file)?;
    ensure(client_executable(&gallery)? == worker_stamp && client_executable(&file)? == stamp)?;
    Ok((worker.with_file_name("rlq"), hash, folder.identity(), stamp))
}

#[cfg(target_os = "macos")]
fn client_executable(file: &File) -> Result<Stamp> {
    let stamp = Stamp::read(file)?;
    let meta = file.metadata()?;
    let me = rustix::process::geteuid().as_raw();
    ensure(
        (1..=1 << 30).contains(&stamp.len)
            && meta.mode() & 0o7122 == 0o100
            && (meta.uid() == me || (meta.uid() == 0 && meta.mode() & 0o001 != 0)),
    )?;
    Ok(stamp)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn client_executable_requires_one_safe_executable_link() -> Result<()> {
    use std::fs::{Permissions, hard_link, remove_file};
    use std::os::unix::fs::PermissionsExt;

    let path = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    let mut inert = File::create_new(&path)?;
    inert.set_permissions(Permissions::from_mode(0o700))?;
    assert!(client_executable(&inert).is_err());
    inert.write_all(b"inert")?;
    for mode in [0o600, 0o720, 0o702, 0o1700] {
        inert.set_permissions(Permissions::from_mode(mode))?;
        assert!(client_executable(&inert).is_err());
    }
    inert.set_permissions(Permissions::from_mode(0o755))?;
    assert_eq!(client_executable(&inert)?, Stamp::read(&inert)?);
    let alias = path.with_extension("link");
    hard_link(&path, &alias)?;
    assert!(client_executable(&inert).is_err());
    remove_file(alias)?;
    remove_file(path)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub enum ClientConfig {
    Codex,
    Claude,
}
impl ClientConfig {
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "config.toml",
            Self::Claude => ".claude.json",
        }
    }
}
impl Directory {
    pub fn append_client_config(
        &self,
        config: ClientConfig,
        profile: &std::path::Path,
        expected: Option<&(String, Stamp)>,
        text: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let prior = expected.map(|(s, _)| s.as_str()).unwrap_or_default();
        ensure(text.len() <= 1 << 20 && text.len() > prior.len())?;
        // Require a single insertion. The client adapter separately checks
        // the parsed document and the exact approved registration.
        let prefix = prior
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        ensure(
            text.as_bytes()
                .ends_with(prior.as_bytes().get(prefix..).ok_or(INVALID)?),
        )?;
        if matches!(config, ClientConfig::Codex) {
            ensure(text.starts_with(prior))?;
        }
        self.write_client_config(config, profile, expected, text, authorize)
    }

    fn write_client_config(
        &self,
        config: ClientConfig,
        profile: &std::path::Path,
        expected: Option<&(String, Stamp)>,
        text: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let _lock = self.creation_lock()?;
        self.require_local_write()?;
        let name = config.name();
        let previous = if expected.is_some() {
            let file = self.read(name)?;
            Some(ExclusiveFile::acquire(file)?)
        } else {
            None
        };
        let check = || {
            ensure(
                Self::absolute(profile)?.identity() == self.identity()
                    && self.client_config(config)?.as_ref() == expected,
            )?;
            if let Some(old) = &previous {
                self.same(name, &old.0)?;
            }
            Ok(())
        };
        check()?;
        super::install_guarded(
            &self.file,
            name,
            text.as_bytes(),
            previous.is_some(),
            |_| {},
            || {
                authorize()?;
                check()
            },
        )?;
        ensure(
            Self::absolute(profile)?.identity() == self.identity()
                && self
                    .client_config(config)?
                    .is_some_and(|(current, _)| current == text),
        )
    }
}

impl Writer<'_> {
    /// One new private file per explicit save. An interrupted save has its
    /// own recognisable name so that clearing history includes it.
    pub fn save_chat(&self, id: uuid::Uuid, data: &[u8], expected: Option<Object>) -> Result<()> {
        self.verify()?;
        self.dir.require_local_write()?;
        ensure(id.get_version_num() == 7 && !data.is_empty() && data.len() <= 2 << 20)?;
        let folder = match expected {
            Some(identity) => {
                let folder = self.dir.child("chat-history")?;
                ensure(folder.identity() == identity)?;
                folder
            }
            None => self.dir.mkdir("chat-history")?,
        };
        let tmp = format!("chat-{id}.partial");
        let name = format!("chat-{id}.json");
        let mut file = folder.fresh(&tmp)?;
        file.write_all(data)?;
        folder.finish(&tmp, file)?;
        folder.require_private_data(&tmp)?;
        let mut observed = Vec::new();
        let mut file = folder.read(&tmp)?;
        let stamp = Stamp::read(&file)?;
        (&mut file)
            .take(data.len() as u64 + 1)
            .read_to_end(&mut observed)?;
        ensure(observed == data && stamp == Stamp::read(&file)?)?;
        folder.check_alias(&name)?;
        self.verify()?;
        folder.controlled()?;
        folder.same(&tmp, &file)?;
        fs::renameat_with(
            &folder.file,
            &tmp,
            &folder.file,
            &name,
            RenameFlags::NOREPLACE,
        )?;
        folder.file.sync_all()?;
        folder.same(&name, &file)?;
        self.verify()
    }

    /// Delete one reviewed transcript or interrupted save. Keep the history
    /// directory and all other entries, including the other suffix for this ID.
    pub fn remove_chat(
        &self,
        expected: Object,
        id: uuid::Uuid,
        partial: bool,
        stamp: Stamp,
    ) -> Result<()> {
        crate::records::id(&id.to_string()).map_err(|_| INVALID)?;
        let suffix = if partial { "partial" } else { "json" };
        let name = format!("chat-{id}.{suffix}");
        self.verify()?;
        self.dir.require_local_write()?;
        let folder = self.dir.child("chat-history")?;
        ensure(folder.identity() == expected)?;
        folder.require_local_write()?;
        let file = folder.read(&name)?;
        folder.check_private_file(&name, &file)?;
        ensure(Stamp::read(&file)? == stamp)?;
        self.verify()?;
        folder.require_local_write()?;
        folder.check_alias(&name)?;
        ensure(Stamp::read(&file)? == stamp)?;
        folder.check_private_file(&name, &file)?;
        fs::unlinkat(&folder.file, &name, AtFlags::empty())?;
        folder.file.sync_all()?;
        ensure(file.metadata()?.nlink() == 0)?;
        folder.require_local_write()?;
        self.verify()
    }

    /// Restrict permanent cleanup to the dedicated flat transcript directory.
    pub fn clear_chats(
        &self,
        expected: Object,
        files: &std::collections::BTreeMap<String, Stamp>,
    ) -> Result<()> {
        self.verify()?;
        self.dir.require_local_write()?;
        let folder = self.dir.child("chat-history")?;
        ensure(folder.identity() == expected)?;
        for path in files.keys() {
            let id = path
                .strip_prefix("chat-")
                .and_then(|p| {
                    p.strip_suffix(".json")
                        .or_else(|| p.strip_suffix(".partial"))
                })
                .ok_or(INVALID)?;
            crate::records::id(id).map_err(|_| INVALID)?;
        }
        folder.unlink_checked(files, || self.verify())
    }
}

#[test]
fn remove_chat_preserves_siblings_and_refuses_substitutions() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = std::env::temp_dir().canonicalize()?;
    let name = super::temporary()?;
    let home = Directory::absolute(&temp)?.mkdir(&name)?;
    let root = temp.join(name);
    let writer = home.lock(uuid::Uuid::now_v7())?;
    let id = uuid::Uuid::now_v7();
    writer.save_chat(id, b"first", None)?;
    let folder = home.child("chat-history")?;
    let expected = folder.identity();
    let saved = format!("chat-{id}.json");
    let partial = format!("chat-{id}.partial");
    folder.put_new(&partial, b"partial")?;
    let stamp = Stamp::read(&folder.read(&saved)?)?;
    let interrupted = Stamp::read(&folder.read(&partial)?)?;
    assert!(
        writer
            .remove_chat(home.identity(), id, false, stamp)
            .is_err()
    );
    assert!(writer.remove_chat(expected, id, true, stamp).is_err());
    writer.remove_chat(expected, id, true, interrupted)?;
    assert_eq!(Stamp::read(&folder.read(&saved)?)?, stamp);
    let path = root.join("chat-history").join(&saved);
    let backup = root.join("original");
    std::fs::rename(&path, &backup)?;
    symlink(&backup, &path)?;
    let remove = |stamp| writer.remove_chat(expected, id, false, stamp);
    assert!(remove(stamp).is_err());
    std::fs::remove_file(&path)?;
    std::fs::hard_link(&backup, &path)?;
    assert!(remove(stamp).is_err());
    std::fs::remove_file(&path)?;
    folder.put_new(&saved, b"first")?;
    assert!(remove(stamp).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
    assert!(remove(Stamp::read(&folder.read(&saved)?)?).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let current = Stamp::read(&folder.read(&saved)?)?;
    remove(current)?;
    assert!(remove(current).is_err());
    assert_eq!(home.child("chat-history")?.identity(), expected);
    assert!(folder.entries()?.is_empty());
    assert_eq!(std::fs::read(backup)?, b"first");
    let bad = uuid::Uuid::from_u128(7 << 76);
    let invalid = format!("chat-{bad}.json");
    folder.put_new(&invalid, b"unrelated")?;
    let other = Stamp::read(&folder.read(&invalid)?)?;
    assert!(writer.remove_chat(expected, bad, false, other).is_err());
    assert_eq!(Stamp::read(&folder.read(&invalid)?)?, other);
    folder.put_new(&saved, b"untouched")?;
    let last = Stamp::read(&folder.read(&saved)?)?;
    let history = root.join("chat-history");
    std::fs::set_permissions(&history, std::fs::Permissions::from_mode(0o755))?;
    assert!(remove(last).is_err());
    std::fs::set_permissions(&history, std::fs::Permissions::from_mode(0o700))?;
    std::fs::rename(root.join("lock"), root.join("old-lock"))?;
    assert!(remove(last).is_err());
    assert_eq!(Stamp::read(&folder.read(&saved)?)?, last);
    drop(writer);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod probe;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use probe::ProbeSocket;

mod engine_socket;
pub use engine_socket::EngineSocket;

#[test]
fn inherited_descriptions_do_not_extend_locks()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().join(super::temporary()?);
    std::fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::trusted(File::open(&root)?)?;
    let id = uuid::Uuid::now_v7();
    dir.agent_put(id, AgentRecord::Request, b"request")?;
    dir.agent_put(id, AgentRecord::Claimed, b"claim")?;
    let proof = dir.launch_proof(id)?;
    let worker = dir.worker_lease(id, proof)?;
    let inherited_worker = worker.lock.0.try_clone()?;
    let part = dir.part()?;
    let inherited_part = part.file.0.try_clone()?;
    assert!(dir.worker_running(id)?);
    assert!(matches!(
        dir.part(),
        Err(Failure(io::ErrorKind::WouldBlock, ..))
    ));
    drop(worker);
    drop(part);
    let running = dir.worker_running(id)?;
    let reopened = dir.part();
    drop((inherited_worker, inherited_part));
    std::fs::remove_dir_all(root)?;
    assert_eq!((running, reopened.is_ok()), (false, true));
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn apple_fat(name: &[u8]) -> bool {
    matches!(name, b"msdos" | b"msdosfs")
}
#[cfg(any(target_os = "linux", test))]
fn linux_fat(magic: u64) -> bool {
    magic == 0x4d44 // MSDOS_SUPER_MAGIC, also used for vfat
}
impl Directory {
    #[cfg(target_os = "macos")]
    fn apple_filesystem(&self) -> Result<Vec<u8>> {
        let info = fs::fstatfs(&self.file)?;
        Ok(info
            .f_fstypename
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect())
    }
    /// Negative planning constraint only. A false result grants no write access.
    pub fn fat_file_limit(&self) -> Result<bool> {
        self.verify()?;
        #[cfg(target_os = "macos")]
        {
            Ok(apple_fat(&self.apple_filesystem()?))
        }
        #[cfg(target_os = "linux")]
        {
            Ok(linux_fat(fs::fstatfs(&self.file)?.f_type as u64))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Err(INVALID)
        }
    }
}
#[test]
fn fat_limits_exclude_exfat_and_native_volumes() {
    assert!(apple_fat(b"msdos") && apple_fat(b"msdosfs"));
    assert!(!apple_fat(b"exfat") && !apple_fat(b"apfs"));
    assert!(linux_fat(19780));
    assert!(!linux_fat(0x2011bab0) && !linux_fat(0xef53));
}

impl Directory {
    /// Acquire all suffix locks before changing any member. An unavailable
    /// descriptor or a contended file must fail the operation before writes.
    pub(crate) fn lock_suffix(&self, path: &str, expected: Stamp) -> Result<ExclusiveFile> {
        let (parent, name) = self.parent_of(path, false)?;
        parent.belongs_to(self)?;
        let locked = ExclusiveFile::acquire(parent.open(name, OFlags::RDWR)?)?;
        let file = &locked.0;
        let meta = file.metadata()?;
        ensure(meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0)?;
        ensure(Stamp::read(file)? == expected)?;
        Ok(locked)
    }
    /// Reauthenticate both regions on the same locked descriptor.
    pub(crate) fn discard_suffix(
        &self,
        locked: &ExclusiveFile,
        path: &str,
        expected: Stamp,
        offset: u64,
        verify: impl FnOnce(&File) -> Result<()>,
    ) -> Result<()> {
        ensure(offset < expected.len)?;
        let (parent, name) = self.parent_of(path, false)?;
        parent.belongs_to(self)?;
        let file = &locked.0;
        parent.same(name, file)?;
        ensure(Stamp::read(file)? == expected)?;
        verify(file)?;
        parent.same(name, file)?;
        ensure(Stamp::read(file)? == expected)?;
        file.set_len(offset)?;
        file.sync_all()?;
        parent.same(name, file)?;
        ensure(Stamp::read(file)?.len == offset)?;
        parent.file.sync_all()?;
        Ok(())
    }
}

#[test]
fn promotion_refuses_a_reused_staging_name_after_rename() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let name = super::temporary()?;
    let root = Directory::absolute(&temp)?.mkdir(&name)?;
    let path = temp.join(name);
    let stage = root.mkdir("stage")?;
    let dest = root.mkdir("models")?;
    let result = root.promote_observed(
        "stage",
        stage.identity(),
        &dest,
        "final",
        || Ok(()),
        || root.mkdir("stage").map(drop),
    );
    let replacement = root.child("stage")?;
    assert_ne!(replacement.identity(), stage.identity());
    assert_eq!(dest.child("final")?.identity(), stage.identity());
    std::fs::remove_dir(path.join("models/final"))?;
    std::fs::remove_dir(path.join("models"))?;
    std::fs::remove_dir(path.join("stage"))?;
    std::fs::remove_dir(path)?;
    assert_eq!(result, Err(INVALID));
    Ok(())
}

#[test]
fn promotion_rechecks_authority_and_named_directories() -> Result<()> {
    let temp = std::env::temp_dir().canonicalize()?;
    let name = super::temporary()?;
    let root = Directory::absolute(&temp)?.mkdir(&name)?;
    let path = temp.join(name);
    let stage = root.mkdir("stage")?;
    let dest = root.mkdir("destination")?;
    let denied = Failure::io(io::ErrorKind::PermissionDenied);
    assert_eq!(
        root.promote_guarded("stage", stage.identity(), &dest, "final", || Err(denied)),
        Err(denied)
    );
    stage.verify()?;
    assert!(dest.entries()?.is_empty());
    for leaf in ["stage", "destination"] {
        let original = path.join(leaf);
        let moved = path.join("moved");
        let result = root.promote_guarded("stage", stage.identity(), &dest, "final", || {
            std::fs::rename(&original, &moved)?;
            root.mkdir(leaf)?;
            Ok(())
        });
        assert!(result.is_err());
        std::fs::remove_dir(&original)?;
        std::fs::rename(&moved, &original)?;
        stage.verify()?;
        assert!(dest.entries()?.is_empty());
    }
    std::fs::remove_dir(path.join("stage"))?;
    std::fs::remove_dir(path.join("destination"))?;
    std::fs::remove_dir(path)?;
    Ok(())
}

#[test]
fn client_registration_rechecks_before_rename()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(super::temporary()?);
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    let dir = Directory::absolute(&path)?;
    let config = ClientConfig::Codex;
    let name = config.name();
    let file = path.join(name);
    let reject = || Err(Failure::io(io::ErrorKind::InvalidData));
    assert!(
        dir.append_client_config(config, &path, None, "# registration", reject)
            .is_err()
    );
    assert_eq!(std::fs::read_dir(&path)?.count(), 0);
    dir.put_new(name, b"# original")?;
    let previous = dir.client_config(config)?;
    let change = || {
        std::fs::write(&file, b"# concurrent edit")?;
        Ok(())
    };
    assert!(
        dir.append_client_config(
            config,
            &path,
            previous.as_ref(),
            "# original\n# registration",
            change
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&file)?, b"# concurrent edit");
    std::fs::remove_file(file)?;
    std::fs::remove_dir(path)?;
    Ok(())
}

#[test]
fn profile_reads_require_private_host() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(super::temporary()?);
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    let dir = Directory::absolute(&path)?;
    let id = dir.local_id(true)?;
    let host = path.join("host.id");
    let original = std::fs::read(&host)?;
    for mode in [0o644, 0o620] {
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(mode))?;
        assert!(dir.local_id(false).is_err());
        assert!(dir.local_id(true).is_err());
        assert_eq!(std::fs::read(&host)?, original);
    }
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o600))?;
    assert_eq!(dir.local_id(false)?, id);
    std::fs::remove_file(host)?;
    std::fs::remove_dir(path)?;
    Ok(())
}

#[test]
fn profile_reads_recheck_named_record() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::DirBuilderExt;
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(super::temporary()?);
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    let dir = Directory::absolute(&path)?;
    for change in ["edit", "replace", "remove"] {
        dir.put_new("record", b"original")?;
        let record = path.join("record");
        let result = dir.read_identity("record", dir.read("record")?, 8, |mut input, _| {
            let mut buf = [0; 8];
            input.read_exact(&mut buf)?;
            match change {
                "edit" => std::fs::write(&record, b"changed")?,
                "replace" => {
                    dir.put_new("other", &buf)?;
                    std::fs::rename(path.join("other"), &record)?;
                }
                _ => std::fs::remove_file(&record)?,
            }
            Ok(buf)
        });
        assert_eq!(result, Err(INVALID));
        if record.exists() {
            std::fs::remove_file(record)?;
        }
    }
    std::fs::remove_dir(path)?;
    Ok(())
}

#[test]
fn agent_key_must_remain_current_during_record_verification()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().canonicalize()?;
    let name = super::temporary()?;
    let root = base.join(&name);
    let dir = Directory::absolute(&base)?.mkdir(&name)?;
    let id = uuid::Uuid::now_v7();
    dir.agent_put(id, AgentRecord::Request, b"request")?;
    let key = root.join("agent-signing.key");
    let record = root.join(AgentRecord::Request.name(id));
    let result = dir.with_agent_key(false, |_| {
        let body = dir.agent_read(id, AgentRecord::Request)?;
        dir.put_new("replacement", &std::fs::read(&key)?)?;
        std::fs::rename(root.join("replacement"), &key)?;
        Ok(body)
    });
    assert_eq!(result, Err(INVALID));
    for file in [&key, &record] {
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o640))?;
        assert!(dir.agent_read(id, AgentRecord::Request).is_err());
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
    }
    assert_eq!(dir.agent_read(id, AgentRecord::Request)?, b"request");
    assert!(matches!(
        dir.agent_read(id, AgentRecord::Decision),
        Err(Failure(io::ErrorKind::NotFound, ..))
    ));
    let missing = dir.with_agent_key(false, |_| {
        std::fs::remove_file(&key)?;
        dir.read("absent")
    });
    assert!(matches!(missing, Err(e) if e == INVALID));
    assert_eq!(dir.agent_read(id, AgentRecord::Decision), Err(INVALID));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
mod vault_trash;
pub use vault_trash::VaultTree;

#[test]
fn journal_append_refuses_late_replacement() -> Result<()> {
    use super::{Event, Phase};
    use uuid::Uuid;
    let temp = std::env::temp_dir().canonicalize()?;
    let name = super::temporary()?;
    let root = Directory::absolute(&temp)?.mkdir(&name)?;
    let event = Event {
        time: "2026-12-01T00:00:00Z".into(),
        operation: Uuid::now_v7(),
        host: Uuid::now_v7(),
        phase: Phase::Intent,
        action: "save".into(),
        summary: "save".into(),
        caller: "cli".into(),
        inputs: vec![Uuid::now_v7()],
        result: "pending".into(),
        undo: None,
    };
    for change in ["lock", "month", "journal"] {
        let control = root.mkdir(change)?;
        let journal = control.mkdir("journal")?;
        let writer = control.vault_lock(event.host)?;
        let path = temp.join(&name).join(change);
        let month = event.month()?;
        let result = writer.append_observed(&journal, &event, || {
            let original = match change {
                "month" => path.join("journal").join(&month),
                _ => path.join(change),
            };
            std::fs::rename(&original, path.join("held"))?;
            if change == "journal" {
                control.mkdir("journal")?;
            } else {
                std::fs::copy(path.join("held"), original)?;
            }
            Ok(())
        });
        assert!(result.is_err(), "lost {change} identity during sync");
        let data = match change {
            "month" => path.join("held"),
            "journal" => path.join("held").join(&month),
            _ => path.join("journal").join(&month),
        };
        assert_eq!(std::fs::read(data)?, event.line()?.as_bytes());
    }
    std::fs::remove_dir_all(temp.join(name))?;
    Ok(())
}
