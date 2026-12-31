//! One optional local navigation record. Its signature proves neither
//! source access nor authorization to resume any operation.
use super::*;
use ed25519_dalek::{Signature, Signer};

const NAME: &str = "hub-interruption-v1.signed";
const DOMAIN: &[u8] = b"rlq-hub-interruption-v1\0";
const LIMIT: usize = 32 << 10;

struct Shortcut {
    file: File,
    stamp: Stamp,
    body: Vec<u8>,
}

impl Directory {
    fn shortcut_key_stamp(&self) -> Result<Stamp> {
        let name = "agent-signing.key";
        let file = self.read(name)?;
        self.check_private_file(name, &file)?;
        Stamp::read(&file)
    }

    fn shortcut_record(&self) -> Result<Option<Shortcut>> {
        self.private()?;
        let file = match self.read(NAME) {
            Err(Failure(io::ErrorKind::NotFound, ..)) => return Ok(None),
            result => result?,
        };
        self.check_private_file(NAME, &file)?;
        let stamp = Stamp::read(&file)?;
        let body = self.with_agent_key(false, |key| {
            let raw = crate::proof::read_bounded(&file, stamp, LIMIT as u64 + 64)?;
            let (signature, body) = raw.split_at_checked(64).ok_or(INVALID)?;
            ensure(!body.is_empty())?;
            let sig = Signature::from_slice(signature).map_err(|_| INVALID)?;
            key.verifying_key()
                .verify_strict(&[DOMAIN, body].concat(), &sig)
                .map_err(|_| INVALID)?;
            Ok(body.to_vec())
        })?;
        self.check_private_file(NAME, &file)?;
        ensure(Stamp::read(&file)? == stamp)?;
        Ok(Some(Shortcut { file, stamp, body }))
    }

    pub fn hub_shortcut(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.shortcut_record()?.map(|record| record.body))
    }
}

