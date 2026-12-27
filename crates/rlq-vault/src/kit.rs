//! Offline recovery media is stored as inert bytes. Never extract or run it.
use crate::{
    fsx::{self, Directory, Failure, Phase},
    layout::Vault,
    records,
};
use base64::prelude::*;
use ed25519_dalek::Signature;
use std::io::{self, Read, Write};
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
    manifest: Manifest,
    raw: Vec<u8>,
    signature: Vec<u8>,
    key: String,
}
fn bounded(d: &Directory, name: &str, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    d.read(name)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(BAD);
    }
    Ok(bytes)
}
impl Media {
    pub fn verify(source: Directory, key: &str) -> Result<Self> {
        let raw = bounded(&source, "kit.json", 4096)?;
        let signature = bounded(&source, "kit.sig", 88)?;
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
        if archive.metadata()?.len() != manifest.size
            || records::hex_digest(crate::disk::sha(archive)?) != manifest.sha256
        {
            return Err(BAD);
        }
        Ok(Self {
            source,
            manifest,
            raw,
            signature,
            key: key.into(),
        })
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
    fn compare(&self, dir: Directory) -> Result<()> {
        if dir.entries()?.len() != 3 {
            return Err(BAD);
        }
        let observed = Self::verify(dir, &self.key)?;
        if observed.raw != self.raw || observed.signature != self.signature {
            return Err(BAD);
        }
        Ok(())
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
    pub fn install(&self, v: &Vault, host: Uuid, present: bool) -> Result<()> {
        let tx = v.writer(host)?;
        v.recovery.require_local_write()?;
        if self.present(&v.recovery)? != present {
            return Err(BAD);
        }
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
        if file.read(&mut [0])? != 0 {
            return Err(BAD);
        }
        stage.finish(FILE, out)?;
        let identity = stage.identity();
        self.compare(stage)?;
        tx.record(op, Phase::Prepared, "kit")?;
        tx.verify()?;
        v.staging
            .promote(&name, identity, &v.recovery, &self.leaf())?;
        tx.record(op, Phase::Promoted, "kit")?;
        if !self.present(&v.recovery)? {
            return Err(BAD);
        }
        tx.record(op, Phase::Completed, "kit")
    }
}
