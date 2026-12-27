//! Repair uses the same authenticated scan and decoder as sealed models.
//! Never use the damaged drive to establish an index digest.
use super::*;
use crate::layout::Transaction;
use std::io::Write;

#[derive(Debug, PartialEq, Eq)]
pub struct AssetCheck {
    pub report: Assessment,
    pub observation: String,
    pub peak_bytes: u64,
    stamps: BTreeMap<String, Stamp>,
}
impl AssetCheck {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.stamps.keys().map(String::as_str)
    }
    pub fn repairable(&self) -> bool {
        let r = &self.report;
        r.identity_confirmed
            && !r.extra
            && r.long_files == 0
            && r.deficit == 0
            && (r.index_valid.contains(&true) || (r.lengths_changed == 0 && r.differing_files == 0))
    }
    fn rebuild(&self) -> bool {
        self.report.index_valid != [true, true]
            || self.report.recovery_length_changed
            || self.report.damaged_recovery != 0
    }
    pub fn intact(&self) -> bool {
        self.repairable()
            && !self.rebuild()
            && self.report.sums_match
            && self.report.damaged_blocks == 0
            && self.report.lengths_changed == 0
            && self.report.differing_files == 0
    }
}
struct Input<'a>(Tree<'a>);
impl Snapshot for Input<'_> {
    fn payload_names(&self) -> std::result::Result<BTreeSet<String>, scan::Error> {
        Ok(self
            .0
            .files
            .keys()
            .filter(|p| p.starts_with("payload/") || p.as_str() == "source.tar.gz")
            .cloned()
            .collect())
    }
    fn length(&self, path: &str) -> std::result::Result<Option<u64>, scan::Error> {
        self.0.length(path)
    }
    fn read_exact(
        &self,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> std::result::Result<(), scan::Error> {
        self.0.read_exact(path, offset, out)
    }
}

fn members(
    dir: &Directory,
    prefix: &str,
    allowed: &BTreeSet<String>,
    files: &mut BTreeMap<String, Stamp>,
) -> Result<()> {
    dir.require_local_write()?;
    for (name, folder) in dir.entries()? {
        let path = format!("{prefix}{name}");
        if folder {
            let sub = format!("{path}/");
            ensure(
                allowed
                    .range(sub.clone()..)
                    .next()
                    .is_some_and(|p| p.starts_with(&sub)),
            )?;
            members(&dir.child(&name)?, &sub, allowed, files)?;
        } else {
            ensure(allowed.contains(&path))?;
            dir.require_private_data(&name)?;
            files.insert(path, Stamp::read(&dir.read(&name)?)?);
        }
    }
    Ok(())
}

