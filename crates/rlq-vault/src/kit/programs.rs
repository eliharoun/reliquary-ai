//! Read-only comparison with detached release evidence. No execution authority.
use super::{BAD, Directory, Result, Stamp, TARGETS, bounded, records};
#[cfg(unix)]
use crate::disk::checked_digest;
#[cfg(windows)]
use crate::fsx::windows_read::checked_digest;
use base64::prelude::*;
use ed25519_dalek::Signature;
use std::{collections::BTreeMap, path::Path};

const LAUNCHERS: [&str; 3] = [
    "Start on Mac.command",
    "Start on Windows.cmd",
    "start-on-linux.sh",
];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    version: u8,
    release: String,
    files: BTreeMap<String, Entry>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    size: u64,
    sha256: String,
}

#[derive(serde::Serialize)]
pub struct Observation {
    programs_sha256: String,
    signer_sha256: String,
    release: String,
    files_checked: usize,
    bytes: u64,
}

fn inventory(root: &Directory) -> Result<BTreeMap<String, Stamp>> {
    let mut files = BTreeMap::new();
    for name in LAUNCHERS {
        files.insert(name.to_owned(), Stamp::read(&root.read(name)?)?);
    }
    let programs = root.child("reliquary")?;
    let mut expected = TARGETS.map(|name| (name.to_owned(), true));
    expected.sort_unstable();
    #[cfg(windows)]
    programs.check_names(&expected)?;
    #[cfg(unix)]
    if programs.entries()? != expected {
        return Err(BAD);
    }
    for target in TARGETS {
        let dir = programs.child(target)?;
        let name = if target == "x86_64-pc-windows-msvc" {
            "reliquary.exe"
        } else {
            "reliquary"
        };
        #[cfg(windows)]
        dir.check_names(&[(name.to_owned(), false)])?;
        #[cfg(unix)]
        if dir.entries()? != [(name.to_owned(), false)] {
            return Err(BAD);
        }
        files.insert(
            format!("reliquary/{target}/{name}"),
            Stamp::read(&dir.read(name)?)?,
        );
    }
    Ok(files)
}

pub fn verify(root_path: &Path, evidence_path: &Path, key: &str) -> Result<Observation> {
    verify_inner(root_path, evidence_path, key, || Ok(()))
}

fn verify_inner(
    root_path: &Path,
    evidence_path: &Path,
    key: &str,
    after_hash: impl FnOnce() -> Result<()>,
) -> Result<Observation> {
    let root = Directory::absolute(root_path)?;
    let evidence = Directory::absolute(evidence_path)?;
    root.separate(&evidence)?;
    let (raw, manifest_stamp) = bounded(&evidence, "programs.json", 65536)?;
    let (encoded, proof_stamp) = bounded(&evidence, "programs.sig", 88)?;
    let proof = Signature::from_slice(&BASE64_STANDARD.decode(encoded).map_err(|_| BAD)?)
        .map_err(|_| BAD)?;
    let signer = records::public(key).map_err(|_| BAD)?;
    let message = [b"Reliquary-ai portable programs v1\n".as_slice(), &raw].concat();
    signer.verify_strict(&message, &proof).map_err(|_| BAD)?;
    let signed: Inventory =
        serde_json::from_value(records::parse(&raw).map_err(|_| BAD)?).map_err(|_| BAD)?;
    if signed.version != 1
        || signed.release != env!("CARGO_PKG_VERSION")
        || signed.files.len() != TARGETS.len() + LAUNCHERS.len()
    {
        return Err(BAD);
    }
    // Only the fixed layout above supplies paths to the filesystem.
    let observed = inventory(&root)?;
    let mut bytes = 0_u64;
    for (path, stamp) in &observed {
        let entry = signed.files.get(path).ok_or(BAD)?;
        let limit = if path.contains('/') {
            512 << 20
        } else {
            64 << 10
        };
        if entry.size == 0 || entry.size > limit || entry.size != stamp.len {
            return Err(BAD);
        }
        let file = match path.rsplit_once('/') {
            Some((parent, name)) => root.relative(parent, false)?.read(name)?,
            None => root.read(path)?,
        };
        if checked_digest(file, *stamp)? != entry.sha256 {
            return Err(BAD);
        }
        bytes = bytes.checked_add(entry.size).ok_or(BAD)?;
    }
    after_hash()?;
    if inventory(&root)? != observed
        || Stamp::read(&evidence.read("programs.json")?)? != manifest_stamp
        || Stamp::read(&evidence.read("programs.sig")?)? != proof_stamp
        || Directory::absolute(root_path)?.identity() != root.identity()
        || Directory::absolute(evidence_path)?.identity() != evidence.identity()
    {
        return Err(BAD);
    }
    Ok(Observation {
        programs_sha256: records::digest(&raw),
        signer_sha256: records::digest(signer.as_bytes()),
        release: signed.release,
        files_checked: observed.len(),
        bytes,
    })
}

#[cfg(all(test, unix))]
#[test]
fn check_held_files_after_hashing() -> Result<()> {
    use ed25519_dalek::{Signer, SigningKey};
    use std::fs;
    let base = std::env::temp_dir().canonicalize()?;
    let name = uuid::Uuid::now_v7().to_string();
    let temp = Directory::absolute(&base)?.mkdir(&name)?;
    let root = base.join(&name);
    let drive = temp.mkdir("drive")?;
    let evidence = temp.mkdir("evidence")?;
    let programs = drive.mkdir("reliquary")?;
    let payload = b"inert";
    for script in LAUNCHERS {
        drive.put_new(script, payload)?;
    }
    for target in TARGETS {
        let binary = if target.contains("windows") {
            "reliquary.exe"
        } else {
            "reliquary"
        };
        programs.mkdir(target)?.put_new(binary, payload)?;
    }
    let files = inventory(&drive)?
        .into_keys()
        .map(|path| {
            (
                path,
                serde_json::json!({
                    "size":payload.len(), "sha256":records::digest(payload)
                }),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let raw = serde_json::to_vec(&serde_json::json!({
        "version":1,"release":env!("CARGO_PKG_VERSION"),"files":files
    }))
    .map_err(|_| BAD)?;
    let signer = SigningKey::from_bytes(&[42; 32]);
    let key = format!(
        "ed25519:{}",
        BASE64_STANDARD.encode(signer.verifying_key().as_bytes())
    );
    let proof = signer.sign(&[b"Reliquary-ai portable programs v1\n".as_slice(), &raw].concat());
    evidence.put_new("programs.json", &raw)?;
    evidence.put_new(
        "programs.sig",
        BASE64_STANDARD.encode(proof.to_bytes()).as_bytes(),
    )?;
    let volume = root.join("drive");
    let source = root.join("evidence");
    assert_eq!(verify(&volume, &source, &key)?.files_checked, 8);
    let observed = verify_inner(&volume, &source, &key, || {
        fs::rename(volume.join("start-on-linux.sh"), root.join("old"))?;
        drive.put_new("start-on-linux.sh", payload)
    });
    assert!(observed.is_err() && root.join("old").exists());
    verify(&volume, &source, &key)?;
    let observed = verify_inner(&volume, &source, &key, || {
        fs::rename(&source, root.join("retired"))?;
        temp.mkdir("evidence")?;
        Ok(())
    });
    assert!(observed.is_err() && root.join("retired").exists());
    fs::remove_dir_all(root)?;
    Ok(())
}
