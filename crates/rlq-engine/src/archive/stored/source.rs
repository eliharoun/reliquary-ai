//! A signed version-level source archive is stored as inert compressed data.
use super::*;
use crate::release::{Asset, hex, stable_tag};
use rlq_vault::disk::assets::Assets;

const NAME: &str = "source.tar.gz";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    version: u8,
    release: String,
    commit: String,
    asset: String,
    asset_bytes: u64,
    asset_sha256: String,
    publisher_sha256: Option<String>,
    files: Vec<Member>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    path: String,
    size: u64,
    sha256: String,
}
#[derive(Serialize)]
pub struct SourceEvidence {
    pub commit: String,
    pub manifest_sha256: String,
    pub asset_sha256: String,
    pub asset_bytes: u64,
    pub publisher_digest: bool,
    pub recovery_verified: bool,
    pub execution: bool,
}
pub struct SourcePlan<'a> {
    input: &'a Directory,
    signer: &'a str,
    raw: Vec<u8>,
    sig: Vec<u8>,
    stamp: Stamp,
    inventory: [Stamp; 2],
    manifest: Source,
    pub(super) requirements: BTreeMap<String, Vec<u8>>,
}
pub(super) fn validate_unsigned(raw: &[u8], release: &str) -> Result<Inventory, Failure> {
    let source: Source =
        serde_json::from_value(records::parse(raw).map_err(|_| Payload)?).map_err(|_| Payload)?;
    source.inventory(release)
}

