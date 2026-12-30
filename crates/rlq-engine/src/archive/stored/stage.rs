//! Local archive admission. Authority comes from an independently confirmed
//! signer. A staged directory is never an installed or executable target.
use super::*;
use crate::release::Asset;
use rlq_vault::disk::assets::AssetProof;
use rlq_vault::fsx::{Incoming, space};

pub struct Staged {
    pub name: String,
    pub directory: Directory,
    pub evidence: Evidence,
    pub protection: AssetProof,
}

pub struct StagePlan<'a> {
    source: &'a Directory,
    staging: &'a Directory,
    signer: &'a str,
    pub(super) manifest: Manifest,
    pub(super) inv: Inventory,
    pub(super) raw: Vec<u8>,
    sig: Vec<u8>,
    stamp: Stamp,
    peak: u64,
}
// Shared by the installer and the independent, read-only maintainer check.
// The caller must authenticate the inventory and bind the names around this read.
pub(super) fn audit_asset(
    source: &Directory,
    m: &Manifest,
    inv: &Inventory,
    stamp: Stamp,
    block: impl FnMut(&str, &[u8]) -> Result<(), Error>,
) -> Result<(), Failure> {
    let asset = Asset {
        name: m.asset.clone(),
        size: m.asset_bytes,
        digest: m.publisher_sha256.as_ref().map(|v| format!("sha256:{v}")),
        browser_download_url: String::new(),
    };
    let file = source.read(&asset.name)?;
    if Stamp::read(&file)? != stamp {
        return Err(Payload);
    }
    let report = if asset.name.ends_with(".zip") {
        inv.stream_zip(&asset, &file, block)
    } else {
        inv.stream_tar_gz(&asset, &file, block)
    }
    .map_err(|_| Payload)?;
    if report.sha256 != m.asset_sha256 || report.files != inv.hashes || Stamp::read(&file)? != stamp
    {
        return Err(Payload);
    }
    Ok(())
}

