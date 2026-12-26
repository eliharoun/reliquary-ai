//! Bind both the portable evidence and independent local observations to a plan.
use super::*;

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
    pub(super) retained: bool,
}
impl Retention {
    pub(super) fn capture(v: &Vault, local: &Directory, version: &str) -> Result<Self> {
        let snapshot = Snapshot::read(v, local)?;
        let retained = !matches!(snapshot.protects(v, local, version), Ok(false));
        let result = Self {
            snapshot,
            local: local.copy_handle()?,
            retained,
        };
        result.verify(v)?;
        Ok(result)
    }
    pub(super) fn verify(&self, v: &Vault) -> Result<()> {
        ensure(Snapshot::read(v, &self.local)? == self.snapshot)
    }
}