impl Source {
    fn assets(&self) -> Result<Assets, Failure> {
        Ok(Assets::source_archive(
            self.asset_bytes,
            self.asset_sha256.clone(),
        )?)
    }
    fn inventory(&self, version: &str) -> Result<Inventory, Failure> {
        if self.version != 1
            || self.release != version
            || !stable_tag(version)
            || !hex(&self.commit, 40)
            || self.asset != NAME
            || !hex(&self.asset_sha256, 64)
            || self.asset_bytes == 0
            || self.asset_bytes > 8 << 30
            || self
                .publisher_sha256
                .as_ref()
                .is_some_and(|v| v != &self.asset_sha256)
            || self.files.len() > 4096
        {
            return Err(Payload);
        }
        let mut inv = Inventory::default();
        let prefix = format!("llama.cpp-{}/", self.commit);
        for item in &self.files {
            if !item.path.starts_with(&prefix) {
                return Err(Payload);
            }
            inv.add_hashed(&item.path, Kind::File, item.size, &item.sha256)
                .map_err(|_| Payload)?;
        }
        for required in ["LICENSE", "convert_hf_to_gguf.py"] {
            if inv
                .files
                .get(&format!("{prefix}{required}"))
                .is_none_or(|size| *size == 0)
            {
                return Err(Payload);
            }
        }
        Ok(inv)
    }
    fn audit(
        &self,
        input: &Directory,
        version: &str,
        collect: Option<&mut BTreeMap<String, Vec<u8>>>,
    ) -> Result<Stamp, Failure> {
        let inv = self.inventory(version)?;
        let file = input.read(NAME)?;
        let stamp = Stamp::read(&file)?;
        if stamp.len != self.asset_bytes {
            return Err(Payload);
        }
        let asset = Asset {
            name: self.asset.clone(),
            size: stamp.len,
            digest: self
                .publisher_sha256
                .as_ref()
                .map(|v| format!("sha256:{v}")),
            browser_download_url: String::new(),
        };
        let report = if let Some(requirements) = collect {
            let prefix = format!("llama.cpp-{}/requirements/", self.commit);
            let mut remaining = 1usize << 20;
            inv.stream_tar_gz(&asset, &file, |path, data| {
                if let Some(name) = path.strip_prefix(&prefix)
                    && !name.contains('/')
                    && name.ends_with(".txt")
                {
                    remaining = remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
                    if !requirements.contains_key(name) && requirements.len() >= 128 {
                        return Err(Error::Limit);
                    }
                    let dst = requirements.entry(name.into()).or_default();
                    if dst.len().saturating_add(data.len()) > 65536 {
                        return Err(Error::Limit);
                    }
                    dst.extend_from_slice(data);
                }
                Ok(())
            })
        } else {
            inv.audit_tar_gz(&asset, &file)
        }
        .map_err(|_| Payload)?;
        if report.sha256 != self.asset_sha256 || Stamp::read(&file)? != stamp {
            return Err(Payload);
        }
        Ok(stamp)
    }
}
impl<'a> SourcePlan<'a> {
    pub fn review(input: &'a Directory, version: &str, signer: &'a str) -> Result<Self, Failure> {
        Self::inspect(input, version, signer, false)
    }
    pub(super) fn conversion(
        input: &'a Directory,
        version: &str,
        signer: &'a str,
    ) -> Result<Self, Failure> {
        Self::inspect(input, version, signer, true)
    }
    fn inspect(
        input: &'a Directory,
        version: &str,
        signer: &'a str,
        collect: bool,
    ) -> Result<Self, Failure> {
        let inventory = [
            inventory_stamp(input, "source.json")?,
            inventory_stamp(input, "source.json.sig")?,
        ];
        let raw = bounded(input, "source.json", 4 << 20)?;
        let sig = bounded(input, "source.json.sig", 88)?;
        records::authenticate_runtime(signer, &raw, &sig).map_err(|_| Authentication)?;
        let manifest: Source = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
        let mut requirements = BTreeMap::new();
        let stamp = manifest.audit(input, version, collect.then_some(&mut requirements))?;
        let plan = Self {
            input,
            signer,
            raw,
            sig,
            stamp,
            inventory,
            manifest,
            requirements,
        };
        plan.current()?;
        Ok(plan)
    }
    pub(super) fn converter(&self, name: &str) -> Result<(u64, String), Failure> {
        let path = format!("llama.cpp-{}/{name}", self.manifest.commit);
        let member = self
            .manifest
            .files
            .iter()
            .find(|f| f.path == path)
            .ok_or(Payload)?;
        Ok((member.size, member.sha256.clone()))
    }
    pub(super) fn observations(&self) -> ([Stamp; 2], Stamp) {
        (self.inventory, self.stamp)
    }
    pub(super) fn current(&self) -> Result<(), Failure> {
        self.input.verify()?;
        if bounded(self.input, "source.json", 4 << 20)? != self.raw
            || bounded(self.input, "source.json.sig", 88)? != self.sig
        {
            return Err(Authentication);
        }
        if Stamp::read(&self.input.read(NAME)?)? != self.stamp
            || self.inventory
                != [
                    Stamp::read(&self.input.read("source.json")?)?,
                    Stamp::read(&self.input.read("source.json.sig")?)?,
                ]
        {
            return Err(Payload);
        }
        Ok(())
    }
    pub fn peak(&self, unit: u64) -> Result<u64, Failure> {
        let sizes = [
            self.stamp.len,
            self.raw.len() as u64,
            self.sig.len() as u64,
            unit,
        ]
        .into_iter()
        .chain(self.manifest.assets()?.sizes());
        Ok(
            rlq_vault::fsx::space(sizes, unit, u64::MAX, false).map_err(|_| Failure::Space)?
                - (2 << 30),
        )
    }
    pub fn evidence(&self) -> SourceEvidence {
        SourceEvidence {
            commit: self.manifest.commit.clone(),
            manifest_sha256: records::digest(&self.raw),
            asset_sha256: self.manifest.asset_sha256.clone(),
            asset_bytes: self.stamp.len,
            publisher_digest: self.manifest.publisher_sha256.is_some(),
            execution: false,
            recovery_verified: false,
        }
    }
    pub fn stage(self, root: &Directory) -> Result<SourceEvidence, Failure> {
        self.stage_guarded(root, &|| Ok(()))
    }
    pub(super) fn stage_guarded(
        self,
        root: &Directory,
        guard: StageGuard<'_>,
    ) -> Result<SourceEvidence, Failure> {
        guard()?;
        root.require_local_write()?;
        self.current()?;
        if root.identity() == self.input.identity() || !root.entries()?.is_empty() {
            return Err(Payload);
        }
        let (unit, free) = root.available()?;
        if self.peak(unit)?.saturating_add(2 << 30) > free {
            return Err(Failure::Space);
        }
        root.put_new_guarded("source.json", &self.raw, guard)?;
        root.put_new_guarded("source.json.sig", &self.sig, guard)?;
        root.copy_private_data_guarded(
            NAME,
            self.input.read(NAME)?,
            self.stamp.len,
            &self.manifest.asset_sha256,
            guard,
        )?;
        let proof = self.manifest.assets()?.protect_guarded(root, guard)?;
        let evidence = verify_source(root, &self.manifest.release, self.signer)?;
        if evidence.manifest_sha256 != records::digest(&self.raw) || root.entries()?.len() != 5 {
            return Err(Payload);
        }
        proof.verify(root)?;
        self.current()?;
        guard()?;
        Ok(evidence)
    }
}
pub fn verify_source(
    root: &Directory,
    version: &str,
    signer: &str,
) -> Result<SourceEvidence, Failure> {
    Ok(verified(root, version, signer)?.0)
}
pub(super) fn verified(
    root: &Directory,
    version: &str,
    signer: &str,
) -> Result<(SourceEvidence, rlq_vault::disk::assets::AssetProof), Failure> {
    let plan = SourcePlan::review(root, version, signer)?;
    for file in [NAME, "source.json", "source.json.sig"] {
        root.require_private_data(file)?;
    }
    let proof = plan.manifest.assets()?.recheck(root)?;
    plan.current()?;
    let mut out = plan.evidence();
    out.recovery_verified = true;
    Ok((out, proof))
}
#[cfg(test)]
mod tests;

pub(super) fn repair(raw: &[u8], version: &str) -> Result<(String, Assets), Failure> {
    let manifest: Source =
        serde_json::from_value(records::parse(raw).map_err(|_| Payload)?).map_err(|_| Payload)?;
    manifest.inventory(version)?;
    let assets = manifest.assets()?;
    Ok((manifest.commit, assets))
}

pub(super) fn fetch_record(raw: &[u8], version: &str) -> Result<(String, u64, String), Failure> {
    let manifest: Source =
        serde_json::from_value(records::parse(raw).map_err(|_| Payload)?).map_err(|_| Payload)?;
    manifest.inventory(version)?;
    Ok((manifest.commit, manifest.asset_bytes, manifest.asset_sha256))
}
