//! A disposable, private copy. Only one reviewed session program may temporarily gain owner execute permission.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod lease;
#[cfg(target_os = "macos")]
mod matrix;
use super::*;
use std::collections::BTreeMap;

pub struct SessionTree {
    root: Directory,
    name: String,
    files: BTreeMap<String, Stamp>,
    dirs: BTreeMap<String, Object>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    program: Option<(String, File)>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    sealed: bool,
    removed: bool,
    incomplete: bool,
}

impl SessionTree {
    pub fn new(home: &Directory) -> Result<Self> {
        home.require_local_write()?;
        let name = format!("session-{}", crate::fsx::temporary()?);
        let root = home.mkdir(&name)?;
        Ok(Self {
            root,
            name,
            files: BTreeMap::new(),
            dirs: BTreeMap::new(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            program: None,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            sealed: false,
            removed: false,
            incomplete: false,
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return only an original copy stamp, after matching the current file.
    #[cfg(target_os = "macos")]
    pub fn data_stamp(&self, name: &str) -> Result<Stamp> {
        ensure(!self.removed && !self.incomplete && !self.sealed)?;
        let stamp = *self.files.get(name).ok_or(INVALID)?;
        ensure(Stamp::read(&self.root.read_path(name)?)? == stamp)?;
        Ok(stamp)
    }

    pub fn copy(
        &mut self,
        path: &str,
        source: File,
        expected: Stamp,
        digest: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        ensure(!self.sealed)?;
        ensure(!self.incomplete && !self.removed)?;
        self.incomplete = true;
        ensure(
            paths::valid(path)
                && path.split('/').count() <= 12
                && !self.files.contains_key(path)
                && self.files.len() < 4096
                && expected.len > 0
                && Stamp::read(&source)? == expected,
        )?;
        self.root.controlled()?;
        let mut parent = self.root.copy_handle()?;
        let mut prefix = String::new();
        let mut parts = path.split('/').peekable();
        let leaf = loop {
            let part = parts.next().ok_or(INVALID)?;
            if parts.peek().is_none() {
                break part;
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            parent = if let Some(id) = self.dirs.get(&prefix) {
                let dir = parent.child(part)?;
                ensure(dir.identity() == *id)?;
                dir
            } else {
                let dir = parent.mkdir(part)?;
                self.dirs.insert(prefix.clone(), dir.identity());
                dir
            };
            parent.controlled()?;
        };
        let mut dst = parent.fresh(leaf)?;
        let mut remaining = expected.len;
        let mut budget = 0u64;
        let copied = Directory::copy_into(source, &mut dst, expected, digest, |bytes| {
            if cancelled() {
                return Err(Failure::io(io::ErrorKind::Interrupted));
            }
            if budget < bytes {
                if parent.available()?.1 < remaining.saturating_add(2 << 30) {
                    return Err(Failure::io(io::ErrorKind::StorageFull));
                }
                budget = 8 << 20;
            }
            remaining = remaining.checked_sub(bytes).ok_or(INVALID)?;
            budget = budget.checked_sub(bytes).ok_or(INVALID)?;
            Ok(())
        });
        // Track the exact open file even when the transfer was interrupted.
        let stamp = Stamp::read(&dst)?;
        self.files.insert(path.to_owned(), stamp);
        copied?;
        parent.finish(leaf, dst)?;
        parent.require_private_data(leaf)?;
        ensure(stamp == Stamp::read(&parent.read(leaf)?)? && stamp.len == expected.len)?;
        self.incomplete = false;
        Ok(())
    }

    /// Only a fixed reference to the verified private weight copy is allowed.
    pub fn ollama_recipe(&mut self) -> Result<()> {
        ensure(
            !self.removed
                && !self.incomplete
                && self.files.len() == 1
                && self.files.contains_key("weights.gguf"),
        )?;
        self.root.checked_tree(&self.files)?;
        self.incomplete = true;
        self.root.put_new("Modelfile", b"FROM ./weights.gguf\n")?;
        self.root.require_private_data("Modelfile")?;
        let file = self.root.read("Modelfile")?;
        let stamp = Stamp::read(&file)?;
        ensure(
            stamp.len == 20
                && crate::records::hex_digest(crate::disk::sha(file)?)
                    == crate::records::digest(b"FROM ./weights.gguf\n"),
        )?;
        self.files.insert("Modelfile".into(), stamp);
        self.incomplete = false;
        Ok(())
    }

    pub fn verify_ollama(&self, path: &std::path::Path) -> Result<()> {
        self.verify(path)?;
        ensure(
            self.files.len() == 2
                && self.files.contains_key("weights.gguf")
                && self
                    .files
                    .get("Modelfile")
                    .is_some_and(|stamp| stamp.len == 20)
                && crate::records::hex_digest(crate::disk::sha(self.root.read("Modelfile")?)?)
                    == crate::records::digest(b"FROM ./weights.gguf\n"),
        )
    }

    pub fn verify(&self, path: &std::path::Path) -> Result<()> {
        ensure(
            !self.removed
                && !self.incomplete
                && Directory::absolute(path)?.identity() == self.root.identity(),
        )?;
        for (name, id) in &self.dirs {
            ensure(self.root.relative(name, false)?.identity() == *id)?;
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some((name, file)) = &self.program {
            ensure(
                file.metadata()?.mode() & 0o7777 == 0o500
                    && self.files.get(name) == Some(&Stamp::read(file)?),
            )?;
        }
        self.root.checked_tree(&self.files)
    }

    /// Require a private, non-executable tree and independently re-read each
    /// staged file against its expected digest. Never accept a subset.
    pub fn verify_data(
        &self,
        path: &std::path::Path,
        expected: &BTreeMap<String, (u64, String)>,
    ) -> Result<()> {
        self.verify_data_guarded(path, expected, || Ok(()))
    }

    pub fn verify_data_guarded(
        &self,
        path: &std::path::Path,
        expected: &BTreeMap<String, (u64, String)>,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> Result<()> {
        check()?;
        self.verify(path)?;
        ensure(self.files.len() == expected.len())?;
        self.root.checked_data_tree(&self.files)?;
        for (name, (size, digest)) in expected {
            let stamp = self.files.get(name).ok_or(INVALID)?;
            ensure(*size == stamp.len)?;
            let file = self.root.read_path(name)?;
            ensure(Stamp::read(&file)? == *stamp)?;
            let hash = crate::disk::digest_prefix_guarded(file, *stamp, *size, &mut check)?;
            ensure(crate::records::hex_digest(hash) == *digest)?;
        }
        check()?;
        self.root.checked_data_tree(&self.files)?;
        self.verify(path)
    }

    pub fn remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        self.disarm_session_server()?;
        self.root.controlled()?;
        for (name, id) in &self.dirs {
            ensure(self.root.relative(name, false)?.identity() == *id)?;
        }
        if !self.files.is_empty() {
            self.root.checked_tree(&self.files)?;
        }
        self.root
            .unlink_reviewed(&self.files, &self.dirs, |_| self.root.verify())?;
        self.removed = true;
        Ok(())
    }
}
impl Drop for SessionTree {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[test]
fn staged_copy_cleanup() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::MetadataExt;
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = crate::fsx::temporary()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(&name);
    let bytes = vec![42; 150000];
    home.put_new("data", &bytes)?;
    let stamp = Stamp::read(&home.read("data")?)?;
    let sha = crate::records::digest(&bytes);
    for mode in ["normal", "cancel", "digest", "swap", "extra"] {
        let mut stage = SessionTree::new(&home)?;
        let root = path.join(stage.name());
        let mut n = 0;
        let result = stage.copy(
            "bin/server",
            home.read("data")?,
            stamp,
            if mode == "digest" { "bad" } else { &sha },
            || {
                n += 1;
                mode == "cancel" && n > 1
            },
        );
        if matches!(mode, "cancel" | "digest") {
            assert!(result.is_err());
            assert!(stage.verify(&root).is_err());
            drop(stage);
            assert!(!root.exists());
            continue;
        }
        result?;
        stage.copy("bin/library", home.read("data")?, stamp, &sha, || false)?;
        stage.verify(&root)?;
        let mut expected = BTreeMap::from([("bin/server".to_owned(), (stamp.len, sha.clone()))]);
        assert!(stage.verify_data(&root, &expected).is_err());
        expected.insert("bin/library".to_owned(), (stamp.len, "0".repeat(64)));
        assert!(stage.verify_data(&root, &expected).is_err());
        expected.insert("bin/library".to_owned(), (stamp.len, sha.clone()));
        stage.verify_data(&root, &expected)?;
        let mut calls = 0;
        let stopped = stage.verify_data_guarded(&root, &expected, || {
            calls += 1;
            if calls == 2 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        assert!(matches!(
            stopped,
            Err(Failure(io::ErrorKind::Interrupted, ..))
        ));
        stage.verify_data(&root, &expected)?;
        let server = root.join("bin/server");
        assert_eq!(server.metadata()?.mode() & 0o7777, 0o600);
        assert_ne!(server.metadata()?.ino(), stamp.inode);
        if mode == "normal" {
            stage.remove()?;
            assert!(!root.exists());
        } else {
            if mode == "swap" {
                std::fs::rename(&server, path.join("old"))?;
                std::fs::write(&server, &bytes)?;
            } else {
                std::fs::write(root.join("external"), b"keep")?;
            }
            assert!(stage.verify(&root).is_err());
            assert!(stage.verify_data(&root, &expected).is_err());
            assert!(stage.remove().is_err());
            drop(stage);
            assert!(root.exists());
            if mode == "extra" {
                assert_eq!(std::fs::read(server)?, bytes);
                assert_eq!(std::fs::read(root.join("external"))?, b"keep");
            } else {
                assert_eq!(std::fs::read(server)?, bytes);
            }
        }
    }
    assert_eq!(Stamp::read(&home.read("data")?)?, stamp);
    std::fs::remove_dir_all(path)?;
    Ok(())
}
