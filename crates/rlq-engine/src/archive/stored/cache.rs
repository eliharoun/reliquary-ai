//! Cache signed data only. Neither a matching cache nor a supplied key
//! establishes release trust, transitive loader safety or launch approval.
use super::*;
use rlq_vault::fsx::Object;
use std::io::ErrorKind;

pub(super) struct Snapshot {
    home: Object,
    name: String,
    folder: Object,
    payload: Object,
    pub(super) stamps: BTreeMap<String, Stamp>,
    inventory: Inventory,
}

impl Snapshot {
    #[cfg(target_os = "macos")]
    pub(super) fn installation(&self) -> (Object, Object, Object) {
        (self.home, self.folder, self.payload)
    }
    pub(super) fn open_payload(&self, home: &Directory) -> Result<Directory, Failure> {
        self.check_home(home)?;
        let dir = home.child(&self.name)?.child("payload")?;
        if dir.identity() != self.payload {
            return Err(Payload);
        }
        Ok(dir)
    }

    fn check_tree(&self, root: &Directory) -> Result<(), Failure> {
        root.require_local_write()?;
        let payload = root.child("payload")?;
        if root.identity() != self.folder
            || payload.identity() != self.payload
            || root.entries()?.len() != 3
            || closure(&payload, "", &self.inventory, true)? != self.inventory.files.len()
        {
            return Err(Payload);
        }
        for name in ["engine.json", "engine.json.sig"] {
            root.require_private_data(name)?;
        }
        for (path, stamp) in &self.stamps {
            if Stamp::read(&root.read_path(path)?)? != *stamp {
                return Err(Payload);
            }
        }
        if root.child("payload")?.identity() != self.payload {
            return Err(Payload);
        }
        root.verify()?;
        Ok(())
    }

    pub(super) fn check_home(&self, home: &Directory) -> Result<(), Failure> {
        home.require_local_write()?;
        if home.identity() != self.home {
            return Err(Payload);
        }
        self.check_tree(&home.child(&self.name)?)?;
        home.verify()?;
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) fn payload_path(
        &self,
        home: &std::path::Path,
    ) -> Result<std::path::PathBuf, Failure> {
        if !home.is_absolute()
            || home.canonicalize().map_err(|_| Payload)?.as_os_str() != home.as_os_str()
        {
            return Err(Payload);
        }
        let path = home.join(&self.name).join("payload");
        self.check_path(&path)?;
        Ok(path)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) fn check_path(&self, path: &std::path::Path) -> Result<(), Failure> {
        let home = path
            .parent()
            .and_then(std::path::Path::parent)
            .ok_or(Payload)?;
        if home.join(&self.name).join("payload").as_os_str() != path.as_os_str()
            || path.canonicalize().map_err(|_| Payload)?.as_os_str() != path.as_os_str()
        {
            return Err(Payload);
        }
        self.check_home(&Directory::absolute(home)?)
    }
}

#[derive(Serialize)]
pub struct CachePlan<'a> {
    #[serde(flatten)]
    evidence: Evidence,
    cache_key: String,
    cache_peak_bytes: u64,
    cache_present: bool,
    #[serde(skip)]
    pub(super) snapshot: Option<Box<Snapshot>>,
    #[serde(skip)]
    binding: Binding<'a>,
    #[serde(skip)]
    originals: BTreeMap<String, Stamp>,
    #[serde(skip)]
    files: BTreeMap<String, (u64, String)>,
}

struct Binding<'a> {
    source: &'a Directory,
    home: Option<&'a Directory>,
    version: &'a str,
    signer: &'a str,
}

fn peak(data: &Checked, unit: u64) -> Result<u64, Failure> {
    if unit == 0 {
        return Err(Payload);
    }
    let blocks = data
        .inv
        .files
        .values()
        .copied()
        .chain([data.raw.len() as u64, data.sig.len() as u64])
        .try_fold(data.inv.directories.len() as u64 + 4, |sum, n| {
            sum.checked_add(n.div_ceil(unit))
        })
        .ok_or(Payload)?;
    blocks.checked_mul(unit).ok_or(Payload)
}