impl Assets {
    fn path(&self, name: &str) -> String {
        if self.source {
            name.into()
        } else {
            format!("payload/{name}")
        }
    }
    fn entries(&self) -> Result<Vec<scan::Entry>> {
        self.files
            .iter()
            .map(|(name, (length, hash))| Ok(scan::Entry::asset(self.path(name), *length, hash)?))
            .collect()
    }
    fn stamps(&self, root: &Directory) -> Result<BTreeMap<String, Stamp>> {
        root.require_local_write()?;
        let mut stamps = BTreeMap::new();
        let mut names = vec!["SHA256SUMS"];
        if self.source {
            names.push("source.tar.gz");
        } else if let Some(payload) = maybe(root.child("payload"))? {
            let allowed = self.files.keys().map(|p| self.path(p)).collect();
            members(&payload, "payload/", &allowed, &mut stamps)?;
        }
        for name in names {
            if let Some(file) = maybe(root.read(name))? {
                root.require_private_data(name)?;
                stamps.insert(name.into(), Stamp::read(&file)?);
            }
        }
        if let Some(dir) = maybe(root.child("repair"))? {
            let allowed = BTreeSet::from([INDEX.into(), COPY.into(), scan::RECOVERY.into()]);
            members(&dir, "repair/", &allowed, &mut stamps)?;
        }
        root.verify()?;
        Ok(stamps)
    }
    fn integrity<'a>(
        &'a self,
        proof: &AssetProof,
        files: &'a [scan::Entry],
    ) -> Result<scan::Integrity<'a>> {
        ensure(proof.sums == self.sums)?;
        Ok(scan::Integrity {
            files,
            layout: self.layout,
            sums: &self.sums,
            index: proof.seal.index_hash,
            recovery: proof.seal.recovery_hash,
            confirmed: true,
        })
    }
    pub fn assess(&self, root: &Directory, proof: &AssetProof) -> Result<AssetCheck> {
        let entries = self.entries()?;
        let reference = self.integrity(proof, &entries)?;
        let stamps = self.stamps(root)?;
        let tree = Input(Tree {
            dir: root,
            files: stamps.clone(),
            current: RefCell::new(None),
        });
        let sums = limited(root, "SHA256SUMS", 16 << 20)?;
        let mut hash = Sha256::new();
        let report = reference.check(
            &tree,
            sums.as_deref(),
            [page(root, INDEX)?, page(root, COPY)?],
            |damage| {
                hash.update(damage.window.to_le_bytes());
                for list in [&damage.missing, &damage.recovery] {
                    hash.update((list.len() as u64).to_le_bytes());
                    for n in list {
                        hash.update((*n as u64).to_le_bytes());
                    }
                }
                Ok(())
            },
        )?;
        ensure(self.stamps(root)? == stamps)?;
        let obj = root.identity();
        hash.update(
            serde_json::to_vec(&(
                obj.device,
                obj.inode,
                &stamps,
                proof.content_id(),
                proof.index_sha256(),
                proof.recovery_sha256(),
            ))
            .map_err(|_| BAD)?,
        );
        let mut review = AssetCheck {
            observation: hex_digest(hash.finalize().into()),
            report,
            stamps,
            peak_bytes: 0,
        };
        if !review.intact() {
            let unit = root.available()?.0;
            let scratch = review
                .report
                .damaged_blocks
                .checked_mul(65536 + 4200)
                .ok_or(BAD)?;
            let expansion = review.report.damaged_blocks.checked_mul(65536).ok_or(BAD)?;
            let dirs = review
                .report
                .lengths_changed
                .checked_mul(14)
                .and_then(|v| v.checked_add(8))
                .and_then(|v| v.checked_mul(unit))
                .ok_or(BAD)?;
            let rebuild = if review.rebuild() {
                self.layout.payload_bytes().checked_mul(2).ok_or(BAD)?
            } else {
                0
            };
            review.peak_bytes = crate::fsx::space(
                [
                    scratch,
                    expansion,
                    dirs,
                    self.layout.index_bytes(),
                    rebuild,
                    self.sums.len() as u64 * 2,
                ],
                unit,
                u64::MAX,
                false,
            )
            .map_err(|_| BAD)?
                - (2 << 30);
        }
        Ok(review)
    }
    /// The caller authenticates the inventory, binds the approval and journals
    /// the operation under this same vault lock.
    pub fn repair(
        self,
        root: &Directory,
        proof: &AssetProof,
        approved: &AssetCheck,
        tx: &Transaction<'_>,
        authority: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let guard = || {
            tx.verify()?;
            authority()
        };
        guard()?;
        let staging = tx.runtime_staging(root)?;
        ensure(approved.repairable() && self.assess(root, proof)? == *approved)?;
        if approved.intact() {
            return Ok(());
        }
        let (unit, free) = root.available()?;
        crate::fsx::space([approved.peak_bytes], unit, free, false)
            .map_err(|_| Failure::io(io::ErrorKind::StorageFull))?;
        let mut patches = staging.scratch()?;
        let mut count = 0;
        let report = &approved.report;
        if report.damaged_blocks > 0 {
            let entries = self.entries()?;
            let reference = self.integrity(proof, &entries)?;
            let tree = Input(Tree {
                dir: root,
                files: approved.stamps.clone(),
                current: RefCell::new(None),
            });
            let idx = if matches!(report.index_valid, [true, _]) {
                INDEX
            } else {
                COPY
            };
            reference.reconstruct(
                &tree,
                self.sums.as_bytes(),
                page(root, idx)?.ok_or(BAD)?,
                |part| {
                    guard()?;
                    Directory::save_patch(
                        &mut patches,
                        &format!("files/{}", part.path),
                        part.offset,
                        part.bytes,
                    )?;
                    count += 1;
                    Ok(())
                },
            )?;
        }
        patches.sync_all()?;
        ensure(count == report.damaged_blocks && self.assess(root, proof)? == *approved)?;
        let mut stamps = approved.stamps.clone();
        replay_patches(patches, count, |name, offset, bytes| {
            guard()?;
            let path = name.strip_prefix("files/").ok_or(BAD)?;
            let key = if self.source {
                path
            } else {
                path.strip_prefix("payload/").ok_or(BAD)?
            };
            let (len, _) = self.files.get(key).ok_or(BAD)?;
            ensure(
                offset % 65536 == 0
                    && offset < *len
                    && bytes.len() as u64 == (*len - offset).min(65536),
            )?;
            let new = root.patch(path, stamps.get(path).copied(), offset, bytes)?;
            stamps.insert(path.into(), new);
            Ok(())
        })?;
        ensure(self.stamps(root)? == stamps)?;
        let payload = if self.source {
            None
        } else {
            Some(root.child("payload")?)
        };
        let tree = self.snapshot(payload.as_ref().unwrap_or(root))?;
        if approved.rebuild() {
            let mut parity = staging.scratch()?;
            let mut index = staging.scratch()?;
            let rebuilt = self.encode(tree, &mut parity, &mut index, &mut staging.scratch()?)?;
            ensure(
                rebuilt.seal.index_hash == proof.seal.index_hash
                    && rebuilt.seal.recovery_hash == proof.seal.recovery_hash,
            )?;
            guard()?;
            let repair = match maybe(root.child("repair"))? {
                Some(dir) => dir,
                None => root.mkdir("repair")?,
            };
            for (invalid, path, file, expected) in [
                (
                    matches!(report.index_valid, [false, _]),
                    INDEX,
                    &index,
                    proof.index_sha256(),
                ),
                (
                    matches!(report.index_valid, [_, false]),
                    COPY,
                    &index,
                    proof.index_sha256(),
                ),
                (
                    report.damaged_recovery != 0 || report.recovery_length_changed,
                    scan::RECOVERY,
                    &parity,
                    proof.recovery_sha256(),
                ),
            ] {
                if invalid {
                    guard()?;
                    repair.swap_verified(
                        path.strip_prefix("repair/").ok_or(BAD)?,
                        file.try_clone()?,
                        stamps.get(path).copied(),
                        &expected,
                        guard,
                    )?;
                }
            }
        } else {
            // Full per-file digest verification before replacing any metadata.
            let mut spool = staging.scratch()?;
            let check = self.encode(tree, &mut io::sink(), &mut io::sink(), &mut spool)?;
            ensure(
                check.seal.index_hash == proof.seal.index_hash
                    && check.seal.recovery_hash == proof.seal.recovery_hash,
            )?;
        }
        if !report.sums_match {
            guard()?;
            let mut sums = staging.scratch()?;
            sums.write_all(proof.sums.as_bytes())?;
            root.swap_verified(
                "SHA256SUMS",
                sums,
                stamps.get("SHA256SUMS").copied(),
                &proof.content_id(),
                guard,
            )?;
        }
        guard()?;
        proof.verify(root)?;
        ensure(self.assess(root, proof)?.intact())
    }
}
