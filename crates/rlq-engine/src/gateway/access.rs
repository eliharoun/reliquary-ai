//! An explicit local file channel is valid for one live gateway only.
use super::*;
use rlq_vault::{
    fsx::{AccessFile, Directory},
    layout::Vault,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) struct Access {
    file: AccessFile,
    home: PathBuf,
    vault_path: PathBuf,
    vault: Vault,
    invalid: AtomicBool,
}
impl Access {
    fn check(&self, key: &str) -> Result<(), Denied> {
        let home = Directory::absolute(&self.home).map_err(|_| Forbidden)?;
        let root = Directory::absolute(&self.vault_path).map_err(|_| Forbidden)?;
        if root.identity() != self.vault.root.identity() || self.vault.unchanged().is_err() {
            return Err(Forbidden);
        }
        let bytes = self.file.read(&home).map_err(|_| Forbidden)?;
        if !bool::from(bytes.as_ref().ct_eq(key.as_bytes())) {
            return Err(Forbidden);
        }
        Ok(())
    }
    pub(super) fn current(&self, key: &str) -> bool {
        if self.invalid.load(Ordering::Acquire) {
            return false;
        }
        if self.check(key).is_err() {
            self.invalid.store(true, Ordering::Release);
            return false;
        }
        !self.invalid.load(Ordering::Acquire)
    }
}
impl Gateway {
    /// The caller must supply the independently reviewed vault and private
    /// home for this session. The pathname is private delivery information.
    pub fn issue_file(
        &mut self,
        home: &Path,
        path: &Path,
        vault: Vault,
    ) -> Result<PathBuf, Denied> {
        self.issue_checked(home, path, vault, |_, _| Ok(()))
    }

