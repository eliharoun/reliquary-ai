//! Read-only recovery evidence checks shared with standalone restoration.
#[cfg(unix)]
use crate::disk::checked_digest;
#[cfg(windows)]
use crate::fsx::windows_read::checked_digest;
use crate::{
    fsx::{Directory, Failure, Stamp},
    inspect::{self as scan, Reference},
    records::{self, Pin},
};
use std::{
    io::{self, Read},
    path::Path,
};
#[cfg(any(unix, all(windows, test)))]
pub(crate) mod metadata;
pub(crate) mod space;

type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(BAD) }
}
impl From<scan::Error> for Failure {
    fn from(e: scan::Error) -> Self {
        match e {
            scan::Error::Io(k) => Failure::io(k),
            scan::Error::Os(n) => io::Error::from_raw_os_error(n).into(),
            scan::Error::Cancelled => Failure::io(io::ErrorKind::Interrupted),
            _ => BAD,
        }
    }
}
pub(crate) fn maybe<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(None),
        Err(e) => Err(e),
    }
}
pub(crate) fn limited(dir: &Directory, path: &str, max: u64) -> Result<Option<Vec<u8>>> {
    let Some(f) = maybe(dir.read_path(path))? else {
        return Ok(None);
    };
    read_bounded(&f, Stamp::read(&f)?, max).map(Some)
}
pub(crate) fn read_bounded(mut f: &std::fs::File, stamp: Stamp, max: u64) -> Result<Vec<u8>> {
    ensure(Stamp::read(f)? == stamp)?;
    ensure(stamp.len <= max)?;
    let mut v = Vec::new();
    f.by_ref().take(max + 1).read_to_end(&mut v)?;
    ensure(stamp == Stamp::read(f)? && v.len() as u64 == stamp.len)?;
    Ok(v)
}
pub(crate) fn check_acceptance(raw: &[u8], pin: &Pin, key: &str) -> Result<()> {
    records::verify_acceptance(raw, pin, key, key).map_err(|_| BAD)?;
    let doc = records::parse(raw).map_err(|_| BAD)?;
    ensure(
        doc.as_object().is_some_and(|o| o.len() == 3)
            && serde_json::to_vec(&doc).map_err(|_| BAD)? == raw,
    )
}

// Local export inventory for accidental loss. The signed seal and acceptance
// remain authoritative. Older evidence folders have no inventory.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EvidenceFiles {
    pub(crate) guide_sha256: String,
    pub(crate) with_index: bool,
    pub(crate) acceptance_sha256: Option<String>,
}

pub struct Proof {
    held: Held,
    pub identity_sha256: String,
    #[cfg(unix)]
    pub(crate) descriptor: Option<String>,
    #[cfg(unix)]
    pub(crate) acceptance: Option<Vec<u8>>,
    pub pin: Pin,
    #[cfg(any(unix, all(windows, test)))]
    pub key: String,
    pub(crate) reference: Reference,
    pub(crate) signature: Vec<u8>,
}
impl Proof {
    pub fn read(folder: &Directory) -> Result<Self> {
        let before = Held::open(folder)?;
        let limited = |name: &str, max| {
            before
                .files
                .get(name)
                .map(|(f, s)| read_bounded(f, *s, max))
                .transpose()
        };
        let raw = limited("identity.json", 4096)?.ok_or(BAD)?;
        let value = records::parse(&raw).map_err(|_| BAD)?;
        let pin: Pin =
            serde_json::from_value(value.get("pin").ok_or(BAD)?.clone()).map_err(|_| BAD)?;
        let key = value
            .get("public_key")
            .and_then(|s| s.as_str())
            .ok_or(BAD)?
            .to_string();
        let record = limited("model.json", 16 << 20)?.ok_or(BAD)?;
        let signature = limited("model.json.sig", 1024)?.ok_or(BAD)?;
        let reference = Reference::new(
            pin.vault,
            &key,
            &record,
            std::str::from_utf8(&signature).map_err(|_| BAD)?,
            Some(&pin),
        )?;
        let manifest = reference.manifest();
        ensure(limited("SHA256SUMS", 16 << 20)?.as_deref() == Some(manifest.sums.as_bytes()))?;
        let index = before.files.get("index.bin");
        let acceptance = limited("acceptance.json", 4096)?;
        if let Some(raw) = &acceptance {
            check_acceptance(raw, &pin, &key)?;
        }
        if let Some(files) = value.get("export_files") {
            let files: EvidenceFiles = serde_json::from_value(files.clone()).map_err(|_| BAD)?;
            let guide = limited("README.txt", 65536)?.ok_or(BAD)?;
            ensure(
                files.guide_sha256 == records::digest(&guide)
                    && files.with_index == index.is_some()
                    && files.acceptance_sha256 == acceptance.as_deref().map(records::digest),
            )?;
        }
        if let Some((file, stamp)) = index {
            ensure(stamp.len == manifest.layout.index_bytes())?;
            ensure(
                manifest
                    .data
                    .pointer("/repair/index_sha256")
                    .and_then(|v| v.as_str())
                    == Some(checked_digest(file.try_clone()?, *stamp)?.as_str()),
            )?;
        }
        before.recheck(folder)?;
        Ok(Self {
            held: before,
            identity_sha256: records::digest(&raw),
            #[cfg(unix)]
            descriptor: value
                .get("vault_descriptor_sha256")
                .and_then(|x| x.as_str())
                .map(str::to_owned),
            #[cfg(unix)]
            acceptance,
            pin,
            #[cfg(any(unix, all(windows, test)))]
            key,
            reference,
            signature,
        })
    }

