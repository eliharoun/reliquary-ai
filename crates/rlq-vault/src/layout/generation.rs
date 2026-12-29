//! Non-locking change detection for a reader. A writer rewrites its
//! instance record on acquisition, including when reusing the same inode.
//! A stable record is not evidence that a writer has released its lock.
use super::*;
use crate::fsx::{Object, Stamp};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq)]
struct Marker {
    stamp: Stamp,
    digest: String,
}

fn marker(dir: &Directory, name: &str, max: u64) -> Result<Marker> {
    let file = dir.read(name)?;
    let stamp = Stamp::read(&file)?;
    if stamp.len == 0 || stamp.len > max {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    (&file).take(max + 1).read_to_end(&mut bytes)?;
    if stamp.len != bytes.len() as u64
        || stamp != Stamp::read(&file)?
        || stamp != Stamp::read(&dir.read(name).map_err(|_| INVALID)?)?
    {
        return Err(INVALID);
    }
    Ok(Marker {
        stamp,
        digest: records::digest(&bytes),
    })
}

fn writer(dir: &Directory) -> Result<Option<Marker>> {
    match marker(dir, "lock", 4096) {
        Ok(value) => Ok(Some(value)),
        Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Local, short-lived observation. Never serialize path or control metadata.
#[derive(Clone)]
pub struct Generation {
    path: PathBuf,
    root: Object,
    control: Object,
    descriptor: Marker,
    writer: Option<Marker>,
    journal: Object,
    entries: Vec<(String, Stamp)>,
}
impl Vault {
    pub fn generation(&self, path: &Path) -> Result<Generation> {
        let seen = Generation {
            path: path.into(),
            root: self.root.identity(),
            control: self.control.identity(),
            writer: writer(&self.control)?,
            journal: self.journal.identity(),
            entries: self.journal.journal_stamps()?,
            descriptor: marker(&self.control, "vault.json", 65536)?,
        };
        seen.verify_vault(self, path)?;
        Ok(seen)
    }
}
impl Generation {
    /// Compare two live observations across a private worker handoff.
    /// No path or raw marker is returned. Never persist this comparison.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn handoff_digest(&self) -> Result<String> {
        self.verify()?;
        let bytes = serde_json::to_vec(&(
            self.root,
            self.control,
            &self.descriptor.stamp,
            &self.descriptor.digest,
            self.writer.as_ref().map(|m| (&m.stamp, &m.digest)),
            self.journal,
            &self.entries,
        ))
        .map_err(|_| INVALID)?;
        Ok(records::digest(&bytes))
    }
    /// Acquiring our own writer replaces its marker. Check every other
    /// observation again after the lock and before accepting any evidence.
    pub fn claim<'a>(&self, vault: &'a Vault, path: &Path, host: Uuid) -> Result<Transaction<'a>> {
        self.claim_guarded(vault, path, host, &|| Ok(()))
    }
    pub fn claim_guarded<'a>(
        &self,
        vault: &'a Vault,
        path: &Path,
        host: Uuid,
        authority: &'a dyn Fn() -> Result<()>,
    ) -> Result<Transaction<'a>> {
        self.verify_vault(vault, path)?;
        let tx = vault.guarded_writer(host, authority)?;
        let mut held = self.clone();
        held.writer = writer(&vault.control)?;
        held.verify_vault(vault, path)?;
        tx.verify()?;
        Ok(tx)
    }
    pub fn verify_vault(&self, vault: &Vault, path: &Path) -> Result<()> {
        if self.path.as_os_str() != path.as_os_str()
            || vault.root.identity() != self.root
            || vault.control.identity() != self.control
            || vault.journal.identity() != self.journal
            || vault.descriptor_digest() != self.descriptor.digest
        {
            return Err(INVALID);
        }
        self.verify()
    }
    pub fn open_vault(&self) -> Result<Vault> {
        self.verify()?;
        let vault = Vault::open(Directory::absolute(&self.path)?)?;
        self.verify_vault(&vault, &self.path)?;
        Ok(vault)
    }
    /// Open only the runtime tree of the originally observed vault.
    pub fn runtime_versions(&self) -> Result<Directory> {
        self.verify()?;
        let root = Directory::absolute(&self.path)?;
        if root.identity() != self.root {
            return Err(INVALID);
        }
        let versions = root.child("engines")?.child("llama.cpp")?;
        versions.verify()?;
        self.verify()?;
        Ok(versions)
    }
    pub fn verify(&self) -> Result<()> {
        let root = Directory::absolute(&self.path)?;
        let control = root.child(".reliquary")?;
        let journal = control.child("journal")?;
        if root.identity() != self.root
            || control.identity() != self.control
            || marker(&control, "vault.json", 65536)? != self.descriptor
            // A writer can already own the same lock at the first observation.
            || journal.identity() != self.journal
            || journal.journal_stamps()? != self.entries
            || writer(&control)? != self.writer
        {
            return Err(INVALID);
        }
        control.verify()
    }
}
