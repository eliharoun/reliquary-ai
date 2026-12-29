//! Verify and protect opaque offline kit files. No extraction, import or launch.
use super::*;
mod tags;
use crate::release::stable_tag;
use crate::{archive::bundle::conversion::Audit, release::Asset};
use rlq_vault::{
    disk::{assets::Assets, checked_digest},
    fsx::space,
    kit::TARGETS,
};
use std::io::Seek;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Kit {
    version: u8,
    release: String,
    target: String,
    source_sha256: String,
    python: String,
    packages: Vec<Package>,
    files: BTreeMap<String, Member>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    size: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    name: String,
    version: String,
    wheel: String,
}

#[derive(Serialize, PartialEq, Eq)]
pub struct ConversionEvidence {
    pub release: String,
    pub target: String,
    pub source_sha256: String,
    pub manifest_sha256: String,
    pub python: String,
    pub packages: usize,
    pub active_requirements: usize,
    pub bytes: u64,
    pub expanded_files: usize,
    pub expanded_bytes: u64,
    pub recovery_verified: bool,
    pub qualified: bool,
    pub execution: bool,
}

impl Package {
    fn valid(&self, python: &str, target: &str) -> bool {
        let clean = |s: &str| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
        };
        let Some(tags) = self
            .wheel
            .strip_prefix(&format!("{}-{}-", self.name, self.version))
            .and_then(|s| s.strip_suffix(".whl"))
        else {
            return false;
        };
        self.name.split('_').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        }) && self.name.len() <= 96
            && self
                .version
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
            && clean(&self.version)
            && !self.version.contains("..")
            && !self.version.ends_with('.')
            && tags.split('-').count() == 3
            && tags::compatible(tags, python, target)
            && tags
                .split('-')
                .all(|s| clean(s) && s.split('.').all(|part| !part.is_empty()))
    }
}
impl Kit {
    fn assets(&self) -> Result<Assets, Failure> {
        Ok(Assets::new(
            self.files
                .iter()
                .map(|(name, m)| (name.clone(), (m.size, m.sha256.clone())))
                .collect(),
        )?)
    }
    fn validate(
        &self,
        release: &str,
        target: &str,
        source: &SourcePlan<'_>,
    ) -> Result<(), Failure> {
        if self.version != 1
            || self.release != release
            || !TARGETS.contains(&target)
            || self.target != target
            || self.source_sha256 != source.evidence().manifest_sha256
            || !self.python.starts_with("3.")
            || !stable_tag(&format!("v{}", self.python))
            || self.packages.is_empty()
            || self.packages.len() > 512
        {
            return Err(Payload);
        }
        let mut expected =
            BTreeSet::from(["python.tar.gz".to_string(), "python.LICENSE".to_string()]);
        for name in ["convert_hf_to_gguf.py", "LICENSE"] {
            let entry = self.files.get(name).ok_or(Payload)?;
            if source.converter(name)? != (entry.size, entry.sha256.clone()) {
                return Err(Authentication);
            }
            expected.insert(name.to_owned());
        }
        for item in &self.packages {
            if !item.valid(&self.python, target)
                || !expected.insert(item.wheel.clone())
                || !expected.insert(format!("{}.LICENSE", item.name))
            {
                return Err(Payload);
            }
        }
        if expected.iter().ne(self.files.keys())
            || self.files.values().any(|f| f.size > 8 << 30)
            || self.files.values().map(|f| f.size).sum::<u64>() > 32 << 30
        {
            return Err(Payload);
        }
        self.assets()?;
        Ok(())
    }
}
pub struct ConversionPlan<'a> {
    root: &'a Directory,
    source: &'a Directory,
    trusted: SourcePlan<'a>,
    key: &'a str,
    kit: Kit,
    raw: Vec<u8>,
    sig: Vec<u8>,
    inventory: [Stamp; 2],
    payload: Directory,
    stamps: BTreeMap<String, Stamp>,
    installed: bool,
    expanded: (usize, u64),
    active_requirements: usize,
}
impl<'a> ConversionPlan<'a> {
    pub fn review(
        root: &'a Directory,
        source: &'a Directory,
        version: &str,
        target: &str,
        key: &'a str,
    ) -> Result<Self, Failure> {
        Self::open(root, source, version, target, key, false)
    }
    fn open(
        root: &'a Directory,
        source: &'a Directory,
        version: &str,
        target: &str,
        key: &'a str,
        installed: bool,
    ) -> Result<Self, Failure> {
        let inventory = [
            Stamp::read(&root.read("conversion.json")?)?,
            Stamp::read(&root.read("conversion.json.sig")?)?,
        ];
        let raw = bounded(root, "conversion.json", 4 << 20)?;
        let sig = bounded(root, "conversion.json.sig", 88)?;
        records::authenticate_conversion(key, &raw, &sig).map_err(|_| Authentication)?;
        let kit: Kit = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
        let trusted = SourcePlan::conversion(source, version, key)?;
        kit.validate(version, target, &trusted)?;
        let payload = root.child("payload")?;
        let mut stamps = BTreeMap::new();
        let mut audit = Audit::default();
        for (name, member) in &kit.files {
            let mut file = payload.read(name)?;
            let stamp = Stamp::read(&file)?;
            if stamp.len != member.size
                || checked_digest(file.try_clone().map_err(|_| Payload)?, stamp)? != member.sha256
            {
                return Err(Payload);
            }
            if name == "python.tar.gz" || name.ends_with(".whl") {
                let package = kit
                    .packages
                    .iter()
                    .find(|p| p.wheel == *name)
                    .map(|p| (p.name.as_str(), p.version.as_str(), p.wheel.as_str()));
                let asset = Asset {
                    name: if package.is_some() {
                        "wheel.zip".into()
                    } else {
                        name.clone()
                    },
                    size: stamp.len,
                    digest: Some(format!("sha256:{}", member.sha256)),
                    browser_download_url: String::new(),
                };
                file.rewind().map_err(|_| Payload)?;
                audit
                    .check(&mut file, &asset, target, &kit.python, package)
                    .map_err(|_| Payload)?;
                if stamp != Stamp::read(&file)? {
                    return Err(Payload);
                }
            }
            stamps.insert(name.clone(), stamp);
        }
        let active_requirements = audit
            .dependencies(&kit.python, &kit.target, &trusted.requirements)
            .map_err(|_| Payload)?;
        let plan = Self {
            root,
            source,
            trusted,
            key,
            kit,
            raw,
            sig,
            inventory,
            payload,
            stamps,
            installed,
            active_requirements,
            expanded: audit.finish().map_err(|_| Payload)?,
        };
        plan.current()?;
        Ok(plan)
    }
    pub fn current(&self) -> Result<(), Failure> {
        self.trusted.current()?;
        self.root.verify()?;
        self.payload.verify()?;
        if self.root.entries()?.len() != if self.installed { 5 } else { 3 }
            || self.payload.entries()?.len() != self.stamps.len()
            || self.root.child("payload")?.identity() != self.payload.identity()
            || self.inventory
                != [
                    Stamp::read(&self.root.read("conversion.json")?)?,
                    Stamp::read(&self.root.read("conversion.json.sig")?)?,
                ]
            || bounded(self.root, "conversion.json", 4 << 20)? != self.raw
            || bounded(self.root, "conversion.json.sig", 88)? != self.sig
        {
            return Err(Payload);
        }
        if self.installed {
            self.root.require_local_write()?;
            self.payload.require_local_write()?;
            for name in ["conversion.json", "conversion.json.sig"] {
                self.root.require_private_data(name)?;
            }
        }
        for (name, stamp) in &self.stamps {
            if self.installed {
                self.payload.require_private_data(name)?;
            }
            if Stamp::read(&self.payload.read(name)?)? != *stamp {
                return Err(Payload);
            }
        }
        Ok(())
    }
    /// A host-local plan may retain this digest, never the paths or raw stamps.
    pub fn binding(&self) -> Result<String, Failure> {
        let ids = [self.root, self.source, &self.payload].map(|d| {
            let id = d.identity();
            (id.device, id.inode)
        });
        Ok(records::digest(
            &serde_json::to_vec(&(
                ids,
                self.trusted.observations(),
                &self.inventory,
                &self.stamps,
            ))
            .map_err(|_| Payload)?,
        ))
    }
    pub fn members(&self) -> Vec<(String, u64, String)> {
        let mut files = vec![
            (
                "conversion.json".to_owned(),
                self.raw.len() as u64,
                records::digest(&self.raw),
            ),
            (
                "conversion.json.sig".to_owned(),
                self.sig.len() as u64,
                records::digest(&self.sig),
            ),
        ];
        files.extend(
            self.kit
                .files
                .iter()
                .map(|(path, m)| (format!("payload/{path}"), m.size, m.sha256.clone())),
        );
        files
    }
    pub fn evidence(&self) -> ConversionEvidence {
        ConversionEvidence {
            release: self.kit.release.clone(),
            target: self.kit.target.clone(),
            source_sha256: self.kit.source_sha256.clone(),
            manifest_sha256: records::digest(&self.raw),
            python: self.kit.python.clone(),
            packages: self.kit.packages.len(),
            active_requirements: self.active_requirements,
            bytes: self.kit.files.values().map(|f| f.size).sum(),
            expanded_files: self.expanded.0,
            expanded_bytes: self.expanded.1,
            recovery_verified: false,
            qualified: false,
            execution: false,
        }
    }
    pub fn peak(&self, unit: u64) -> Result<u64, Failure> {
        let sizes = self
            .kit
            .files
            .values()
            .map(|m| m.size)
            .chain([
                self.raw.len() as u64,
                self.sig.len() as u64,
                unit,
                unit,
                unit,
            ])
            .chain(self.kit.assets()?.sizes());
        space(sizes, unit, u64::MAX, false).map_err(|_| Failure::Space)
    }
    pub fn stage(
        &self,
        out: &Directory,
        guard: impl Fn() -> Result<(), Failure>,
    ) -> Result<ConversionEvidence, Failure> {
        // Preserve the caller's refusal even when the filesystem callback
        // crosses an encoder or copy operation.
        let refused = std::cell::Cell::new(None);
        self.stage_guarded(out, &|| {
            guard().map_err(|error| {
                refused.set(Some(error));
                rlq_vault::fsx::Failure::io(std::io::ErrorKind::InvalidData)
            })
        })
        .map_err(|error| refused.take().unwrap_or(error))
    }
    fn stage_guarded(
        &self,
        out: &Directory,
        guard: StageGuard<'_>,
    ) -> Result<ConversionEvidence, Failure> {
        guard()?;
        out.require_local_write()?;
        self.current()?;
        if !out.entries()?.is_empty() {
            return Err(Payload);
        }
        let (unit, free) = out.available()?;
        if self.peak(unit)? > free {
            return Err(Failure::Space);
        }
        out.put_new_guarded("conversion.json", &self.raw, guard)?;
        out.put_new_guarded("conversion.json.sig", &self.sig, guard)?;
        guard()?;
        let dest = out.mkdir("payload")?;
        for (name, m) in &self.kit.files {
            guard()?;
            let f = self.payload.read(name)?;
            if self.stamps.get(name) != Some(&Stamp::read(&f)?) {
                return Err(Payload);
            }
            dest.copy_private_data_guarded(name, f, m.size, &m.sha256, guard)?;
        }
        guard()?;
        let proof = self.kit.assets()?.protect_guarded(out, guard)?;
        proof.verify(out)?;
        let verified = verify_conversion(
            out,
            self.source,
            &self.kit.release,
            &self.kit.target,
            self.key,
        )?;
        if verified.manifest_sha256 != records::digest(&self.raw) {
            return Err(Authentication);
        }
        self.current()?;
        guard()?;
        Ok(verified)
    }
}
pub fn verify_conversion(
    root: &Directory,
    source: &Directory,
    version: &str,
    target: &str,
    key: &str,
) -> Result<ConversionEvidence, Failure> {
    let plan = ConversionPlan::open(root, source, version, target, key, true)?;
    plan.kit.assets()?.recheck(root)?.verify(root)?;
    plan.current()?;
    let mut evidence = plan.evidence();
    evidence.recovery_verified = true;
    Ok(evidence)
}
#[cfg(test)]
mod tests;