    /// Local approval binding only. Reopen every expected name, including
    /// optional members, while the reviewed descriptors are still held.
    #[cfg(unix)]
    pub fn observation(&self, folder: &Directory) -> Result<String> {
        self.recheck_files(folder)?;
        let stamps = self
            .held
            .files
            .iter()
            .map(|(name, (_, stamp))| (name, stamp))
            .collect::<Vec<_>>();
        Ok(records::digest(
            &serde_json::to_vec(&stamps).map_err(|_| BAD)?,
        ))
    }

    pub(crate) fn recheck_files(&self, folder: &Directory) -> Result<()> {
        #[cfg(unix)]
        folder.verify()?;
        self.held.recheck(folder)
    }
}

struct Held {
    files: std::collections::BTreeMap<&'static str, (std::fs::File, Stamp)>,
}
impl Held {
    fn open(folder: &Directory) -> Result<Self> {
        let mut files = std::collections::BTreeMap::new();
        for name in [
            "identity.json",
            "model.json",
            "model.json.sig",
            "SHA256SUMS",
            "index.bin",
            "acceptance.json",
            "README.txt",
        ] {
            if let Some(f) = maybe(folder.read(name))? {
                let stamp = Stamp::read(&f)?;
                files.insert(name, (f, stamp));
            }
        }
        Ok(Self { files })
    }
    fn recheck(&self, folder: &Directory) -> Result<()> {
        let current = Self::open(folder)?;
        ensure(current.files.len() == self.files.len())?;
        for (name, (f, stamp)) in &self.files {
            ensure(
                Stamp::read(f)? == *stamp
                    && current.files.get(name).is_some_and(|(_, s)| s == stamp),
            )?;
        }
        Ok(())
    }
}

/// Check internal consistency only. The caller must confirm the identity independently.
pub fn verify_export(path: &Path) -> Result<(Pin, String)> {
    let root = Directory::absolute(path)?;
    let proof = Proof::read(&root)?;
    ensure(Directory::absolute(path)?.identity() == root.identity())?;
    Ok((proof.pin, proof.identity_sha256))
}

/// Verify the model without a profile, comparing an external digest when supplied.
pub fn verify_model(
    model: &Path,
    evidence: &Path,
    expected: Option<&str>,
) -> Result<(crate::reader::Check, bool, String)> {
    let root = Directory::absolute(model)?;
    let folder = Directory::absolute(evidence)?;
    root.separate(&folder)?;
    let proof = Proof::read(&folder)?;
    ensure(expected.is_none_or(|hash| hash == proof.identity_sha256))?;
    let (check, external) = proof.scan_with_evidence(&root, &folder)?;
    proof.held.recheck(&folder)?;
    ensure(Directory::absolute(evidence)?.identity() == folder.identity())?;
    ensure(Directory::absolute(model)?.identity() == root.identity())?;
    Ok((check, external, proof.identity_sha256))
}
#[cfg(all(test, unix))]
#[test]
fn recheck_rejects_substitution_and_new_optional_files() -> Result<()> {
    let base = std::env::temp_dir().canonicalize()?;
    let name = uuid::Uuid::now_v7().to_string();
    let folder = Directory::absolute(&base)?.mkdir(&name)?;
    let path = base.join(name);
    folder.put_new("model.json", b"same")?;
    let held = Held::open(&folder)?;
    held.recheck(&folder)?;
    std::fs::rename(path.join("model.json"), path.join("old"))?;
    folder.put_new("model.json", b"same")?;
    assert!(held.recheck(&folder).is_err());
    let updated = Held::open(&folder)?;
    folder.put_new("index.bin", b"new")?;
    assert!(updated.recheck(&folder).is_err());
    std::fs::remove_dir_all(path)?;
    Ok(())
}
