//! Bind the complete standalone evidence set to one inspected archive.
use super::*;
use std::path::Path;

const GUIDE: &[u8] = include_bytes!("../../../../locales/en/recovery.txt");
enum Source {
    Generated(Vec<u8>),
    File(&'static str, Stamp),
}
struct Member {
    source: Source,
    size: u64,
    digest: String,
}
impl Member {
    fn generated(bytes: Vec<u8>) -> Self {
        Self {
            size: bytes.len() as u64,
            digest: records::digest(&bytes),
            source: Source::Generated(bytes),
        }
    }
}
pub struct EvidenceExport<'a> {
    vault: &'a Vault,
    local: &'a Directory,
    dir: &'a Directory,
    check: &'a Check,
    generation: crate::layout::Generation,
    members: BTreeMap<&'static str, Member>,
}
impl<'a> EvidenceExport<'a> {
    pub fn review(
        vault: &'a Vault,
        path: &Path,
        dir: &'a Directory,
        local: &'a Directory,
        check: &'a Check,
        index: bool,
    ) -> Result<Self> {
        let generation = vault.generation(path)?;
        check.verify_snapshot(vault, local, dir)?;
        let acceptance = recovery_acceptance(vault, &check.pin)?;
        let files = EvidenceFiles {
            guide_sha256: records::digest(GUIDE),
            with_index: index,
            acceptance_sha256: acceptance.as_deref().map(records::digest),
        };
        let identity = json!({
            "pin":check.pin,
            "public_key":vault.public_key,
            "export_files":files,
            "vault_descriptor_sha256":vault.descriptor_digest()
        })
        .to_string();
        ensure(identity.len() <= 4096)?;
        let mut members = BTreeMap::from([
            ("identity.json", Member::generated(identity.into_bytes())),
            ("README.txt", Member::generated(GUIDE.to_vec())),
        ]);
        if let Some(raw) = acceptance {
            members.insert("acceptance.json", Member::generated(raw));
        }
        for name in ["model.json", "model.json.sig", "SHA256SUMS", INDEX] {
            if name == INDEX && !index {
                continue;
            }
            let file = dir.read_path(name)?;
            let stamp = Stamp::read(&file)?;
            let digest = checked_digest(file, stamp)?;
            members.insert(
                if name == INDEX { "index.bin" } else { name },
                Member {
                    source: Source::File(name, stamp),
                    size: stamp.len,
                    digest,
                },
            );
        }
        let review = Self {
            vault,
            local,
            dir,
            check,
            generation,
            members,
        };
        review.current()?;
        Ok(review)
    }
    pub fn files(&self) -> impl Iterator<Item = (&str, u64, &str)> {
        self.members
            .iter()
            .map(|(name, m)| (*name, m.size, m.digest.as_str()))
    }
    pub fn peak(&self, dest: &Directory) -> Result<u64> {
        let (unit, free) = dest.available()?;
        crate::fsx::space(
            self.files().map(|(_, size, _)| size).chain([65536]),
            unit,
            free,
            false,
        )
        .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?
        .checked_sub(2 << 30)
        .ok_or(BAD)
    }
    fn current(&self) -> Result<()> {
        self.generation.verify()?;
        self.check
            .verify_snapshot(self.vault, self.local, self.dir)?;
        let expected = match self.members.get("acceptance.json").map(|m| &m.source) {
            Some(Source::Generated(bytes)) => Some(bytes.as_slice()),
            Some(_) => return Err(BAD),
            None => None,
        };
        ensure(recovery_acceptance(self.vault, &self.check.pin)?.as_deref() == expected)
    }
    fn verify(&self, folder: &Directory, stamps: &BTreeMap<String, Stamp>) -> Result<()> {
        folder.checked_tree(stamps)?;
        for (name, size, digest) in self.files() {
            folder.require_private_data(name)?;
            let stamp = *stamps.get(name).ok_or(BAD)?;
            ensure(stamp.len == size && checked_digest(folder.read(name)?, stamp)? == digest)?;
        }
        ensure(Proof::read(folder)?.pin == self.check.pin)?;
        folder.checked_tree(stamps)
    }
    pub fn export(&self, parent: &Directory, path: &Path, job: Uuid) -> Result<String> {
        let name = path.file_name().and_then(|n| n.to_str()).ok_or(BAD)?;
        let destination = || {
            parent.require_local_write()?;
            ensure(Directory::absolute(path.parent().ok_or(BAD)?)?.identity() == parent.identity())
        };
        destination()?;
        let _lock = parent.creation_lock()?;
        ensure(
            maybe(parent.child(name))?.is_none()
                && inspect(self.vault, self.local, self.dir)? == *self.check,
        )?;
        self.current()?;
        destination()?;
        self.peak(parent)?;
        let temp = job.to_string();
        let stage = parent.mkdir(&temp)?;
        let mut stamps = BTreeMap::new();
        for (leaf, member) in &self.members {
            destination()?;
            match &member.source {
                Source::Generated(data) => stage.put_new(leaf, data)?,
                Source::File(source, stamp) => stage.copy_payload(
                    leaf,
                    self.dir.read_path(source)?,
                    *stamp,
                    member.size,
                    &member.digest,
                    |_| Ok(()),
                )?,
            }
            stamps.insert((*leaf).to_owned(), Stamp::read(&stage.read(leaf)?)?);
        }
        self.verify(&stage, &stamps)?;
        ensure(inspect(self.vault, self.local, self.dir)? == *self.check)?;
        self.current()?;
        stage.checked_tree(&stamps)?;
        destination()?;
        parent.promote(&temp, stage.identity(), parent, name)?;
        let saved = parent.child(name)?;
        ensure(saved.identity() == stage.identity())?;
        self.verify(&saved, &stamps)?;
        self.current()?;
        destination()?;
        saved.verify()?;
        Ok(self.members.get("identity.json").ok_or(BAD)?.digest.clone())
    }
}
