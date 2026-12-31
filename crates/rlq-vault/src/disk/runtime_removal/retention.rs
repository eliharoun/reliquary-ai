//! Bind both the portable evidence and independent local observations to a plan.
use super::*;
use crate::fsx::Object;

// Only conversion kits for this release depend on the source being removed.
// Observe directory identities, never treat kit contents as verified or selected.
#[derive(serde::Serialize)]
struct Dependencies {
    version: String,
    engines: Object,
    kits: Option<Object>,
    release: Option<Object>,
    targets: BTreeMap<String, Object>,
    // Hold the original directories open across approval to pin their inodes.
    #[serde(skip)]
    held: Vec<Directory>,
}

impl Dependencies {
    fn capture(v: &Vault, version: &str) -> Result<Self> {
        let engines = v.root.child("engines")?;
        let kits = maybe(engines.child("convert-kit"))?;
        let release = kits
            .as_ref()
            .map(|d| maybe(d.child(version)))
            .transpose()?
            .flatten();
        let mut targets = BTreeMap::new();
        let mut held = Vec::new();
        if let Some(dir) = &release {
            for (name, folder, identity) in dir.identified_members(crate::kit::TARGETS.len())? {
                ensure(folder && crate::kit::TARGETS.contains(&name.as_str()))?;
                let target = dir.child(&name)?;
                ensure(target.identity() == identity)?;
                targets.insert(name, identity);
                held.push(target);
            }
        }
        let engines_id = engines.identity();
        let kits_id = kits.as_ref().map(Directory::identity);
        let release_id = release.as_ref().map(Directory::identity);
        held.push(engines);
        held.extend(kits);
        held.extend(release);
        Ok(Self {
            version: version.into(),
            engines: engines_id,
            kits: kits_id,
            release: release_id,
            targets,
            held,
        })
    }

    fn verify(&self, v: &Vault) -> Result<()> {
        for dir in &self.held {
            dir.verify()?;
        }
        let engines = v.root.child("engines")?;
        ensure(engines.identity() == self.engines)?;
        let kits = maybe(engines.child("convert-kit"))?;
        ensure(kits.as_ref().map(Directory::identity) == self.kits)?;
        if let Some(kits) = kits {
            let release = maybe(kits.child(&self.version))?;
            ensure(release.as_ref().map(Directory::identity) == self.release)?;
            if let Some(dir) = release {
                let members = dir.identified_members(crate::kit::TARGETS.len())?;
                ensure(
                    members.len() == self.targets.len()
                        && members.iter().all(|(name, folder, identity)| {
                            *folder && self.targets.get(name) == Some(identity)
                        }),
                )?;
            }
        }
        Ok(())
    }
}

#[derive(serde::Serialize, PartialEq, Eq)]
struct Snapshot {
    state: BTreeMap<String, Stamp>,
    profile: BTreeMap<String, Stamp>,
}
impl Snapshot {
    fn read(v: &Vault, local: &Directory) -> Result<Self> {
        local.require_local_write()?;
        let mut state = BTreeMap::new();
        for (name, folder) in v.state.entries()? {
            ensure(!folder)?;
            state.insert(name.clone(), Stamp::read(&v.state.read(&name)?)?);
        }
        let prefix = format!("{}-", v.id);
        let mut profile = BTreeMap::new();
        for (name, folder) in local.entries()? {
            if name.starts_with(&prefix) && (name.ends_with(".runs") || name.ends_with(".pin")) {
                ensure(!folder)?;
                profile.insert(name.clone(), Stamp::read(&local.read(&name)?)?);
            }
        }
        Ok(Self { state, profile })
    }
    fn protects(&self, v: &Vault, local: &Directory, version: &str) -> Result<bool> {
        let mut witnesses = self.profile.keys().filter(|n| n.ends_with(".runs")).count();
        // Bound work even when a vault contains many valid signed histories.
        let mut budget = 16_u64 << 20;
        for (name, stamp) in &self.state {
            if name
                .strip_suffix(".acceptance.json")
                .is_some_and(|id| records::id(id).is_ok())
            {
                continue;
            }
            let model = records::id(name.strip_suffix(".json").ok_or(BAD)?).map_err(|_| BAD)?;
            budget = budget.checked_sub(stamp.len).ok_or(BAD)?;
            ensure(self.profile.contains_key(&format!("{}-{model}.runs", v.id)))?;
            witnesses = witnesses.checked_sub(1).ok_or(BAD)?;
            if generation_copy::protects(v, local, model, version)? {
                return Ok(true);
            }
        }
        Ok(witnesses != 0)
    }
}
#[derive(serde::Serialize)]
pub(super) struct Retention {
    #[serde(skip)]
    local: Directory,
    snapshot: Snapshot,
    dependencies: Dependencies,
    pub(super) retained: bool,
}
impl Retention {
    pub(super) fn capture(v: &Vault, local: &Directory, version: &str) -> Result<Self> {
        let dependencies = Dependencies::capture(v, version)?;
        let snapshot = Snapshot::read(v, local)?;
        let retained = !matches!(snapshot.protects(v, local, version), Ok(false));
        let result = Self {
            snapshot,
            dependencies,
            local: local.copy_handle()?,
            retained,
        };
        result.verify(v)?;
        Ok(result)
    }
    pub(super) fn verify(&self, v: &Vault) -> Result<()> {
        ensure(Snapshot::read(v, &self.local)? == self.snapshot)?;
        self.verify_dependencies(v)
    }
    pub(super) fn verify_dependencies(&self, v: &Vault) -> Result<()> {
        self.dependencies.verify(v)
    }
    pub(super) fn dependent_kits(&self) -> Vec<String> {
        self.dependencies.targets.keys().cloned().collect()
    }
}
