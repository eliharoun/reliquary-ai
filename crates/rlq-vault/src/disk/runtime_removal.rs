//! Only the named, fully reviewed version can leave the engine tree.
//! A staged deletion is never an instruction to resume unlinking.
use super::*;
mod cleanup;
mod retention;
use crate::layout::Transaction;
pub use cleanup::{KitRemoval, ModelCleanup, RetainedRepair, RuntimeCleanup};
use retention::Retention;

pub struct RuntimeRemoval {
    reviewed: bool,
    hashes: BTreeMap<String, String>,
    parent: Directory,
    root: Directory,
    version: String,
    files: BTreeMap<String, Stamp>,
    state: Retention,
}
impl RuntimeRemoval {
    pub fn capture(v: &Vault, local: &Directory, version: &str) -> Result<Self> {
        ensure(crate::paths::component(version))?;
        let parent = v.root.child("engines")?.child("llama.cpp")?;
        parent.controlled()?;
        let root = parent.child(version)?;
        let mut files = BTreeMap::new();
        walk(&root, "", &mut files, 64)?;
        root.checked_tree(&files)?;
        let state = Retention::capture(v, local, version)?;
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
    pub fn retained(&self) -> bool {
        self.state.retained
    }
    pub fn dependent_kits(&self, v: &Vault) -> Result<Vec<String>> {
        self.state.verify_dependencies(v)?;
        Ok(self.state.dependent_kits())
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
        self.state.verify(v)?;
        tx.record(operation, Phase::Intent, "engines_remove")?;
        let verify = || {
            tx.verify()?;
            self.state.verify_dependencies(v)
        };
        self.parent.promote_guarded(
            &self.version,
            self.root.identity(),
            &v.staging,
            &staged,
            verify,
        )?;
        let moved = v.staging.child(&staged)?;
        ensure(moved.identity() == self.root.identity())?;
        moved.checked_tree(&self.files)?;
        tx.record(operation, Phase::Promoted, "engines_remove")?;
        tx.verify()?;
        self.state.verify(v)?;
        retire()?;
        self.state.verify(v)?;
        ensure(maybe(self.parent.child(&self.version))?.is_none())?;
        moved.unlink_checked(&self.files, verify)?;
        verify()?;
        tx.record(operation, Phase::Completed, "engines_remove")
    }
}

#[cfg(test)]
#[test]
fn removal_requires_review_and_durable_retirement_before_unlink() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let local = base.mkdir("host")?;
    let key = local.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let versions = v.root.mkdir("engines")?.mkdir("llama.cpp")?;
    let version = "v1.2.3";
    let dir = versions.mkdir(version)?;
    dir.put_new("source.tar.gz", b"fixture")?;
    let names = BTreeSet::from(["source.tar.gz".to_string()]);
    let tx = v.writer(Uuid::now_v7())?;
    let capture = || RuntimeRemoval::capture(&v, &local, version);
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
    let review =
        |signer, ticket: &str| RuntimeCleanup::review(&v, &local, version, signer, ticket, &key);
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

#[test]
fn conversion_dependencies_bound_before_move_and_during_staged_cleanup() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let local = base.mkdir("host")?;
    let key = local.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let version = "v1.2.3";
    let engines = v.root.mkdir("engines")?;
    let dir = engines.mkdir("llama.cpp")?.mkdir(version)?;
    dir.put_new("source.tar.gz", b"fixture")?;
    let tx = v.writer(Uuid::now_v7())?;
    let review = || -> Result<RuntimeRemoval> {
        let mut removal = RuntimeRemoval::capture(&v, &local, version)?;
        removal.selection(&dir, &BTreeSet::from(["source.tar.gz".into()]))?;
        Ok(removal)
    };
    let absent = review()?;
    assert!(absent.dependent_kits(&v)?.is_empty());
    let kits = engines.mkdir("convert-kit")?;
    kits.mkdir("v1.2.4")?.mkdir("x86_64-apple-darwin")?;
    let unrelated = review()?;
    assert!(unrelated.dependent_kits(&v)?.is_empty());
    let release = kits.mkdir(version)?;
    let mac = "x86_64-apple-darwin";
    let linux = "aarch64-unknown-linux-musl";
    release.mkdir(mac)?;
    let prior = review()?;
    assert_eq!(prior.dependent_kits(&v)?, [mac]);
    assert!(!prior.retained());
    let path = tmp
        .join(&fixture)
        .join("vault/engines/convert-kit")
        .join(version);
    std::fs::rename(path.join(mac), tmp.join(&fixture).join("replaced"))?;
    let original = release.mkdir(mac)?;
    let current = review()?;
    for stale in [absent, unrelated, prior] {
        assert_ne!(stale.binding()?, current.binding()?);
        assert!(stale.dependent_kits(&v).is_err());
        assert!(stale.ticket(&v, Uuid::now_v7(), "signer", &key).is_err());
        assert!(
            stale
                .apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))
                .is_err()
        );
        dir.verify()?;
    }
    let op = Uuid::now_v7();
    let ticket = current.ticket(&v, op, "signer", &key)?;
    let inspect =
        || RuntimeCleanup::review(&v, &local, version, "signer", &ticket, &key)?.ok_or(BAD);
    // The retire callback runs after the move but before the first unlink.
    assert!(
        current
            .apply(&v, &tx, op, false, || {
                release.mkdir(linux)?;
                Ok(())
            })
            .is_err()
    );
    let staged = v.staging.child(&format!("remove-engine-{op}"))?;
    staged.read("source.tar.gz")?;
    let previous = inspect()?;
    assert_eq!(previous.dependent_kits(&v)?, [linux, mac]);
    std::fs::remove_dir(path.join(linux))?;
    let current = inspect()?;
    assert_ne!(current.binding()?, previous.binding()?);
    assert!(previous.dependent_kits(&v).is_err());
    assert!(
        previous
            .apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))
            .is_err()
    );
    assert!(
        current
            .apply(&v, &tx, Uuid::now_v7(), false, || {
                release.mkdir(linux)?;
                Ok(())
            })
            .is_err()
    );
    staged.read("source.tar.gz")?;
    inspect()?.apply(&v, &tx, Uuid::now_v7(), false, || Ok(()))?;
    assert!(inspect()?.absent());
    original.verify()?;
    release.child(linux)?;
    release.mkdir("unknown")?;
    assert!(inspect().is_err());
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}