    /// Check the actual directory handle used to create the key. A separate
    /// pathname check could approve one profile and write into another.
    pub(crate) fn issue_checked(
        &mut self,
        home: &Path,
        path: &Path,
        vault: Vault,
        review: impl FnOnce(&Vault, &Directory) -> Result<(), Denied>,
    ) -> Result<PathBuf, Denied> {
        if self.access.is_some()
            || path.starts_with(home)
            || home.starts_with(path)
            || vault.needs_upgrade()
        {
            return Err(Forbidden);
        }
        let dir = Directory::absolute(home).map_err(|_| Forbidden)?;
        if Directory::absolute(path).map_err(|_| Forbidden)?.identity() != vault.root.identity()
            || vault.unchanged().is_err()
        {
            return Err(Forbidden);
        }
        review(&vault, &dir)?;
        if Directory::absolute(home).map_err(|_| Forbidden)?.identity() != dir.identity() {
            return Err(Forbidden);
        }
        let prior = self.private_key().ok_or(Forbidden)?;
        let fresh = Zeroizing::new(secret()?);
        if fresh.as_str() == prior || self.upstream.values().any(|k| k == &fresh) {
            return Err(Entropy);
        }
        self.key = Some(fresh);
        let key = self.private_key().ok_or(Forbidden)?;
        let file = match dir.gateway_file(&vault.root, vault.id, key) {
            Ok(file) => file,
            Err(_) => {
                self.revoke();
                return Err(Unavailable);
            }
        };
        let target = home.join(file.name());
        self.access = Some(Access {
            file,
            home: home.into(),
            vault_path: path.into(),
            vault,
            invalid: AtomicBool::new(false),
        });
        if self.private_key().is_none() {
            self.revoke();
            return Err(Forbidden);
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    #[test]
    fn private_delivery_and_revocation() -> Result<(), Box<dyn std::error::Error>> {
        let base = std::env::temp_dir().canonicalize()?;
        let salt = secret().map_err(|_| std::io::Error::other("entropy"))?;
        let root = Directory::absolute(&base)?.mkdir(&salt)?;
        let tmp = base.join(salt);
        let home = tmp.join("home");
        let path = tmp.join("vault");
        let dir = root.mkdir("home")?;
        let identity = dir.identity_key(true)?;
        let v = Vault::create(&root, "vault", "test", &identity, b"fixture")?;
        let open = || Vault::open(root.child("vault")?);
        let new = || Gateway::new(8642, "demo").map_err(|_| std::io::Error::other("gateway"));
        let mut g = new()?;
        assert!(g.issue_file(&path.join("models"), &path, open()?).is_err());
        assert!(g.issue_file(&home, &home, open()?).is_err());
        let issue = |g: &mut Gateway| -> Result<PathBuf, Box<dyn std::error::Error>> {
            Ok(g.issue_file(&home, &path, open()?)
                .map_err(|_| std::io::Error::other("issue"))?)
        };
        let prior = g.private_key().map(str::to_owned);
        let before = dir.entries()?;
        let moved = tmp.join("moved");
        let result = g.issue_checked(&home, &path, open()?, |_, checked| {
            assert_eq!(checked.identity(), dir.identity());
            fs::rename(&home, &moved).map_err(|_| Unavailable)?;
            root.mkdir("home").map_err(|_| Unavailable)?;
            Ok(())
        });
        assert_eq!(result, Err(Forbidden));
        assert_eq!(root.child("moved")?.entries()?, before);
        assert!(root.child("home")?.entries()?.is_empty());
        assert_eq!(g.private_key(), prior.as_deref());
        fs::remove_dir(&home)?;
        fs::rename(&moved, &home)?;
        let file = issue(&mut g)?;
        assert_ne!(prior.as_deref(), g.private_key());
        assert!(issue(&mut g).is_err());
        assert!(file.starts_with(&home));
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
        let key = fs::read_to_string(&file)?;
        assert!(key.len() == 64 && g.private_key() == Some(key.as_str()));
        assert!(!file.to_string_lossy().contains(&key));
        let route = "/v1/completions";
        let headers = [
            ("host", "localhost:8642"),
            ("x-api-key", key.as_str()),
            ("content-type", "application/json"),
        ];
        let body = br#"{"model":"demo","prompt":"test"}"#;
        let allowed = |g: &Gateway| {
            g.validate("POST", route, &headers, body, &[route])
                .is_ok_and(|d| d.upstream_key != key)
        };
        assert!(allowed(&g));
        assert!(!allowed(&new()?));
        let request = g
            .authorize("POST", route, &headers, &[route])
            .map_err(|_| std::io::Error::other("headers"))?;
        fs::remove_file(&file)?;
        assert!(request.finish(body).is_err());
        assert!(!allowed(&g));
        fs::write(&file, key.as_bytes())?;
        assert!(!allowed(&g));
        g.revoke();
        assert!(issue(&mut g).is_err());
        assert!(file.exists());
        for mode in [
            "remove", "drop", "mode", "link", "replace", "content", "vault", "home",
        ] {
            let mut g = new()?;
            let file = issue(&mut g)?;
            assert!(g.private_key().is_some());
            match mode {
                "remove" => {
                    g.revoke();
                    assert!(!file.exists());
                    assert!(g.private_key().is_none());
                    continue;
                }
                "drop" => {
                    drop(g);
                    assert!(!file.exists());
                    continue;
                }
                "mode" => fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?,
                "link" => fs::hard_link(&file, tmp.join("alias"))?,
                "replace" => {
                    fs::remove_file(&file)?;
                    symlink(home.join("identity.key"), &file)?
                }
                "content" => fs::write(&file, [b'x'; 64])?,
                "home" => fs::rename(&home, tmp.join("away"))?,
                "vault" => fs::rename(&path, tmp.join("away"))?,
                _ => unreachable!(),
            }
            assert!(g.private_key().is_none());
            if matches!(mode, "home" | "vault") {
                fs::rename(tmp.join("away"), if mode == "home" { &home } else { &path })?;
                assert!(g.private_key().is_none());
            }
            drop(g);
            if !matches!(mode, "home" | "vault") {
                assert!(file.symlink_metadata().is_ok())
            }
        }
        v.unchanged()?;
        assert!(dir.identity_key(false)?.public_key() == identity.public_key());
        fs::remove_dir_all(tmp)?;
        Ok(())
    }
}
