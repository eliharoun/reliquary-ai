//! Offline recovery media is stored as inert bytes. Never extract or run it.
pub mod programs;
use crate::{
    fsx::{self, Directory, Failure, Phase, Stamp},
    records,
};
use base64::prelude::*;
use ed25519_dalek::Signature;
use std::io::{self, Read, Write};
use std::path::Path;
use uuid::Uuid;

pub const TARGETS: [&str; 5] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-unknown-linux-musl",
    "x86_64-unknown-linux-musl",
];
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
const FILE: &str = "kit.tar.gz";
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    targets: Vec<String>,
    size: u64,
    sha256: String,
}
pub struct Media {
    source: Directory,
    stamps: [Stamp; 3],
    manifest: Manifest,
    raw: Vec<u8>,
    signature: Vec<u8>,
    key: String,
}
fn bounded(d: &Directory, name: &str, limit: u64) -> Result<(Vec<u8>, Stamp)> {
    let file = d.read(name)?;
    let stamp = Stamp::read(&file)?;
    let mut bytes = Vec::new();
    (&file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit || bytes.len() as u64 != stamp.len || Stamp::read(&file)? != stamp
    {
        return Err(BAD);
    }
    Ok((bytes, stamp))
}
impl Media {
    pub fn verify(source: Directory, key: &str) -> Result<Self> {
        let (raw, record) = bounded(&source, "kit.json", 4096)?;
        let (signature, proof) = bounded(&source, "kit.sig", 88)?;
        let sig = Signature::from_slice(&BASE64_STANDARD.decode(&signature).map_err(|_| BAD)?)
            .map_err(|_| BAD)?;
        let message = [b"Reliquary-ai recovery kit v1\n".as_slice(), raw.as_slice()].concat();
        records::public(key)
            .map_err(|_| BAD)?
            .verify_strict(&message, &sig)
            .map_err(|_| BAD)?;
        let manifest: Manifest =
            serde_json::from_value(records::parse(&raw).map_err(|_| BAD)?).map_err(|_| BAD)?;
        let unique = manifest
            .targets
            .iter()
            .collect::<std::collections::BTreeSet<_>>();
        if manifest.version != 1
            || manifest.size == 0
            || manifest.size > 16 << 30
            || unique.is_empty()
            || unique.len() != manifest.targets.len()
            || manifest
                .targets
                .iter()
                .any(|name| !TARGETS.contains(&name.as_str()))
        {
            return Err(BAD);
        }
        let archive = source.read(FILE)?;
        let payload = Stamp::read(&archive)?;
        if payload.len != manifest.size
            || crate::disk::checked_digest(archive, payload)? != manifest.sha256
        {
            return Err(BAD);
        }
        let media = Self {
            source,
            stamps: [record, proof, payload],
            manifest,
            raw,
            signature,
            key: key.into(),
        };
        media.unchanged()?;
        Ok(media)
    }
    fn unchanged(&self) -> Result<()> {
        self.source.verify()?;
        for (name, stamp) in ["kit.json", "kit.sig", FILE].into_iter().zip(self.stamps) {
            if Stamp::read(&self.source.read(name)?)? != stamp {
                return Err(BAD);
            }
        }
        Ok(())
    }
    pub fn check_source(&self, path: &Path) -> Result<()> {
        if Directory::absolute(path)?.identity() != self.source.identity() {
            return Err(BAD);
        }
        self.unchanged()
    }
    fn stored(&self) -> Result<()> {
        self.source.require_vault_write()?;
        if self.source.entries()?
            != [
                ("kit.json".to_owned(), false),
                ("kit.sig".to_owned(), false),
                (FILE.to_owned(), false),
            ]
        {
            return Err(BAD);
        }
        for name in ["kit.json", "kit.sig", FILE] {
            self.source.require_private_data(name)?;
        }
        self.unchanged()
    }
    pub fn id(&self) -> String {
        records::digest(&self.raw)
    }
    pub fn targets(&self) -> &[String] {
        &self.manifest.targets
    }
    pub fn archive_bytes(&self) -> u64 {
        self.manifest.size
    }
    pub fn bytes(&self) -> u64 {
        self.manifest.size + self.signature.len() as u64 + self.raw.len() as u64
    }
    pub fn cost(&self, unit: u64, free: u64) -> Result<u64> {
        let charged = fsx::space(
            [
                self.manifest.size,
                self.signature.len() as u64,
                self.raw.len() as u64,
                65536,
            ],
            unit,
            free,
            false,
        )
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        charged.checked_sub(2 << 30).ok_or(BAD)
    }
    fn leaf(&self) -> String {
        format!("kit-{}", self.id())
    }
    fn compare(&self, dir: Directory) -> Result<Self> {
        if dir.entries()?.len() != 3 {
            return Err(BAD);
        }
        let observed = Self::verify(dir, &self.key)?;
        if observed.raw != self.raw || observed.signature != self.signature {
            return Err(BAD);
        }
        observed.stored()?;
        Ok(observed)
    }
    pub fn present(&self, recovery: &Directory) -> Result<bool> {
        match recovery.child(&self.leaf()) {
            Ok(dir) => {
                self.compare(dir)?;
                Ok(true)
            }
            Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(false),
            Err(e) => Err(e),
        }
    }
    pub fn install(
        &self,
        tx: &crate::layout::Transaction<'_>,
        present: bool,
        path: &Path,
    ) -> Result<()> {
        let v = tx.vault();
        tx.verify()?;
        v.recovery.require_vault_write()?;
        if self.present(&v.recovery)? != present {
            return Err(BAD);
        }
        self.check_source(path)?;
        if present {
            return Ok(());
        }
        let op = Uuid::now_v7();
        let name = op.to_string();
        tx.record(op, Phase::Intent, "kit")?;
        let stage = v.staging.mkdir(&name)?;
        let (unit, free) = stage.available()?;
        self.cost(unit, free)?;
        stage.put_new("kit.json", &self.raw)?;
        stage.put_new("kit.sig", &self.signature)?;
        let mut out = stage.fresh(FILE)?;
        let mut file = self.source.read(FILE)?;
        let [_, _, expected] = self.stamps;
        if Stamp::read(&file)? != expected {
            return Err(BAD);
        }
        let mut buf = vec![0; 1 << 20];
        let mut remaining = self.manifest.size;
        while remaining > 0 {
            tx.verify()?;
            let (unit, free) = stage.available()?;
            fsx::space([remaining], unit, free, false)
                .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
            let n = remaining.min(buf.len() as u64) as usize;
            let piece = buf.get_mut(..n).ok_or(BAD)?;
            file.read_exact(piece)?;
            out.write_all(piece)?;
            remaining -= n as u64;
        }
        if file.read(&mut [0])? != 0 || Stamp::read(&file)? != expected {
            return Err(BAD);
        }
        stage.finish(FILE, out)?;
        let identity = stage.identity();
        let staged = self.compare(stage)?;
        tx.record(op, Phase::Prepared, "kit")?;
        self.check_source(path)?;
        staged.stored()?;
        tx.verify()?;
        v.staging
            .promote(&name, identity, &v.recovery, &self.leaf())?;
        tx.record(op, Phase::Promoted, "kit")?;
        let saved = v.recovery.child(&self.leaf())?;
        if saved.identity() != identity || self.compare(saved)?.stamps != staged.stamps {
            return Err(BAD);
        }
        tx.record(op, Phase::Completed, "kit")
    }
}

#[cfg(test)]
#[test]
fn recovery_media_keeps_the_verified_source() -> Result<()> {
    use ed25519_dalek::{Signer, SigningKey};
    use std::fs;
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(Uuid::now_v7().to_string());
    fs::create_dir(&root)?;
    let path = root.join("source");
    let dir = Directory::absolute(&root)?.mkdir("source")?;
    let signer = SigningKey::from_bytes(&[24; 32]);
    let public = format!(
        "ed25519:{}",
        BASE64_STANDARD.encode(signer.verifying_key().as_bytes())
    );
    let payload = b"inert";
    let raw = serde_json::to_vec(&serde_json::json!({
        "version":1,"targets":["aarch64-apple-darwin"],
        "size":payload.len(),"sha256":records::digest(payload)
    }))
    .map_err(|_| BAD)?;
    let signed = signer.sign(&[b"Reliquary-ai recovery kit v1\n".as_slice(), &raw].concat());
    dir.put_new(FILE, payload)?;
    dir.put_new("kit.json", &raw)?;
    dir.put_new(
        "kit.sig",
        BASE64_STANDARD.encode(signed.to_bytes()).as_bytes(),
    )?;
    let review = || Media::verify(Directory::absolute(&path)?, &public);
    for name in ["kit.json", "kit.sig", FILE] {
        let media = review()?;
        media.check_source(&path)?;
        media.stored()?;
        let moved = root.join(name);
        fs::rename(path.join(name), &moved)?;
        dir.put_new(name, &fs::read(moved)?)?;
        assert!(media.check_source(&path).is_err());
        assert!(media.stored().is_err());
    }
    let media = review()?;
    fs::rename(&path, root.join("moved"))?;
    fs::create_dir(&path)?;
    assert!(media.check_source(&path).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}
