use super::{BAD, Directory, Result, Stamp, TARGETS, bounded, records};
#[cfg(unix)]
use crate::disk::checked_digest;
#[cfg(windows)]
use crate::fsx::windows_read::checked_digest;
#[cfg(unix)]
use crate::fsx::{self, Failure, Phase};
use base64::prelude::*;
use ed25519_dalek::Signature;
#[cfg(unix)]
use std::{
    io::{self, Read},
    path::Path,
};
#[cfg(unix)]
use uuid::Uuid;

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
    #[cfg(unix)]
    signature: Vec<u8>,
    #[cfg(unix)]
    key: String,
}
impl Media {
    /// Keep the exact handles and observations authenticated by verify_installed.
    #[cfg(unix)]
    pub(crate) fn into_removal(self) -> (Directory, [(&'static str, Stamp, String); 3]) {
        let [record, proof, payload] = self.stamps;
        (
            self.source,
            [
                ("kit.json", record, records::digest(&self.raw)),
                ("kit.sig", proof, records::digest(&self.signature)),
                (FILE, payload, self.manifest.sha256),
            ],
        )
    }

    #[cfg(unix)]
    pub fn verify(source: Directory, key: &str) -> Result<Self> {
        Self::authenticate(source, key, None)
    }
    fn authenticate(source: Directory, key: &str, expected: Option<&str>) -> Result<Self> {
        let (raw, record) = bounded(&source, "kit.json", 4096)?;
        if expected.is_some_and(|id| records::digest(&raw) != id) {
            return Err(BAD);
        }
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
        if payload.len != manifest.size || checked_digest(archive, payload)? != manifest.sha256 {
            return Err(BAD);
        }
        let media = Self {
            source,
            stamps: [record, proof, payload],
            manifest,
            raw,
            #[cfg(unix)]
            signature,
            #[cfg(unix)]
            key: key.into(),
        };
        media.unchanged()?;
        Ok(media)
    }
    fn unchanged(&self) -> Result<()> {
        #[cfg(unix)]
        self.source.verify()?;
        for (name, stamp) in ["kit.json", "kit.sig", FILE].into_iter().zip(self.stamps) {
            if Stamp::read(&self.source.read(name)?)? != stamp {
                return Err(BAD);
            }
        }
        Ok(())
    }
    #[cfg(unix)]
    pub fn check_source(&self, path: &Path) -> Result<()> {
        if Directory::absolute(path)?.identity() != self.source.identity() {
            return Err(BAD);
        }
        self.unchanged()
    }
    fn check_members(dir: &Directory) -> Result<()> {
        #[cfg(unix)]
        dir.require_vault_write()?;
        if dir.entries()?
            != [
                ("kit.json".to_owned(), false),
                ("kit.sig".to_owned(), false),
                (FILE.to_owned(), false),
            ]
        {
            return Err(BAD);
        }
        #[cfg(unix)]
        for name in ["kit.json", "kit.sig", FILE] {
            dir.require_private_data(name)?;
        }
        Ok(())
    }
    fn stored(&self) -> Result<()> {
        Self::check_members(&self.source)?;
        self.unchanged()
    }
    #[cfg(unix)]
    /// Directory names are hints only. Never use their contents as a trust root.
    pub fn installed_ids(recovery: &Directory) -> Result<Vec<String>> {
        super::installed_ids(recovery)
    }
    pub fn verify_installed(recovery: &Directory, id: &str, key: &str) -> Result<Self> {
        if !records::hex(id, 64) {
            return Err(BAD);
        }
        let dir = recovery.child(&format!("kit-{id}"))?;
        Self::check_members(&dir)?;
        let media = Self::authenticate(dir, key, Some(id))?;
        media.recheck_installed(recovery)?;
        Ok(media)
    }
    /// Repeat the exact directory, file and privacy checks after any intervening work.
    pub fn recheck_installed(&self, recovery: &Directory) -> Result<()> {
        if recovery.child(&self.leaf())?.identity() != self.source.identity() {
            return Err(BAD);
        }
        self.stored()
    }
    pub fn archive_sha256(&self) -> &str {
        &self.manifest.sha256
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
    fn leaf(&self) -> String {
        format!("kit-{}", self.id())
    }
}

#[cfg(unix)]
impl Media {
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
        let ids = Self::installed_ids(recovery)?;
        match recovery.child(&self.leaf()) {
            Ok(dir) => {
                self.compare(dir)?;
                Ok(true)
            }
            Err(Failure(io::ErrorKind::NotFound, ..)) if ids.len() < super::MAX_INSTALLED => {
                Ok(false)
            }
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
        let metadata = [
            ("kit.json", Stamp::read(&stage.read("kit.json")?)?),
            ("kit.sig", Stamp::read(&stage.read("kit.sig")?)?),
        ];
        let current = || -> Result<()> {
            tx.verify()?;
            self.check_source(path)?;
            v.recovery.require_vault_write()?;
            stage.require_vault_write()?;
            for (name, stamp) in metadata {
                stage.require_private_data(name)?;
                if Stamp::read(&stage.read(name)?)? != stamp {
                    return Err(BAD);
                }
            }
            Ok(())
        };
        current()?;
        let mut out = stage.private_member(FILE, self.manifest.size)?;
        let mut file = self.source.read(FILE)?;
        let [_, _, expected] = self.stamps;
        if Stamp::read(&file)? != expected {
            return Err(BAD);
        }
        let mut buf = vec![0; 1 << 20];
        let mut remaining = self.manifest.size;
        while remaining > 0 {
            let (unit, free) = stage.available()?;
            fsx::space([remaining], unit, free, false)
                .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
            let n = remaining.min(buf.len() as u64) as usize;
            let piece = buf.get_mut(..n).ok_or(BAD)?;
            file.read_exact(piece)?;
            current()?;
            out.append(self.manifest.size - remaining, piece)?;
            remaining -= n as u64;
        }
        if file.read(&mut [0])? != 0 || Stamp::read(&file)? != expected {
            return Err(BAD);
        }
        current()?;
        out.finish()?;
        current()?;
        let identity = stage.identity();
        let staged = self.compare(stage)?;
        tx.record(op, Phase::Prepared, "kit")?;
        self.check_source(path)?;
        staged.stored()?;
        if self.present(&v.recovery)? {
            return Err(BAD);
        }
        tx.verify()?;
        v.staging
            .promote(&name, identity, &v.recovery, &self.leaf())?;
        tx.record(op, Phase::Promoted, "kit")?;
        let saved = v.recovery.child(&self.leaf())?;
        if saved.identity() != identity || self.compare(saved)?.stamps != staged.stamps {
            return Err(BAD);
        }
        self.check_source(path)?;
        tx.verify()?;
        tx.record(op, Phase::Completed, "kit")
    }
}

#[cfg(all(unix, test))]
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
    let recovery = Directory::absolute(&root)?.mkdir("recovery")?;
    let installed = root.join("recovery").join(media.leaf());
    fs::rename(&path, &installed)?;
    let observed = Media::verify_installed(&recovery, &media.id(), &public)?;
    observed.recheck_installed(&recovery)?;
    fs::rename(installed.join(FILE), root.join("old-file"))?;
    recovery.child(&media.leaf())?.put_new(FILE, payload)?;
    assert!(observed.recheck_installed(&recovery).is_err());
    fs::rename(&installed, root.join("moved"))?;
    fs::create_dir(&path)?;
    assert!(media.check_source(&path).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn stop_kit_copy_when_authority_changes_between_chunks() -> Result<()> {
    use crate::layout::Vault;
    use ed25519_dalek::{Signer, SigningKey};
    use std::{
        cell::Cell,
        fs,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
    };
    let base = std::env::temp_dir()
        .canonicalize()?
        .join(Uuid::now_v7().to_string());
    fs::DirBuilder::new().mode(0o700).create(&base)?;
    let root = Directory::absolute(&base)?;
    let identity = root.mkdir("state")?.identity_key(true)?;
    let signer = SigningKey::from_bytes(&[58; 32]);
    let public = format!(
        "ed25519:{}",
        BASE64_STANDARD.encode(signer.verifying_key().as_bytes())
    );
    let payload = vec![21; (1 << 20) + 17];
    let raw = serde_json::to_vec(&serde_json::json!({
        "version":1,"targets":["aarch64-apple-darwin"],
        "size":payload.len(),"sha256":records::digest(&payload)
    }))
    .map_err(|_| BAD)?;
    let sig = signer.sign(&[b"Reliquary-ai recovery kit v1\n".as_slice(), &raw].concat());
    for change in [
        "exposed", "linked", "moved", "source", "metadata", "replaced", "stage",
    ] {
        let folder = root.mkdir(change)?;
        let dir = folder.mkdir("source")?;
        let path = base.join(change).join("source");
        dir.put_new("kit.json", &raw)?;
        dir.put_new("kit.sig", BASE64_STANDARD.encode(sig.to_bytes()).as_bytes())?;
        dir.put_new(FILE, &payload)?;
        let media = Media::verify(dir, &public)?;
        let v = Vault::create(&folder, "vault", "Test", &identity, b"test")?;
        let before = v.recovery.entries()?;
        let fired = Cell::new(false);
        let stage = base.join(change).join("vault/.reliquary/staging");
        let authority = || -> Result<()> {
            if !fired.get()
                && let Some(entry) = fs::read_dir(&stage)?.next()
            {
                let parent = entry?.path();
                let out = parent.join(FILE);
                if fs::metadata(&out).is_ok_and(|m| m.len() == 1 << 20) {
                    fired.set(true);
                    match change {
                        "exposed" => fs::set_permissions(&out, fs::Permissions::from_mode(0o644))?,
                        "linked" => fs::hard_link(&out, parent.join("alias"))?,
                        "moved" => fs::rename(&out, parent.join("moved"))?,
                        "source" => fs::rename(path.join("kit.sig"), path.join("missing"))?,
                        "replaced" => {
                            fs::rename(parent.join("kit.json"), parent.join("former"))?;
                            fs::write(parent.join("kit.json"), &raw)?;
                            fs::set_permissions(
                                parent.join("kit.json"),
                                fs::Permissions::from_mode(0o600),
                            )?;
                        }
                        "metadata" => fs::set_permissions(
                            parent.join("kit.json"),
                            fs::Permissions::from_mode(0o644),
                        )?,
                        _ => fs::set_permissions(parent, fs::Permissions::from_mode(0o755))?,
                    }
                }
            }
            Ok(())
        };
        let tx = v.guarded_writer(Uuid::now_v7(), &authority)?;
        assert!(media.install(&tx, false, &path).is_err(), "{change}");
        assert!(fired.get());
        let partial = fs::read_dir(&stage)?.next().ok_or(BAD)??.path();
        let saved = partial.join(if change == "moved" { "moved" } else { FILE });
        assert_eq!(fs::metadata(saved)?.len(), 1 << 20, "{change}");
        assert_eq!(v.recovery.entries()?, before);
    }
    fs::remove_dir_all(base)?;
    Ok(())
}
