//! Frozen repair geometry for an independently authenticated payload.
//! Never derive authority from co-located checksums or parity.
use super::*;
use crate::asset_seal;
mod receipt;
mod repair;
pub use repair::AssetCheck;
use rlq_repair::{Layout, Seal};

pub struct Assets {
    source: bool,
    files: BTreeMap<String, (u64, String)>,
    layout: Layout,
    sums: String,
}
pub struct AssetProof {
    sums: String,
    seal: Seal,
}
impl Assets {
    /// Supply names relative to the signed payload root.
    pub fn new(files: BTreeMap<String, (u64, String)>) -> Result<Self> {
        Self::build(files, false)
    }
    /// Only the named version-level archive participates in this set.
    pub fn source_archive(size: u64, hash: String) -> Result<Self> {
        Self::build(
            BTreeMap::from([("source.tar.gz".to_owned(), (size, hash))]),
            true,
        )
    }
    fn build(files: BTreeMap<String, (u64, String)>, source: bool) -> Result<Self> {
        let (layout, sums) = asset_seal::prepare(&files, source)?;
        Ok(Self {
            files,
            source,
            layout,
            sums,
        })
    }
    /// Include one additional index-sized allocation for the hash spool.
    pub fn sizes(&self) -> [u64; 5] {
        let index = self.layout.index_bytes();
        [
            self.sums.len() as u64,
            self.layout.recovery_bytes(),
            index,
            index,
            index,
        ]
    }
    /// Regenerate trusted expectations from the signed inputs without
    /// writing to the vault. Only the recovery shard hashes are buffered.
    pub fn recheck(self, root: &Directory) -> Result<AssetProof> {
        let payload = if self.source {
            None
        } else {
            Some(root.child("payload")?)
        };
        let snapshot = self.snapshot(payload.as_ref().unwrap_or(root))?;
        let (sums, seal) =
            asset_seal::regenerate(&self.files, self.source, |name, offset, out| {
                snapshot
                    .read_exact(name, offset, out)
                    .map_err(Failure::from)
            })?;
        ensure(snapshot.files == Self::inventory(snapshot.dir, self.source)?)?;
        let proof = AssetProof { sums, seal };
        proof.verify(root)?;
        Ok(proof)
    }
    fn inventory(dir: &Directory, source: bool) -> Result<BTreeMap<String, Stamp>> {
        let mut files = BTreeMap::new();
        if source {
            files.insert(
                "source.tar.gz".into(),
                Stamp::read(&dir.read("source.tar.gz")?)?,
            );
        } else {
            walk(dir, "", &mut files, 64)?;
        }
        Ok(files)
    }
    fn snapshot<'a>(&self, payload: &'a Directory) -> Result<Tree<'a>> {
        let files = Self::inventory(payload, self.source)?;
        ensure(
            files.len() == self.files.len()
                && self
                    .files
                    .iter()
                    .all(|(name, (n, _))| files.get(name).is_some_and(|s| s.len == *n)),
        )?;
        Ok(Tree {
            dir: payload,
            files,
            current: RefCell::new(None),
        })
    }
    fn encode(
        &self,
        snapshot: Tree<'_>,
        recovery: &mut impl io::Write,
        index: &mut impl io::Write,
        spool: &mut (impl io::Write + io::Read + io::Seek),
    ) -> Result<AssetProof> {
        let seal = asset_seal::encode(
            &self.files,
            |path, offset, out| {
                snapshot
                    .read_exact(path, offset, out)
                    .map_err(Failure::from)
            },
            recovery,
            index,
            spool,
        )?;
        let after = Self::inventory(snapshot.dir, self.source)?;
        ensure(snapshot.files == after)?;
        Ok(AssetProof {
            sums: self.sums.clone(),
            seal,
        })
    }
    pub fn protect(self, root: &Directory) -> Result<AssetProof> {
        self.protect_guarded(root, &|| Ok(()))
    }
    pub fn protect_guarded(
        self,
        root: &Directory,
        guard: &dyn Fn() -> Result<()>,
    ) -> Result<AssetProof> {
        guard()?;
        root.require_local_write()?;
        let (unit, free) = root.available()?;
        crate::fsx::space(self.sizes().into_iter().chain([unit]), unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let payload = if self.source {
            None
        } else {
            Some(root.child("payload")?)
        };
        let snapshot = self.snapshot(payload.as_ref().unwrap_or(root))?;
        guard()?;
        let repair = root.mkdir("repair")?;
        let verify = || {
            root.require_local_write()?;
            guard()
        };
        let proof = write_repair(
            &repair,
            self.layout,
            &verify,
            #[cfg(test)]
            "assets",
            |recovery, index| {
                let proof = self.encode(snapshot, recovery, index, &mut repair.scratch()?)?;
                let hash = proof.seal.index_hash;
                Ok((proof, hash))
            },
        )?;
        root.put_new_guarded("SHA256SUMS", proof.sums.as_bytes(), verify)?;
        proof.verify(root)?;
        verify()?;
        Ok(proof)
    }
}
impl AssetProof {
    /// Check the generated artifacts against the retained encoder result.
    /// Payload authentication remains the signed inventory reader's job.
    pub fn verify(&self, root: &Directory) -> Result<()> {
        let repair = root.child("repair")?;
        ensure(repair.entries()?.len() == 3)?;
        for name in ["index.bin", "index.copy.bin"] {
            repair.require_private_data(name)?;
            let file = repair.read(name)?;
            let stamp = Stamp::read(&file)?;
            rlq_repair::Index::verify(&file, self.seal.layout, self.seal.index_hash)
                .map_err(scan::Error::from)?;
            ensure(Stamp::read(&repair.read(name)?)? == stamp)?;
        }
        repair.require_private_data("recovery.bin")?;
        ensure(super::sha(repair.read("recovery.bin")?)? == self.seal.recovery_hash)?;
        root.require_private_data("SHA256SUMS")?;
        ensure(
            limited(root, "SHA256SUMS", self.sums.len() as u64)?.as_deref()
                == Some(self.sums.as_bytes()),
        )?;
        root.verify()
    }
    pub fn index_sha256(&self) -> String {
        hex_digest(self.seal.index_hash)
    }
    pub fn recovery_sha256(&self) -> String {
        hex_digest(self.seal.recovery_hash)
    }
    pub fn content_id(&self) -> String {
        records::digest(self.sums.as_bytes())
    }
}
#[cfg(test)]
mod tests;
