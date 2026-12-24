//! Unix descriptor-relative primitives. The root handle must come from an
//! authorised directory. Do not use on media without reliable exclusion.
use super::{Failure, install_named};
use crate::{paths, records::Identity};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags, RenameFlags};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Failure>;
const INVALID: Failure = Failure(io::ErrorKind::InvalidData);
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(INVALID) }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    file: File,
    identity: Object,
    parent: Option<(Box<Directory>, String)>,
}
impl Directory {
    pub fn trusted(file: File) -> Result<Self> {
        ensure(file.metadata()?.is_dir())?;
        Ok(Self {
            identity: object(&file)?,
            file,
            parent: None,
        })
    }
    pub fn identity(&self) -> Object {
        self.identity
    }
    fn copy_handle(&self) -> Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            identity: self.identity,
            parent: match &self.parent {
                None => None,
                Some((p, n)) => Some((Box::new(p.copy_handle()?), n.clone())),
            },
        })
    }
    pub fn verify(&self) -> Result<()> {
        if let Some((parent, name)) = &self.parent {
            parent.verify()?;
            parent.same(name, &self.file)?;
        }
        ensure(object(&self.file)? == self.identity)
    }
    fn same(&self, name: &str, file: &File) -> Result<()> {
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
        for item in fs::Dir::read_from(&self.file)? {
            let item = item?;
            let text = item.file_name().to_str().map_err(|_| INVALID)?;
            if text != name && fold(text) == key {
                return Err(INVALID);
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
            parent: Some((Box::new(self.copy_handle()?), name.to_owned())),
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
    pub fn put_new(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure(paths::component(name))?;
        self.verify()?;
        self.check_alias(name)?;
        install_named(&self.file, name, bytes, false, |_| {})?;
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
        ensure(
            paths::component(final_name) && self.identity.device == destination.identity.device,
        )?;
        let staged = self.child(name)?;
        ensure(staged.identity == expected)?;
        staged.file.sync_all()?;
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
        destination.file.sync_all()?;
        self.file.sync_all()?;
        ensure(destination.child(final_name)?.identity == expected)
    }
    pub fn identity_key(&self, create: bool) -> Result<Identity> {
        let meta = self.file.metadata()?;
        let uid = rustix::process::geteuid().as_raw();
        ensure(meta.uid() == uid && meta.mode() & 0o077 == 0)?;
        let mut secret = Zeroizing::new([0u8; 32]);
        let file = match self.read("identity.key") {
            Err(Failure(io::ErrorKind::NotFound)) if create => {
                getrandom::fill(secret.as_mut()).map_err(|_| INVALID)?;
                self.put_new("identity.key", secret.as_ref())?;
                self.read("identity.key")?
            }
            result => result?,
        };
        let meta = file.metadata()?;
        ensure(meta.uid() == uid && meta.mode() & 0o077 == 0 && meta.len() == 32)?;
        (&file).read_exact(secret.as_mut())?;
        self.same("identity.key", &file)?;
        Ok(Identity(ed25519_dalek::SigningKey::from_bytes(&secret)))
    }
    pub fn lock(&self, host: uuid::Uuid) -> Result<Writer<'_>> {
        let mut handle = self.open("lock", OFlags::RDWR | OFlags::CREATE)?;
        handle
            .try_lock()
            .map_err(|err| Failure::from(io::Error::from(err)))?;
        self.same("lock", &handle)?;
        let owner = serde_json::json!({"pid":std::process::id(),"host":host,"instance":uuid::Uuid::now_v7(),"started_at":jiff::Timestamp::now().to_string()});
        handle.set_len(0)?;
        handle.write_all(owner.to_string().as_bytes())?;
        handle.sync_all()?;
        self.file.sync_all()?;
        Ok(Writer { handle, dir: self })
    }
}
pub struct Writer<'a> {
    handle: File,
    dir: &'a Directory,
}
impl Writer<'_> {
    pub fn verify(&self) -> Result<()> {
        self.dir.verify()?;
        self.dir.same("lock", &self.handle)
    }
    pub fn append(&self, journal: &Directory, event: &super::Event) -> Result<()> {
        self.verify()?;
        ensure(journal.identity.device == self.dir.identity.device)?;
        let line = event.line()?;
        let mut f = journal.open(
            &event.month()?,
            OFlags::RDWR | OFlags::APPEND | OFlags::CREATE,
        )?;
        if f.metadata()?.len() > 0 {
            use io::{Seek, SeekFrom};
            f.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            f.read_exact(&mut last)?;
            ensure(last == [b'\n'])?;
        }
        self.verify()?;
        ensure(f.write(line.as_bytes())? == line.len())?;
        f.sync_all()?;
        journal.file.sync_all()?;
        Ok(())
    }
}

impl Directory {
    fn private(&self) -> Result<()> {
        self.verify()?;
        let meta = self.file.metadata()?;
        ensure(meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0)
    }
    pub fn local_id(&self, create: bool) -> Result<uuid::Uuid> {
        self.private()?;
        let file = match self.read("host.id") {
            Err(Failure(io::ErrorKind::NotFound)) if create => {
                let id = uuid::Uuid::now_v7();
                self.put_new("host.id", id.to_string().as_bytes())?;
                self.read("host.id")?
            }
            result => result?,
        };
        let mut bytes = String::new();
        file.take(37).read_to_string(&mut bytes)?;
        crate::records::id(&bytes).map_err(|_| INVALID)
    }
    pub fn pin(&self, vault: uuid::Uuid, model: uuid::Uuid) -> Result<Option<crate::records::Pin>> {
        self.private()?;
        let file = match self.read(&format!("{vault}-{model}.pin")) {
            Err(Failure(io::ErrorKind::NotFound)) => return Ok(None),
            result => result?,
        };
        let meta = file.metadata()?;
        ensure(
            meta.len() <= 4096
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o077 == 0,
        )?;
        let mut buf = Vec::new();
        file.take(4097).read_to_end(&mut buf)?;
        let json = crate::records::parse(&buf).map_err(|_| INVALID)?;
        let pin: crate::records::Pin = serde_json::from_value(json).map_err(|_| INVALID)?;
        ensure(pin.vault == vault && pin.model == model)?;
        Ok(Some(pin))
    }
    /// Persist only after independent confirmation by the caller. Never replace a pin.
    pub fn remember(&self, pin: &crate::records::Pin) -> Result<()> {
        self.private()?;
        if let Some(known) = self.pin(pin.vault, pin.model)? {
            return ensure(known == *pin);
        }
        let bytes = serde_json::to_vec(pin).map_err(|_| INVALID)?;
        self.put_new(&format!("{}-{}.pin", pin.vault, pin.model), &bytes)?;
        ensure(self.pin(pin.vault, pin.model)?.as_ref() == Some(pin))
    }
}

impl Directory {
    /// Acquire an independent open description so closing the guard releases
    /// this lock even when the caller retains its parent handle.
    pub(crate) fn creation_lock(&self) -> Result<File> {
        self.verify()?;
        let lock = File::from(fs::openat(
            &self.file,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        ensure(object(&lock)? == self.identity)?;
        lock.try_lock()
            .map_err(|err| Failure::from(io::Error::from(err)))?;
        Ok(lock)
    }
}