impl<'a> CachePlan<'a> {
    pub fn review(
        source: &'a Directory,
        home: &'a Directory,
        version: &'a str,
        target: &str,
        signer: &'a str,
    ) -> Result<Self, Failure> {
        Self::review_checked(
            source,
            home,
            version,
            signer,
            checked(source, version, target, signer)?,
        )
    }

    pub(super) fn review_checked(
        source: &'a Directory,
        home: &'a Directory,
        version: &'a str,
        signer: &'a str,
        data: Checked,
    ) -> Result<Self, Failure> {
        home.require_local_write()?;
        if source.identity() == home.identity() {
            return Err(Payload);
        }
        Self::prepare(
            source,
            Some(home),
            home.available()?.0,
            version,
            data,
            signer,
        )
    }

    /// Space estimate only. No materialization until a private home is opened.
    pub fn preview_new(
        source: &'a Directory,
        unit: u64,
        version: &'a str,
        target: &str,
        signer: &'a str,
    ) -> Result<Self, Failure> {
        Self::prepare(
            source,
            None,
            unit,
            version,
            checked(source, version, target, signer)?,
            signer,
        )
    }

    fn prepare(
        source: &'a Directory,
        home: Option<&'a Directory>,
        unit: u64,
        version: &'a str,
        data: Checked,
        signer: &'a str,
    ) -> Result<Self, Failure> {
        let target = &data.evidence.target;
        let mut files = BTreeMap::new();
        for (path, size) in &data.inv.files {
            files.insert(
                format!("payload/{path}"),
                (*size, data.inv.hashes.get(path).ok_or(Payload)?.clone()),
            );
        }
        for (name, bytes) in [("engine.json", &data.raw), ("engine.json.sig", &data.sig)] {
            files.insert(
                name.to_string(),
                (bytes.len() as u64, records::digest(bytes)),
            );
        }
        // The signed manifest binds all component digests, release, target and backend.
        let cache_key = records::digest(
            &serde_json::to_vec(&(
                "rlq-engine-cache-v1",
                signer,
                version,
                target,
                &data.evidence.manifest_sha256,
            ))
            .map_err(|_| Payload)?,
        );
        let mut plan = Self {
            cache_key,
            files,
            cache_peak_bytes: peak(&data, unit)?,
            cache_present: false,
            snapshot: None,
            originals: data.stamps,
            evidence: data.evidence,
            binding: Binding {
                source,
                home,
                version,
                signer,
            },
        };
        let Some(home) = home else { return Ok(plan) };
        match home.child(&plan.name()) {
            Ok(existing) => {
                plan.snapshot = Some(Box::new(plan.validate(&existing)?));
                plan.cache_present = true;
                plan.cache_peak_bytes = 0;
            }
            Err(rlq_vault::fsx::Failure(ErrorKind::NotFound, ..)) => (),
            Err(_) => return Err(Payload),
        }
        home.verify()?;
        Ok(plan)
    }
    // Return only the authenticated archive observations. The caller still
    // checks their stamps after reviewing the private copy.
    pub(super) fn into_observations(self) -> (Evidence, BTreeMap<String, Stamp>) {
        (self.evidence, self.originals)
    }
    pub fn eligible(&self) -> bool {
        self.evidence.static_dependencies == DependencyStatus::Matched
    }
    pub fn originals(&self) -> &BTreeMap<String, Stamp> {
        &self.originals
    }
    pub fn files(&self) -> &BTreeMap<String, (u64, String)> {
        &self.files
    }
    pub(super) fn evidence(&self) -> &Evidence {
        &self.evidence
    }
    pub(super) fn space_sufficient(&self, free: u64) -> bool {
        self.cache_present
            || self
                .cache_peak_bytes
                .checked_add(2 << 30)
                .is_some_and(|n| free >= n)
    }
    pub fn peak_bytes(&self) -> u64 {
        self.cache_peak_bytes
    }
    pub fn present(&self) -> bool {
        self.cache_present
    }
    pub fn name(&self) -> String {
        format!("engine-cache-{}", self.cache_key)
    }
    pub fn duplicate(&self) -> Option<(Object, &BTreeMap<String, Stamp>)> {
        self.snapshot.as_ref().map(|s| (s.folder, &s.stamps))
    }
    fn validate(&self, root: &Directory) -> Result<Snapshot, Failure> {
        let payload = root.child("payload")?.identity();
        root.require_local_write()?;
        if root.entries()?
            != vec![
                ("engine.json".into(), false),
                ("engine.json.sig".into(), false),
                ("payload".into(), true),
            ]
        {
            return Err(Payload);
        }
        root.require_private_data("engine.json")?;
        root.require_private_data("engine.json.sig")?;
        let cached = checked(
            root,
            self.binding.version,
            &self.evidence.target,
            self.binding.signer,
        )?;
        if cached.evidence.manifest_sha256 != self.evidence.manifest_sha256
            || cached.evidence.static_dependencies != self.evidence.static_dependencies
        {
            return Err(Payload);
        }
        let snapshot = Snapshot {
            home: self.binding.home.ok_or(Payload)?.identity(),
            name: self.name(),
            folder: root.identity(),
            payload,
            stamps: cached.stamps,
            inventory: cached.inv,
        };
        snapshot.check_tree(root)?;
        Ok(snapshot)
    }
    /// Consume the reviewed plan after the caller's local write approval.
    /// Publish only a complete, revalidated directory and never overwrite.
    pub fn materialize(self) -> Result<Evidence, Failure> {
        self.materialize_guarded(&|| Ok(()))
    }
    pub fn materialize_guarded(mut self, guard: StageGuard<'_>) -> Result<Evidence, Failure> {
        guard()?;
        let Binding {
            source,
            home,
            version,
            signer,
        } = self.binding;
        let home = home.ok_or(Payload)?;
        home.require_local_write()?;
        let originals = || -> Result<(), Failure> {
            for (path, expected) in &self.originals {
                if Stamp::read(&source.read_path(path)?)? != *expected {
                    return Err(Payload);
                }
            }
            source.verify()?;
            guard()?;
            Ok(())
        };
        let data = checked(source, version, &self.evidence.target, signer)?;
        if data.stamps != self.originals
            || data.evidence.manifest_sha256 != self.evidence.manifest_sha256
            || data.evidence.static_dependencies != self.evidence.static_dependencies
        {
            return Err(Payload);
        }
        let name = self.name();
        let snapshot = if let Some(snapshot) = self.snapshot.take() {
            snapshot
        } else {
            let (unit, free) = home.available()?;
            if !self.space_sufficient(free) {
                return Err(Failure::Space);
            }
            if peak(&data, unit)? != self.cache_peak_bytes
                || !matches!(
                    home.child(&name),
                    Err(rlq_vault::fsx::Failure(ErrorKind::NotFound, ..))
                )
            {
                return Err(Payload);
            }
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|_| Payload)?;
            let stage = format!(".engine-{}.partial", records::digest(&nonce));
            guard()?;
            let pending = home.mkdir(&stage)?;
            pending.require_local_write()?;
            pending.put_new_guarded("engine.json", &data.raw, guard)?;
            pending.put_new_guarded("engine.json.sig", &data.sig, guard)?;
            guard()?;
            let payload = pending.mkdir("payload")?;
            let original = source.child("payload")?;
            for (path, size) in &data.inv.files {
                payload.copy_private_data_guarded(
                    path,
                    original.read_path(path)?,
                    *size,
                    data.inv.hashes.get(path).ok_or(Payload)?,
                    guard,
                )?;
            }
            let pending_snapshot = self.validate(&pending)?;
            let final_source = checked(source, version, &self.evidence.target, signer)?;
            if final_source.stamps != self.originals
                || final_source.raw != data.raw
                || final_source.sig != data.sig
                || final_source.evidence.static_dependencies != self.evidence.static_dependencies
            {
                return Err(Payload);
            }
            home.require_local_write()?;
            guard()?;
            pending_snapshot.check_tree(&pending)?;
            originals()?;
            home.promote(&stage, pending.identity(), home, &name)?;
            Box::new(pending_snapshot)
        };
        self.validate(&home.child(&name)?)?;
        snapshot.check_home(home)?;
        originals()?;
        Ok(data.evidence)
    }
}

