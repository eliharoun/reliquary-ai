//! Apply to every header before extraction. A verified byte stream does
//! not establish an executable trust root.
use rlq_vault::{paths, records};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Executable,
    Symlink,
    Hardlink,
    Device,
    Installer,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unsafe,
    Limit,
    Content,
}
mod bundle;
pub use bundle::Report;
#[derive(Default)]
pub struct Inventory {
    files: BTreeMap<String, u64>,
    total: u64,
    hashes: BTreeMap<String, String>,
    programs: std::collections::BTreeSet<String>,
    directories: BTreeMap<String, String>,
    folded: std::collections::BTreeSet<String>,
}
impl Inventory {
    pub fn add(&mut self, path: &str, kind: Kind, bytes: u64) -> Result<(), Error> {
        self.insert_member(path, kind, bytes, None)
    }
    fn insert_member(
        &mut self,
        path: &str,
        kind: Kind,
        bytes: u64,
        additional_program: Option<&str>,
    ) -> Result<(), Error> {
        let total = self.total.checked_add(bytes).ok_or(Error::Limit)?;
        if self.files.len() >= 4096
            || path.len() > 512
            || path.split('/').count() > 12
            || bytes > 4 << 30
            || total > 16 << 30
        {
            return Err(Error::Limit);
        }
        if !path.is_ascii()
            || !paths::valid(path)
            || path.split('/').any(|p| {
                matches!(
                    p.to_ascii_lowercase().as_str(),
                    "engine.json" | "repair" | ".reliquary" | "sha256sums" | "model.json"
                )
            })
        {
            return Err(Error::Unsafe);
        }
        let leaf = path
            .rsplit('/')
            .next()
            .ok_or(Error::Unsafe)?
            .to_ascii_lowercase();
        let program = additional_program == Some(path)
            || matches!(
                leaf.as_str(),
                "llama-server" | "llama-server.exe" | "llama-cli" | "llama-cli.exe"
            );
        if !matches!(kind, Kind::File | Kind::Executable)
            || program != (kind == Kind::Executable)
            || (!program
                && [
                    "exe", "cmd", "bat", "com", "ps1", "sh", "msi", "vbs", "lnk", "desktop",
                    "command",
                ]
                .iter()
                .any(|ext| leaf.ends_with(&format!(".{ext}"))))
        {
            return Err(Error::Unsafe);
        }
        // ASCII-only names permit incremental collision checks without
        // rebuilding the entire tree for every untrusted member.
        let key = path.to_ascii_lowercase();
        if self.folded.contains(&key) || self.directories.contains_key(&key) {
            return Err(Error::Unsafe);
        }
        let mut parents = Vec::new();
        for (i, _) in path.match_indices('/') {
            let parent = path.get(..i).ok_or(Error::Unsafe)?;
            let lower = parent.to_ascii_lowercase();
            if self.folded.contains(&lower)
                || self
                    .directories
                    .get(&lower)
                    .is_some_and(|name| name != parent)
            {
                return Err(Error::Unsafe);
            }
            parents.push((lower, parent.to_owned()));
        }
        self.directories.extend(parents);
        self.folded.insert(key);
        if program {
            self.programs.insert(path.to_owned());
        }
        self.files.insert(path.to_owned(), bytes);
        self.total = total;
        Ok(())
    }
    pub fn verify(
        &self,
        path: &str,
        stream: impl Read,
        expected: Option<&str>,
    ) -> Result<String, Error> {
        let length = *self.files.get(path).ok_or(Error::Unsafe)?;
        readback(stream, length, expected)
    }
}
pub(crate) fn readback(
    stream: impl Read,
    length: u64,
    expected: Option<&str>,
) -> Result<String, Error> {
    readback_into(stream, length, expected, |_| Ok(()))
}
fn readback_into(
    mut stream: impl Read,
    length: u64,
    expected: Option<&str>,
    mut block: impl FnMut(&[u8]) -> Result<(), Error>,
) -> Result<String, Error> {
    let mut hash = Sha256::new();
    let mut bounded = (&mut stream).take(length.checked_add(1).ok_or(Error::Limit)?);
    let mut buffer = [0u8; 32768];
    let mut n = 0u64;
    loop {
        let read = bounded.read(&mut buffer).map_err(|_| Error::Content)?;
        if read == 0 {
            break;
        }
        let bytes = buffer.get(..read).ok_or(Error::Content)?;
        hash.update(bytes);
        block(bytes)?;
        n = n.checked_add(read as u64).ok_or(Error::Content)?;
    }
    let digest = records::hex_digest(hash.finalize().into());
    if n != length || expected.is_some_and(|d| d != digest) {
        return Err(Error::Content);
    }
    Ok(digest)
}

#[test]
fn bounded_readback() {
    let mut inv = Inventory::default();
    assert!(inv.add("LICENSE", Kind::File, 3).is_ok());
    for raw in [b"ab".as_slice(), b"abcd".as_slice()] {
        assert_eq!(inv.verify("LICENSE", raw, None), Err(Error::Content));
    }
    assert_eq!(
        inv.verify("LICENSE", &b"abc"[..], Some("bad")),
        Err(Error::Content)
    );
    assert_eq!(
        inv.verify("LICENSE", &b"abc"[..], None),
        Ok(records::digest(b"abc"))
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn f17_hostile_entries() {
        for path in [
            "../model",
            "/absolute",
            "C:/bad",
            "a\\b",
            "a//b",
            "bin/con",
            "bin/.",
            "bin/../file",
            "engine.json",
            "tools/postinstall.sh",
        ] {
            assert!(
                Inventory::default().add(path, Kind::File, 1).is_err(),
                "{path}"
            );
        }
        for kind in [Kind::Symlink, Kind::Hardlink, Kind::Device, Kind::Installer] {
            assert!(
                Inventory::default()
                    .add("bin/llama-server", kind, 1)
                    .is_err()
            );
        }
        let mut files = Inventory::default();
        assert!(files.add("bin/llama-server", Kind::Executable, 1).is_ok());
        assert!(files.add("Bin/LLAMA-SERVER", Kind::File, 1).is_err());
        assert!(files.add("bin", Kind::File, 1).is_err());
        assert!(files.add("data", Kind::File, u64::MAX).is_err());
    }
}

#[cfg(test)]
mod bundle_tests;

#[cfg(any(unix, windows))]
#[path = "archive/stored/inspection.rs"]
mod inspection;
#[cfg(any(unix, windows))]
pub use inspection::{DependencyStatus, PortableInspectionError, inspect_portable_engine};

mod portable;
pub use portable::{
    PortableError, PortableManifest, verify_portable_engine, verify_portable_source,
};

#[cfg(unix)]
pub mod stored;