impl Writer<'_> {
    pub fn save_hub_shortcut(&self, body: &[u8], verify: impl Fn() -> Result<()>) -> Result<()> {
        ensure((1..=LIMIT).contains(&body.len()))?;
        self.verify()?;
        verify()?;
        self.verify()?;
        ensure(self.dir.shortcut_record()?.is_none())?;
        let (signature, key_stamp) = self.dir.with_agent_key(true, |key| {
            Ok((
                key.sign(&[DOMAIN, body].concat()).to_bytes(),
                self.dir.shortcut_key_stamp()?,
            ))
        })?;
        let guard = || {
            verify()?;
            self.dir.private()?;
            ensure(self.dir.shortcut_key_stamp()? == key_stamp)
        };
        let bytes = [signature.as_slice(), body].concat();
        let stamp = self.save_private_record(NAME, None, &bytes, guard)?;
        let stored = self.dir.shortcut_record()?.ok_or(INVALID)?;
        ensure(stored.stamp == stamp && stored.body == body)?;
        self.verify()
    }

    pub fn remove_hub_shortcut(
        &self,
        expected: &[u8],
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.verify()?;
        let key_stamp = self.dir.shortcut_key_stamp()?;
        let record = self.dir.shortcut_record()?.ok_or(INVALID)?;
        ensure(record.body == expected)?;
        verify()?;
        self.verify()?;
        self.dir.private()?;
        ensure(self.dir.shortcut_key_stamp()? == key_stamp)?;
        self.dir.check_alias(NAME)?;
        ensure(Stamp::read(&record.file)? == record.stamp)?;
        self.dir.check_private_file(NAME, &record.file)?;
        fs::unlinkat(&self.dir.file, NAME, AtFlags::empty())?;
        self.dir.file.sync_all()?;
        ensure(record.file.metadata()?.nlink() == 0)?;
        verify()?;
        self.verify()?;
        ensure(self.dir.shortcut_key_stamp()? == key_stamp && self.dir.shortcut_record()?.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs as disk,
        os::unix::fs::{PermissionsExt, symlink},
        path::Path,
    };

    fn trial(test: impl FnOnce(&Path, &Directory, &Writer<'_>) -> Result<()>) -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = uuid::Uuid::now_v7().to_string();
        let home = Directory::absolute(&tmp)?.mkdir(&name)?;
        let path = tmp.join(name);
        let writer = home.lock(uuid::Uuid::now_v7())?;
        let result = test(&path, &home, &writer);
        drop(writer);
        disk::remove_dir_all(path)?;
        result
    }

    #[test]
    fn hub_shortcut_exclusive_private_and_domain_separated() -> Result<()> {
        trial(|path, home, writer| {
            let key = path.join("agent-signing.key");
            let saved = path.join(NAME);
            assert_eq!(home.hub_shortcut()?, None);
            assert!(writer.save_hub_shortcut(&[], || Ok(())).is_err());
            assert!(
                writer
                    .save_hub_shortcut(&vec![0; LIMIT + 1], || Ok(()))
                    .is_err()
            );
            assert!(
                writer
                    .save_hub_shortcut(b"invalid", || Err(INVALID))
                    .is_err()
            );
            assert!(!key.exists() && !saved.exists());
            let body = vec![7; LIMIT];
            writer.save_hub_shortcut(&body, || Ok(()))?;
            assert_eq!(home.hub_shortcut()?.as_deref(), Some(body.as_slice()));
            assert!(writer.save_hub_shortcut(b"replacement", || Ok(())).is_err());
            assert!(writer.remove_hub_shortcut(b"other", || Ok(())).is_err());
            assert!(writer.remove_hub_shortcut(&body, || Err(INVALID)).is_err());
            let signed = disk::read(&saved)?;
            let id = uuid::Uuid::now_v7();
            home.agent_put(id, AgentRecord::Request, &body)?;
            let request = path.join(AgentRecord::Request.name(id));
            disk::copy(&request, &saved)?;
            assert!(home.hub_shortcut().is_err());
            assert!(writer.remove_hub_shortcut(&body, || Ok(())).is_err());
            disk::write(&request, &signed)?;
            assert!(home.agent_read(id, AgentRecord::Request).is_err());
            let mut changed = signed.clone();
            *changed.last_mut().ok_or(INVALID)? ^= 1;
            disk::write(&saved, &changed)?;
            assert!(home.hub_shortcut().is_err());
            assert!(writer.remove_hub_shortcut(&body, || Ok(())).is_err());
            disk::write(&saved, &signed)?;
            disk::set_permissions(&saved, disk::Permissions::from_mode(0o644))?;
            assert!(home.hub_shortcut().is_err());
            disk::set_permissions(&saved, disk::Permissions::from_mode(0o600))?;
            writer.remove_hub_shortcut(&body, || Ok(()))?;
            assert_eq!(home.hub_shortcut()?, None);
            assert!(key.exists() && request.exists());
            symlink(&request, &saved)?;
            assert!(home.hub_shortcut().is_err());
            assert!(writer.save_hub_shortcut(&body, || Ok(())).is_err());
            assert!(writer.remove_hub_shortcut(&body, || Ok(())).is_err());
            Ok(())
        })
    }

    #[test]
    fn hub_shortcut_never_replaces_a_late_competitor() -> Result<()> {
        trial(|path, home, writer| {
            let saved = path.join(NAME);
            let key = path.join("agent-signing.key");
            let result = writer.save_hub_shortcut(b"mine", || {
                if key.exists() && !saved.exists() {
                    home.put_new(NAME, b"competing entry")?;
                }
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(disk::read(&saved)?, b"competing entry");
            assert!(home.hub_shortcut().is_err());
            Ok(())
        })
    }

    #[test]
    fn hub_shortcut_declines_changed_identity_before_unlink() -> Result<()> {
        for entry in [NAME, "agent-signing.key", "lock"] {
            trial(|path, home, writer| {
                let saved = path.join(NAME);
                let item = path.join(entry);
                let displaced = path.join("moved");
                writer.save_hub_shortcut(b"body", || Ok(()))?;
                let signed = disk::read(&saved)?;
                let result = writer.remove_hub_shortcut(b"body", || {
                    disk::rename(&item, &displaced)?;
                    disk::copy(&displaced, &item)?;
                    Ok(())
                });
                assert!(result.is_err() && displaced.exists());
                assert_eq!(disk::read(&saved)?, signed);
                let key = path.join("agent-signing.key");
                disk::remove_file(&key)?;
                assert!(home.hub_shortcut().is_err() && !key.exists());
                Ok(())
            })?;
        }
        Ok(())
    }
}
