//! Cache signed data only. Neither a matching cache nor a supplied key
//! establishes release trust, transitive loader safety or launch approval.
use super::*;
use std::io::ErrorKind;

#[derive(Serialize)]
pub struct CachePlan<'a> {
    #[serde(flatten)]
    evidence: Evidence,
    cache_key: String,
    cache_peak_bytes: u64,
    cache_present: bool,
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
                plan.validate(&existing)?;
                plan.cache_present = true;
                plan.cache_peak_bytes = 0;
            }
            Err(rlq_vault::fsx::Failure(ErrorKind::NotFound, ..)) => (),
            Err(_) => return Err(Payload),
        }
        home.verify()?;
        Ok(plan)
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
    fn validate(&self, root: &Directory) -> Result<(), Failure> {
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
        if closure(&root.child("payload")?, "", &cached.inv, true)? != cached.inv.files.len()
            || root.entries()?.len() != 3
        {
            return Err(Payload);
        }
        root.require_local_write()?;
        Ok(())
    }
    /// Consume the reviewed plan after the caller's local write approval.
    /// Publish only a complete, revalidated directory and never overwrite.
    pub fn materialize(self) -> Result<Evidence, Failure> {
        let Binding {
            source,
            home,
            version,
            signer,
        } = self.binding;
        let home = home.ok_or(Payload)?;
        home.require_local_write()?;
        let data = checked(source, version, &self.evidence.target, signer)?;
        if data.evidence.manifest_sha256 != self.evidence.manifest_sha256
            || data.evidence.static_dependencies != self.evidence.static_dependencies
        {
            return Err(Payload);
        }
        let name = self.name();
        if !self.cache_present {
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
            let pending = home.mkdir(&stage)?;
            pending.require_local_write()?;
            pending.put_new("engine.json", &data.raw)?;
            pending.put_new("engine.json.sig", &data.sig)?;
            let payload = pending.mkdir("payload")?;
            let original = source.child("payload")?;
            for (path, size) in &data.inv.files {
                payload.copy_private_data(
                    path,
                    original.read_path(path)?,
                    *size,
                    data.inv.hashes.get(path).ok_or(Payload)?,
                )?;
            }
            self.validate(&pending)?;
            let final_source = checked(source, version, &self.evidence.target, signer)?;
            if final_source.raw != data.raw
                || final_source.sig != data.sig
                || final_source.evidence.static_dependencies != self.evidence.static_dependencies
            {
                return Err(Payload);
            }
            home.require_local_write()?;
            home.promote(&stage, pending.identity(), home, &name)?;
        }
        self.validate(&home.child(&name)?)?;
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
    let pending = review()?;
    existing
        .child("payload")?
        .child("lib")?
        .put_new("unexpected.dylib", b"extra")?;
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
