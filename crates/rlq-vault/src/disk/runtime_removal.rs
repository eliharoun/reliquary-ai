//! Only the named, fully reviewed version can leave the engine tree.
//! A staged deletion is never an instruction to resume unlinking.
use super::*;
mod cleanup;
use crate::layout::Transaction;
pub use cleanup::{ModelCleanup, RuntimeCleanup};

pub struct RuntimeRemoval {
    reviewed: bool,
    hashes: BTreeMap<String, String>,
    parent: Directory,
    root: Directory,
    version: String,
    files: BTreeMap<String, Stamp>,
    state: BTreeMap<String, Stamp>,
}
impl RuntimeRemoval {
    pub fn capture(v: &Vault, version: &str) -> Result<Self> {
        ensure(crate::paths::component(version))?;
        let parent = v.root.child("engines")?.child("llama.cpp")?;
        parent.controlled()?;
        let root = parent.child(version)?;
        let mut files = BTreeMap::new();
        walk(&root, "", &mut files, 64)?;
        root.checked_tree(&files)?;
        let state = Self::state(v)?;
        Ok(Self {
            reviewed: false,
            hashes: BTreeMap::new(),
            parent,
            root,
            version: version.into(),
            files,
            state,
        })
    }
    fn state(v: &Vault) -> Result<BTreeMap<String, Stamp>> {
        let mut state = BTreeMap::new();
        for (name, folder) in v.state.entries()? {
            ensure(!folder)?;
            if name
                .strip_suffix(".acceptance.json")
                .is_some_and(|id| records::id(id).is_ok())
            {
                continue;
            }
            state.insert(name.clone(), Stamp::read(&v.state.read(&name)?)?);
        }
        Ok(state)
    }
    pub fn retained(&self) -> bool {
        !self.state.is_empty()
    }
    pub fn binding(&self) -> Result<String> {
        Ok(records::digest(
            &serde_json::to_vec(&(&self.files, &self.state)).map_err(|_| BAD)?,
        ))
    }
    pub fn selection(
        &mut self,
        approved: &Directory,
        names: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, (u64, String)>> {
        ensure(approved.identity() == self.root.identity() && self.files.keys().eq(names.iter()))?;
        self.root.checked_tree(&self.files)?;
        let mut selected = BTreeMap::new();
        for (path, stamp) in &self.files {
            let file = self.root.read_path(path)?;
            ensure(Stamp::read(&file)? == *stamp)?;
            selected.insert(path.clone(), (stamp.len, hex_digest(sha(file)?)));
        }
        self.root.checked_tree(&self.files)?;
        self.hashes = selected
            .iter()
            .map(|(p, (_, h))| (p.clone(), h.clone()))
            .collect();
        self.reviewed = true;
        Ok(selected)
    }
    pub fn apply(
        self,
        v: &Vault,
        tx: &Transaction<'_>,
        operation: Uuid,
        release: bool,
        retire: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure(self.reviewed && (!self.retained() || release))?;
        ensure(tx.runtime_staging(&self.root)?.identity() == v.staging.identity())?;
        ensure(v.root.child("engines")?.child("llama.cpp")?.identity() == self.parent.identity())?;
        let staged = format!("remove-engine-{operation}");
        self.root.checked_tree(&self.files)?;
        ensure(Self::state(v)? == self.state)?;
        tx.record(operation, Phase::Intent, "engines_remove")?;
        tx.verify()?;
        self.parent
            .promote(&self.version, self.root.identity(), &v.staging, &staged)?;
        let moved = v.staging.child(&staged)?;
        ensure(moved.identity() == self.root.identity())?;
        moved.checked_tree(&self.files)?;
        tx.record(operation, Phase::Promoted, "engines_remove")?;
        tx.verify()?;
        ensure(Self::state(v)? == self.state)?;
        retire()?;
        ensure(Self::state(v)? == self.state)?;
        ensure(maybe(self.parent.child(&self.version))?.is_none())?;
        moved.unlink_checked(&self.files, || tx.verify())?;
        tx.record(operation, Phase::Completed, "engines_remove")
    }
}

#[cfg(test)]
#[test]
fn removal_requires_review_and_durable_retirement_before_unlink() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let key = base.mkdir("host")?.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let versions = v.root.mkdir("engines")?.mkdir("llama.cpp")?;
    let version = "v1.2.3";
    let dir = versions.mkdir(version)?;
    dir.put_new("source.tar.gz", b"fixture")?;
    let names = BTreeSet::from(["source.tar.gz".to_string()]);
    let tx = v.writer(Uuid::now_v7())?;
    let capture = || RuntimeRemoval::capture(&v, version);
    assert!(
        capture()?
            .apply(&v, &tx, Uuid::now_v7(), false, || Ok(()))
            .is_err()
    );
    assert!(capture()?.selection(&dir, &BTreeSet::new()).is_err());
    let mut stale = capture()?;
    stale.selection(&dir, &names)?;
    v.state.put_new("new.json", b"state")?;
    assert!(
        stale
            .apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))
            .is_err()
    );
    let mut retained = capture()?;
    retained.selection(&dir, &names)?;
    assert!(
        retained
            .apply(&v, &tx, Uuid::now_v7(), false, || Ok(()))
            .is_err()
    );
    let mut pending = capture()?;
    pending.selection(&dir, &names)?;
    let op = Uuid::now_v7();
    let ticket = pending.ticket(&v, op, "signer", &key)?;
    let review = |signer, ticket: &str| RuntimeCleanup::review(&v, version, signer, ticket, &key);
    assert!(review("signer", &ticket)?.is_none());
    assert!(review("other", &ticket).is_err());
    assert!(review("signer", &format!("{ticket}x")).is_err());
    assert!(pending.apply(&v, &tx, op, true, || Err(BAD)).is_err());
    assert!(maybe(versions.child(version))?.is_none());
    let moved = v.staging.child(&format!("remove-engine-{op}"))?;
    assert_eq!(
        limited(&moved, "source.tar.gz", 64)?.as_deref(),
        Some(b"fixture".as_slice())
    );
    assert_eq!(v.state.entries()?.len(), 1);
    let inspect = || review("signer", &ticket)?.ok_or(BAD);
    let cleanup = inspect()?;
    assert_eq!(cleanup.files().len(), 1);
    assert!(
        cleanup
            .apply(&v, &tx, Uuid::now_v7(), false, || Ok(()))
            .is_err()
    );
    let stale = inspect()?;
    moved.put_new("unexpected", b"foreign")?;
    assert!(inspect().is_err());
    assert!(
        stale
            .apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))
            .is_err()
    );
    let path = tmp
        .join(&fixture)
        .join("vault/.reliquary/staging")
        .join(format!("remove-engine-{op}"));
    std::fs::remove_file(path.join("unexpected"))?;
    assert!(
        inspect()?
            .apply(&v, &tx, Uuid::now_v7(), true, || moved
                .put_new("late", b"foreign"))
            .is_err()
    );
    assert_eq!(
        limited(&moved, "source.tar.gz", 64)?.as_deref(),
        Some(b"fixture".as_slice())
    );
    std::fs::remove_file(path.join("late"))?;
    std::fs::remove_file(path.join("source.tar.gz"))?;
    assert!(inspect()?.files().is_empty());
    inspect()?.apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))?;
    assert!(!path.exists());
    assert!(inspect()?.absent());
    inspect()?.apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))?;
    assert_eq!(v.state.entries()?.len(), 1);
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}