impl<'a> StagePlan<'a> {
    pub fn review(
        source: &'a Directory,
        staging: &'a Directory,
        version: &str,
        target: &str,
        signer: &'a str,
    ) -> Result<Self, Failure> {
        Self::inspect(source, staging, version, target, signer, true)
    }
    // A whole-version plan can reuse verified staging. It checks the
    // aggregate cost once the exact selection and reuse state are known.
    pub(super) fn inspect(
        source: &'a Directory,
        staging: &'a Directory,
        version: &str,
        target: &str,
        signer: &'a str,
        allocate: bool,
    ) -> Result<Self, Failure> {
        staging.require_local_write()?;
        if source.identity() == staging.identity() {
            return Err(Payload);
        }
        let raw = bounded(source, "engine.json", 4 << 20)?;
        let sig = bounded(source, "engine.json.sig", 88)?;
        records::authenticate_runtime(signer, &raw, &sig).map_err(|_| Authentication)?;
        let manifest: Manifest = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
        let inv = manifest.inventory(version, target)?;
        let stamp = Stamp::read(&source.read(&manifest.asset)?)?;
        if stamp.len != manifest.asset_bytes {
            return Err(Payload);
        }
        let mut plan = Self {
            source,
            staging,
            signer,
            manifest,
            inv,
            raw,
            sig,
            stamp,
            peak: 0,
        };
        plan.peak = plan.space(allocate)?;
        plan.scan(|_, _| Ok(()))?;
        Ok(plan)
    }
    fn space(&self, allocate: bool) -> Result<u64, Failure> {
        let (unit, free) = self.staging.available()?;
        let dirs = unit
            .checked_mul(self.inv.directories.len() as u64 + 3)
            .ok_or(Payload)?;
        let sizes = self.inv.files.values().copied().chain([
            self.raw.len() as u64,
            self.sig.len() as u64,
            dirs,
        ]);
        space(
            sizes.chain(self.manifest.assets()?.sizes()),
            unit,
            if allocate { free } else { u64::MAX },
            false,
        )
        .map_err(|_| Failure::Space)
    }
    pub fn required_with_reserve(&self) -> u64 {
        self.peak
    }
    pub(super) fn current(&self) -> Result<(), Failure> {
        self.source.verify()?;
        self.staging.require_local_write()?;
        if bounded(self.source, "engine.json", 4 << 20)? != self.raw
            || bounded(self.source, "engine.json.sig", 88)? != self.sig
        {
            return Err(Authentication);
        }
        if Stamp::read(&self.source.read(&self.manifest.asset)?)? != self.stamp {
            return Err(Payload);
        }
        Ok(())
    }
    fn scan(&self, block: impl FnMut(&str, &[u8]) -> Result<(), Error>) -> Result<(), Failure> {
        self.current()?;
        audit_asset(self.source, &self.manifest, &self.inv, self.stamp, block)?;
        self.current()
    }
    /// Consume only after write approval. A failure can leave an uncommitted
    /// partial directory. Never expose that directory as a runtime.
    pub fn stage(self) -> Result<Staged, Failure> {
        self.stage_guarded(&|| Ok(()))
    }
    pub(super) fn stage_guarded(self, guard: StageGuard<'_>) -> Result<Staged, Failure> {
        guard()?;
        self.current()?;
        if self.space(true)? != self.peak {
            return Err(Failure::Space);
        }
        let mut salt = [0; 16];
        getrandom::fill(&mut salt).map_err(|_| Payload)?;
        let name = format!(".engine-{}.partial", records::digest(&salt));
        guard()?;
        let root = self.staging.mkdir(&name)?;
        root.put_new_guarded("engine.json", &self.raw, guard)?;
        root.put_new_guarded("engine.json.sig", &self.sig, guard)?;
        guard()?;
        let payload = root.mkdir("payload")?;
        let mut sink = Sink {
            dir: &payload,
            inv: &self.inv,
            current: None,
        };
        let mut failure = None;
        let mut budget = 0usize;
        let scan = self.scan(|path, data| {
            if budget < data.len()
                || sink
                    .current
                    .as_ref()
                    .is_none_or(|(name, _, _)| name != path)
            {
                guard().map_err(|e| {
                    failure = Some(e.into());
                    Error::Content
                })?;
                budget = 8 << 20;
            }
            budget = budget.checked_sub(data.len()).ok_or(Error::Content)?;
            sink.append(path, data).map_err(|e| {
                failure = Some(e);
                Error::Content
            })
        });
        if let Some(e) = failure {
            return Err(e);
        }
        scan?;
        guard()?;
        sink.finish()?;
        let protection = self.manifest.assets()?.protect_guarded(&root, guard)?;
        let verified = checked(
            &root,
            &self.manifest.release,
            &self.manifest.target,
            self.signer,
        )?;
        if verified.raw != self.raw
            || verified.sig != self.sig
            || closure(&payload, "", &self.inv, true)? != self.inv.files.len()
            || root.entries()?.len() != 5
        {
            return Err(Payload);
        }
        root.require_private_data("engine.json")?;
        root.require_private_data("engine.json.sig")?;
        self.current()?;
        protection.verify(&root)?;
        guard()?;
        Ok(Staged {
            protection,
            name,
            directory: root,
            evidence: verified.evidence,
        })
    }
}
struct Sink<'a> {
    dir: &'a Directory,
    inv: &'a Inventory,
    current: Option<(String, Incoming, u64)>,
}
impl Sink<'_> {
    fn finish(&mut self) -> Result<(), Failure> {
        if let Some((_, file, _)) = self.current.take() {
            file.finish()?;
        }
        Ok(())
    }
    fn append(&mut self, path: &str, bytes: &[u8]) -> Result<(), Failure> {
        if self
            .current
            .as_ref()
            .is_none_or(|(name, _, _)| name != path)
        {
            self.finish()?;
            let (name, size) = self.inv.files.get_key_value(path).ok_or(Payload)?;
            self.current = Some((name.clone(), self.dir.private_member(name, *size)?, 0));
        }
        let (_, file, offset) = self.current.as_mut().ok_or(Payload)?;
        file.append(*offset, bytes)?;
        *offset = offset.checked_add(bytes.len() as u64).ok_or(Payload)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests;
