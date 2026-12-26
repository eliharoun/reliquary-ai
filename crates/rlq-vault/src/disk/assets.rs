//! Frozen repair geometry for an independently authenticated payload.
//! Never derive authority from co-located checksums or parity.
use super::*;
use rlq_repair::{Layout, Seal};

pub struct Assets {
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
        ensure(
            !files.is_empty()
                && files.len() <= 4096
                && crate::paths::distinct(files.keys().map(String::as_str)),
        )?;
        let mut sums = String::new();
        let mut sizes = Vec::new();
        for (path, (size, hash)) in &files {
            ensure(
                crate::paths::valid(path)
                    && path.len() <= 512
                    && *size > 0
                    && hash.len() == 64
                    && hash.bytes().all(|v| matches!(v,b'0'..=b'9'|b'a'..=b'f')),
            )?;
            sums.push_str(&format!("{hash}  payload/{path}\n"));
            sizes.push(*size);
        }
        let layout = Layout::new(&sizes).map_err(|_| BAD)?;
        Ok(Self {
            files,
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
    pub fn protect(self, root: &Directory) -> Result<AssetProof> {
        root.require_local_write()?;
        let (unit, free) = root.available()?;
        crate::fsx::space(self.sizes().into_iter().chain([unit]), unit, free, false)
            .map_err(|_| Failure(io::ErrorKind::StorageFull))?;
        let payload = root.child("payload")?;
        let mut files = BTreeMap::new();
        walk(&payload, "", &mut files, 0)?;
        ensure(
            files.len() == self.files.len()
                && self
                    .files
                    .iter()
                    .all(|(name, (n, _))| files.get(name).is_some_and(|s| s.len == *n)),
        )?;
        let snapshot = Tree {
            dir: &payload,
            files,
            current: RefCell::new(None),
        };
        let entries = self.files.into_iter().collect::<Vec<_>>();
        let lengths = entries.iter().map(|(_, (n, _))| *n).collect::<Vec<_>>();
        let repair = root.mkdir("repair")?;
        let mut recovery = repair.fresh("recovery.bin")?;
        let mut index = repair.fresh("index.bin")?;
        let mut sha = Sha256::new();
        let seal = rlq_repair::encode(
            &lengths,
            |i, offset, out| {
                use rlq_repair::Error;
                let (path, (size, hash)) = entries.get(i).ok_or(Error::Invalid)?;
                snapshot
                    .read_exact(path, offset, out)
                    .map_err(|e| match e {
                        scan::Error::Io(k) => Error::Io(k),
                        _ => Error::Invalid,
                    })?;
                sha.update(&*out);
                if offset.checked_add(out.len() as u64) == Some(*size)
                    && hex_digest(sha.finalize_reset().into()) != *hash
                {
                    return Err(Error::Invalid);
                }
                Ok(())
            },
            &mut recovery,
            &mut index,
            &mut repair.scratch()?,
        )
        .map_err(scan::Error::from)?;
        let mut after = BTreeMap::new();
        walk(&payload, "", &mut after, 0)?;
        ensure(snapshot.files == after)?;
        repair.finish("recovery.bin", recovery)?;
        repair.finish("index.bin", index)?;
        repair.copy_verified(
            "index.copy.bin",
            repair.read("index.bin")?,
            &hex_digest(seal.index_hash),
        )?;
        root.put_new("SHA256SUMS", self.sums.as_bytes())?;
        let proof = AssetProof {
            sums: self.sums,
            seal,
        };
        proof.verify(root)?;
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