#[test]
fn private_copy_and_revalidation() -> Result<(), Failure> {
    const KEY: &str = "ed25519:U7eWV1dMVcE3EEV/fTI8CD9KMnAF8dPUdEVTqt0j/Hg=";
    const SIG: &[u8] =
        b"hRqhgp85XKKx6iSYPi6xT+OrSfDJdovOGIONssqC4pdEnN4wc6T71VrBY9ivCMvyYgsKgv/z42lShlD4iIKnCA==";
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Payload)?;
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let name = format!("cache-test-{}", records::digest(&nonce));
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let home = root.mkdir("local")?;
    let source = root.mkdir("signed")?;
    source.put_new("engine.json", include_bytes!("fixture.json"))?;
    source.put_new("engine.json.sig", SIG)?;
    let payload = source.mkdir("payload")?;
    payload
        .mkdir("bin")?
        .put_new("llama-server", b"inert fixture")?;
    payload
        .mkdir("lib")?
        .put_new("libggml.dylib", b"inert library")?;
    payload.put_new("LICENSE", b"fixture notice")?;
    let review = || CachePlan::review(&source, &home, "v1.2.3", "macos-arm64-metal", KEY);
    let stale = review()?;
    let license = tmp.join(&name).join("signed/payload/LICENSE");
    std::fs::rename(&license, tmp.join(&name).join("held")).map_err(|_| Payload)?;
    payload.put_new("LICENSE", b"fixture notice")?;
    assert!(stale.materialize().is_err());
    assert!(home.entries()?.is_empty());
    let isolated = root.mkdir("aborted")?;
    let aborted = CachePlan::review(&source, &isolated, "v1.2.3", "macos-arm64-metal", KEY)?;
    let destination = aborted.name();
    let stopped = std::cell::Cell::new(false);
    let result = aborted.materialize_guarded(&|| {
        if isolated.entries()?.iter().any(|(leaf, _)| {
            tmp.join(&name)
                .join("aborted")
                .join(leaf)
                .join("payload/LICENSE")
                .exists()
        }) {
            stopped.set(true);
            return Err(rlq_vault::fsx::Failure::io(ErrorKind::PermissionDenied));
        }
        Ok(())
    });
    assert!(result.is_err() && stopped.get());
    assert!(isolated.child(&destination).is_err());
    assert!(
        isolated
            .entries()?
            .iter()
            .all(|(n, _)| n.ends_with(".partial"))
    );
    let plan = review()?;
    let concurrent = review()?;
    let name_in_cache = plan.name();
    let required = plan.peak_bytes().checked_add(2 << 30).ok_or(Payload)?;
    assert!(!plan.space_sufficient(required - 1));
    assert!(plan.space_sufficient(required));
    assert!(!plan.cache_present && plan.cache_peak_bytes > 0 && home.entries()?.is_empty());
    assert!(!plan.materialize()?.execution);
    assert!(concurrent.materialize().is_err());
    let existing = home.child(&name_in_cache)?;
    let second = review()?;
    assert!(second.space_sufficient(0));
    assert!(second.cache_present && second.cache_peak_bytes == 0);
    assert!(!second.materialize()?.execution);
    assert_eq!(home.child(&name_in_cache)?.identity(), existing.identity());
    let before = review()?;
    let cache_path = tmp.join(&name).join("local").join(&name_in_cache);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let held = {
        let code = || {
            SelectedCode::fixture(
                Asset {
                    path: "bin/llama-server".into(),
                    digest: records::digest(b"inert fixture"),
                    size: 13,
                },
                vec![Asset {
                    path: "lib/libggml.dylib".into(),
                    digest: records::digest(b"inert library"),
                    size: 13,
                }],
            )
        };
        let input = cache_path.join("payload");
        let mut selected = code().with_cache(review()?);
        let local = tmp.join(&name).join("local");
        assert_eq!(selected.cache_payload(&local).map_err(|_| Payload)?, input);
        assert!(selected.cache_payload(&local.join(".")).is_err());
        assert!(
            selected
                .cache_payload(std::path::Path::new("local"))
                .is_err()
        );
        selected.bind(&input).map_err(|_| Payload)?;
        let baseline = home.entries()?;
        assert!(selected.stage(&input, || true).is_err());
        assert_eq!(home.entries()?, baseline);
        let (stage, path) = selected
            .stage(&input, || false)
            .map_err(|_| Payload)?
            .ok_or(Payload)?;
        stage.verify(&path)?;
        assert_eq!(selected.program().path, path.join("bin/llama-server"));
        assert!(
            matches!(selected.libraries(), [lib] if lib.path == path.join("lib/libggml.dylib"))
        );
        assert!(!path.join("LICENSE").exists());
        assert!(!path.starts_with(&cache_path));
        drop(stage);
        assert_eq!(home.entries()?, baseline);
        let snapshot = before.snapshot.as_ref().ok_or(Payload)?;
        snapshot.check_path(&cache_path.join("payload"))?;
        assert!(
            snapshot
                .check_path(&tmp.join(&name).join("signed/payload"))
                .is_err()
        );
        let other = root.mkdir("profile")?;
        CachePlan::review(&source, &other, "v1.2.3", "macos-arm64-metal", KEY)?.materialize()?;
        assert!(
            selected
                .cache_payload(&tmp.join(&name).join("profile"))
                .is_err()
        );
        assert!(
            snapshot
                .check_path(
                    &tmp.join(&name)
                        .join("profile")
                        .join(&name_in_cache)
                        .join("payload")
                )
                .is_err()
        );
        selected
    };
    let notice = cache_path.join("payload/LICENSE");
    std::fs::rename(&notice, tmp.join(&name).join("saved-notice")).map_err(|_| Payload)?;
    existing
        .child("payload")?
        .put_new("LICENSE", b"fixture notice")?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert!(held.cache_payload(&tmp.join(&name).join("local")).is_err());
    assert!(
        before
            .snapshot
            .as_ref()
            .ok_or(Payload)?
            .check_home(&home)
            .is_err()
    );
    assert!(
        before.materialize().is_err(),
        "a replacement needs a fresh review"
    );
    let pending = review()?;
    existing
        .child("payload")?
        .child("lib")?
        .put_new("unexpected.dylib", b"extra")?;
    assert!(
        pending
            .snapshot
            .as_ref()
            .ok_or(Payload)?
            .check_home(&home)
            .is_err()
    );
    assert!(pending.materialize().is_err());
    assert!(review().is_err());
    let other = root.mkdir("other")?;
    let pending = CachePlan::review(&source, &other, "v1.2.3", "macos-arm64-metal", KEY)?;
    payload.put_new("unexpected", b"extra")?;
    assert!(pending.materialize().is_err());
    assert!(other.entries()?.is_empty());
    assert_eq!(
        Directory::absolute(&tmp)?.child(&name)?.identity(),
        root.identity()
    );
    std::fs::remove_dir_all(tmp.join(name)).map_err(|_| Payload)?;
    Ok(())
}
