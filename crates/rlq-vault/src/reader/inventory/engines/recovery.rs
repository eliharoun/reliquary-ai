//! Compare the stored repair artifacts to the deterministic seal derived
//! from independently authenticated bytes. Never repair, extract or run.
use super::*;

impl EngineSnapshot {
    fn package(&self, version: &str, target: Option<&str>) -> Result<(Directory, &Layer)> {
        if let Some(name) = target {
            let record = self
                .targets
                .get(&(version.into(), name.into()))
                .ok_or(BAD)?;
            Ok((self.target(version, name)?, &record.layer))
        } else {
            self.release(version)
        }
    }

    /// Call after inspecting the signed payload or authenticating the source
    /// archive. Only a completely absent repair set is reported as absent.
    pub fn recovery(
        &mut self,
        version: &str,
        target: Option<&str>,
        files: &Expected,
    ) -> Result<bool> {
        let (root, package) = self.package(version, target)?;
        let limit = if target.is_some() { 5 } else { 64 };
        ensure(Layer::capture(&root, limit)? == *package)?;
        let payload = if let Some(name) = target {
            let checked = self
                .targets
                .get(&(version.into(), name.into()))
                .and_then(|record| record.payload.as_ref())
                .ok_or(BAD)?;
            ensure(checked.inventory == inventory_hash(files)?)?;
            Some(directory(&root, &package.members, "payload")?)
        } else {
            ensure(files.len() == 1 && files.contains_key("source.tar.gz"))?;
            None
        };
        let checksum = package.stamps.contains_key("SHA256SUMS");
        let parity = package
            .members
            .iter()
            .any(|(name, folder, _)| *folder && name == "repair");
        ensure(checksum == parity)?;
        if !checksum {
            return Ok(false);
        }
        let repair = directory(&root, &package.members, "repair")?;
        let layer = Layer::capture(&repair, 3)?;
        ensure(
            layer.stamps.len() == 3
                && ["index.bin", "index.copy.bin", "recovery.bin"]
                    .iter()
                    .all(|name| layer.stamps.contains_key(*name)),
        )?;

        // Only the current file remains open while the encoder streams the
        // signed inventory. It checks its SHA-256 independently of the first scan.
        let dir = payload.as_ref().unwrap_or(&root);
        let mut stamps = BTreeMap::new();
        for (name, (size, _)) in files {
            let stamp = if payload.is_some() {
                Stamp::read(&dir.read_path(name)?)?
            } else {
                package.file(dir, name)?.1
            };
            ensure(stamp.len == *size)?;
            stamps.insert(name.clone(), stamp);
        }
        let tree = Tree {
            dir,
            files: stamps,
            current: RefCell::new(None),
        };
        let (sums, seal) =
            crate::asset_seal::regenerate(files, target.is_none(), |name, offset, bytes| {
                tree.read_exact(name, offset, bytes).map_err(Failure::from)
            })?;
        let (file, stamp) = package.file(&root, "SHA256SUMS")?;
        ensure(crate::proof::read_bounded(&file, stamp, sums.len() as u64)? == sums.as_bytes())?;
        for name in ["index.bin", "index.copy.bin"] {
            let (file, stamp) = layer.file(&repair, name)?;
            rlq_repair::Index::verify(&file, seal.layout, seal.index_hash)
                .map_err(scan::Error::from)?;
            ensure(Stamp::read(&file)? == stamp)?;
        }
        let (file, stamp) = layer.file(&repair, "recovery.bin")?;
        ensure(
            stamp.len == seal.layout.recovery_bytes()
                && checked_digest(file, stamp)? == records::hex_digest(seal.recovery_hash),
        )?;
        ensure(Layer::capture(&repair, 3)? == layer && Layer::capture(&root, limit)? == *package)?;
        let key = (version.into(), target.map(str::to_owned));
        if let Some(previous) = self.repairs.get(&key) {
            ensure(previous == &layer)?;
        } else {
            self.repairs.insert(key, layer);
        }
        Ok(true)
    }

    pub(super) fn verify_repairs(&self) -> Result<()> {
        for ((version, target), previous) in &self.repairs {
            let (root, package) = self.package(version, target.as_deref())?;
            let repair = directory(&root, &package.members, "repair")?;
            ensure(Layer::capture(&repair, 3)? == *previous)?;
        }
        Ok(())
    }
}
