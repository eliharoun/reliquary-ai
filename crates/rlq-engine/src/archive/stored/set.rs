//! Review a whole version before any writes. Only the calling vault
//! transaction can promote the resulting private partial directory.
use super::*;
use crate::release::{EXTRA, STANDARD};

#[derive(Serialize)]
pub struct BundlePlan<'a> {
    version: &'a str,
    source: SourceEvidence,
    targets: Vec<Target>,
    // Private approval evidence only. The ready name remains content based.
    inputs: Vec<BundleInput>,
    pub peak_bytes: u64,
    ready: String,
    reuse: Option<(u64, u64)>,
    #[serde(skip)]
    input: &'a Directory,
    #[serde(skip)]
    staging: &'a Directory,
    #[serde(skip)]
    signer: &'a str,
}

#[derive(Serialize)]
pub(super) struct BundleInput {
    target: Option<String>,
    directory: rlq_vault::fsx::Object,
    files: BTreeMap<String, Stamp>,
}
impl BundleInput {
    pub(super) fn capture(
        dir: &Directory,
        target: Option<&str>,
        archive: &str,
    ) -> Result<Self, Failure> {
        let names = if target.is_some() {
            ["engine.json", "engine.json.sig", archive]
        } else {
            ["source.json", "source.json.sig", archive]
        };
        let mut files = BTreeMap::new();
        for name in names {
            files.insert(name.to_owned(), Stamp::read(&dir.read(name)?)?);
        }
        Ok(Self {
            target: target.map(str::to_owned),
            directory: dir.identity(),
            files,
        })
    }
    pub(super) fn verify(&self, input: &Directory) -> Result<(), Failure> {
        let child;
        let dir = if let Some(id) = &self.target {
            child = input.child(id)?;
            &child
        } else {
            input
        };
        if dir.identity() != self.directory {
            return Err(Payload);
        }
        for (name, stamp) in &self.files {
            if Stamp::read(&dir.read(name)?)? != *stamp {
                return Err(Payload);
            }
        }
        dir.verify()?;
        Ok(())
    }
}
#[derive(Serialize)]
pub struct Target {
    pub target: String,
    pub manifest_sha256: String,
    pub asset: String,
    pub asset_bytes: u64,
    pub asset_sha256: String,
    pub minimum_os: String,
    pub publisher_digest: bool,
    pub expanded_bytes: u64,
}
pub struct PendingVersion {
    pub name: String,
    pub directory: Directory,
    pub proofs: BTreeMap<String, (String, rlq_vault::disk::assets::AssetProof)>,
}
pub(super) fn selection(all: bool, only: Option<&str>) -> Result<Vec<&'static str>, Failure> {
    if let Some(id) = only {
        if all || id.ends_with("-cudart") {
            return Err(Payload);
        }
        let mut selected = Vec::new();
        for &(name, _) in STANDARD.iter().chain(EXTRA) {
            if name == id || (id.ends_with("-cuda") && name.strip_suffix("rt") == Some(id)) {
                selected.push(name);
            }
        }
        if selected.len() != 1 + usize::from(id.ends_with("-cuda")) {
            return Err(Payload);
        }
        Ok(selected)
    } else {
        Ok(STANDARD
            .iter()
            .chain(if all { EXTRA } else { &[] })
            .map(|(id, _)| *id)
            .collect())
    }
}
/// An installed target counts as present only with the matching signed
/// source, exact payload closure and independently recomputed repair sets.
/// This is storage evidence only. No loader or execution authority follows.
pub struct StoredSelection {
    pub commit: String,
    pub targets: Vec<String>,
    pub missing_digests: Vec<String>,
}
pub fn review_installed(
    root: &Directory,
    version: &str,
    signer: &str,
    all: bool,
    only: Option<&str>,
) -> Result<StoredSelection, Failure> {
    let Installed { source, items, .. } = installed(root, version, signer, all, only, None)?;
    let mut missing_digests = Vec::new();
    if !source.publisher_digest {
        missing_digests.push("source.tar.gz".into());
    }
    let mut targets = Vec::new();
    for e in items {
        if !e.publisher_digest {
            missing_digests.push(e.asset);
        }
        targets.push(e.target);
    }
    Ok(StoredSelection {
        commit: source.commit,
        targets,
        missing_digests,
    })
}

pub struct QuantizerInventory {
    pub qualification: crate::release::Qualification,
    pub build: Option<String>,
    pub executable_sha256: String,
    pub manifest_sha256: String,
    pub source_sha256: String,
    pub imports_matched: bool,
    /// Unpacked executable and statically imported bundled libraries only.
    pub startup_code_bytes: Option<u64>,
    pub startup_library_count: Option<usize>,
    pub session_peak_bytes: Option<u64>,
    pub companion_sha256: Option<String>,
    /// Additional space in the private profile, excluding the reserve.
    /// A paired target has no single verified cache.
    pub cache: Option<CacheCost>,
}

pub struct CacheCost {
    pub verified: bool,
    pub peak_bytes: u64,
}

/// Authenticated archives only. No claims about command options or launch safety.
pub fn quantizer_inventory(
    root: &Directory,
    home: &Directory,
    version: &str,
    signer: &str,
    target: &str,
) -> Result<QuantizerInventory, Failure> {
    let Installed {
        source,
        items,
        cache,
        tool,
    } = installed(root, version, signer, false, Some(target), Some(home))?;
    let main = items.iter().find(|e| e.target == target).ok_or(Payload)?;
    let companion_sha256 = items
        .iter()
        .find(|e| e.target != target)
        .map(|e| e.manifest_sha256.clone());
    let (qualification, build) = tool.as_ref().map_or(
        (crate::release::Qualification::Unqualified, None),
        quantizer::Tool::qualification,
    );
    Ok(QuantizerInventory {
        qualification,
        build,
        executable_sha256: main.quantizer_sha256.clone().ok_or(Payload)?,
        manifest_sha256: main.manifest_sha256.clone(),
        source_sha256: source.manifest_sha256,
        imports_matched: items
            .iter()
            .all(|e| e.static_dependencies == DependencyStatus::Matched),
        startup_code_bytes: main.quantizer_startup_bytes,
        startup_library_count: tool.as_ref().map(|t| t.libraries()),
        session_peak_bytes: tool.as_ref().map(|t| t.peak()),
        companion_sha256,
        cache,
    })
}

struct Installed {
    tool: Option<quantizer::Tool>,
    source: SourceEvidence,
    items: Vec<Evidence>,
    cache: Option<CacheCost>,
}

pub(super) fn reviewed_tool(
    root: &Directory,
    home: &Directory,
    version: &str,
    signer: &str,
    target: &str,
) -> Result<quantizer::Tool, Failure> {
    installed(root, version, signer, false, Some(target), Some(home))?
        .tool
        .ok_or(Payload)
}

fn installed(
    root: &Directory,
    version: &str,
    signer: &str,
    all: bool,
    only: Option<&str>,
    home: Option<&Directory>,
) -> Result<Installed, Failure> {
    let ids = selection(all, only)?;
    root.require_local_write()?;
    let before = root.entries()?;
    let stamps = |dir: &Directory| {
        ["source.json", "source.json.sig", "source.tar.gz"]
            .map(|file| Stamp::read(&dir.read(file)?))
    };
    let initial = stamps(root).into_iter().collect::<Result<Vec<_>, _>>()?;
    let source = verify_source(root, version, signer)?;
    if !source.recovery_verified {
        return Err(Payload);
    }
    let mut items = Vec::new();
    let mut observed = Vec::new();
    // A CUDA runtime and its companion cannot be represented by one
    // CachePlan. Never report a partial copy as a match for that pair.
    let single_home = home.filter(|_| ids.len() == 1);
    let mut cache = None;
    let mut tool = None;
    for id in ids {
        let dir = root.child(id)?;
        dir.require_local_write()?;
        for name in ["engine.json", "engine.json.sig"] {
            dir.require_private_data(name)?;
        }
        let item = checked(&dir, version, id, signer)?;
        let e = &item.evidence;
        if e.commit != source.commit
            || !e.recovery_verified
            || closure(&dir.child("payload")?, "", &item.inv, true)? != item.inv.files.len()
        {
            return Err(Payload);
        }
        let (evidence, stamps) = if let Some(home) = single_home {
            if item.quantizer_imports.is_some() {
                tool = Some(quantizer::Tool::select(
                    &item,
                    home.available()?.0,
                    &initial,
                    &dir,
                    version,
                    signer,
                    &source.manifest_sha256,
                )?);
            }
            let mut copy = CachePlan::review_checked(&dir, home, version, signer, item)?;
            if let Some(tool) = &mut tool {
                tool.snapshot = copy.snapshot.take();
            }
            cache = Some(CacheCost {
                verified: copy.present(),
                peak_bytes: copy.peak_bytes(),
            });
            copy.into_observations()
        } else {
            (item.evidence, item.stamps)
        };
        items.push(evidence);
        observed.push((dir, stamps));
    }
    for (dir, files) in observed {
        for (path, stamp) in files {
            if Stamp::read(&dir.read_path(&path)?)? != stamp {
                return Err(Payload);
            }
        }
        dir.verify()?;
    }
    if initial != stamps(root).into_iter().collect::<Result<Vec<_>, _>>()? {
        return Err(Payload);
    }
    if root.entries()? != before {
        return Err(Payload);
    }
    root.verify()?;
    Ok(Installed {
        tool,
        source,
        items,
        cache,
    })
}
impl<'a> BundlePlan<'a> {
    pub fn ready_name(&self) -> &str {
        &self.ready
    }
    pub fn reusing(&self) -> bool {
        self.reuse.is_some()
    }
    fn ready_dir(&self) -> Result<Option<Directory>, Failure> {
        match self.staging.child(&self.ready) {
            Ok(dir) => Ok(Some(dir)),
            Err(rlq_vault::fsx::Failure(std::io::ErrorKind::NotFound, ..)) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }
    pub fn source(&self) -> &SourceEvidence {
        &self.source
    }
    pub fn review(
        input: &'a Directory,
        staging: &'a Directory,
        version: &'a str,
        signer: &'a str,
        all: bool,
        only: Option<&str>,
    ) -> Result<Self, Failure> {
        Self::prepare(input, staging, version, signer, &selection(all, only)?)
    }
    fn prepare(
        input: &'a Directory,
        staging: &'a Directory,
        version: &'a str,
        signer: &'a str,
        ids: &[&str],
    ) -> Result<Self, Failure> {
        staging.require_local_write()?;
        if input.identity() == staging.identity() {
            return Err(Payload);
        }
        let (unit, free) = staging.available()?;
        let plan = SourcePlan::review(input, version, signer)?;
        let source = plan.evidence();
        let mut inputs = vec![BundleInput::capture(input, None, "source.tar.gz")?];
        // Bracket the authenticated re-read with the captured stamps and
        // the final full-set check, including targets reviewed earlier.
        plan.current()?;
        // Include version, two parent directories and journal allocation.
        let mut peak_bytes = plan
            .peak(unit)?
            .checked_add(unit.checked_mul(8).ok_or(Failure::Space)?)
            .ok_or(Failure::Space)?;
        let mut targets = Vec::new();
        for id in ids {
            let dir = input.child(id)?;
            let p = StagePlan::inspect(&dir, staging, version, id, signer, false)?;
            let m = &p.manifest;
            if m.commit != source.commit {
                return Err(Payload);
            }
            inputs.push(BundleInput::capture(&dir, Some(id), &m.asset)?);
            p.current()?;
            peak_bytes = peak_bytes
                .checked_add(
                    p.required_with_reserve()
                        .checked_sub(2 << 30)
                        .ok_or(Failure::Space)?,
                )
                .ok_or(Failure::Space)?;
            targets.push(Target {
                target: m.target.clone(),
                manifest_sha256: records::digest(&p.raw),
                asset: m.asset.clone(),
                asset_bytes: m.asset_bytes,
                asset_sha256: m.asset_sha256.clone(),
                minimum_os: m.minimum_os.clone(),
                publisher_digest: m.publisher_sha256.is_some(),
                expanded_bytes: p.inv.total,
            });
        }
        let fingerprint = records::digest(
            &serde_json::to_vec(&(version, signer, &source.manifest_sha256, &targets))
                .map_err(|_| Payload)?,
        );
        let mut bundle = Self {
            input,
            staging,
            version,
            source,
            targets,
            inputs,
            peak_bytes,
            signer,
            ready: format!(".version-{fingerprint}.ready"),
            reuse: None,
        };
        // A matching name only locates a candidate. Rebuild all expected
        // recovery data, verify membership and compare the signed manifests.
        if let Some(dir) = bundle.ready_dir()? {
            bundle.verify(&dir)?;
            let id = dir.identity();
            bundle.reuse = Some((id.device, id.inode));
            bundle.peak_bytes = unit.checked_mul(8).ok_or(Failure::Space)?;
        }
        rlq_vault::fsx::space([bundle.peak_bytes], unit, free, false)
            .map_err(|_| Failure::Space)?;
        bundle.verify_input()?;
        Ok(bundle)
    }
    pub fn verify_input(&self) -> Result<(), Failure> {
        for item in &self.inputs {
            item.verify(self.input)?;
        }
        self.input.verify()?;
        Ok(())
    }
    pub fn verify(&self, root: &Directory) -> Result<(), Failure> {
        self.proofs(root).map(drop)
    }
    /// Recompute these from the authenticated payloads after promotion.
    pub fn proofs(
        &self,
        root: &Directory,
    ) -> Result<BTreeMap<String, (String, rlq_vault::disk::assets::AssetProof)>, Failure> {
        root.require_local_write()?;
        let entries = root.entries()?;
        let (source, proof) = source::verified(root, self.version, self.signer)?;
        if entries.len() != 5 + self.targets.len()
            || source.manifest_sha256 != self.source.manifest_sha256
        {
            return Err(Payload);
        }
        let mut proofs = BTreeMap::from([("source".into(), (source.manifest_sha256, proof))]);
        for t in &self.targets {
            let dir = root.child(&t.target)?;
            dir.require_local_write()?;
            for file in ["engine.json", "engine.json.sig"] {
                dir.require_private_data(file)?;
            }
            let check = checked(&dir, self.version, &t.target, self.signer)?;
            if !check.evidence.recovery_verified
                || check.evidence.manifest_sha256 != t.manifest_sha256
                || closure(&dir.child("payload")?, "", &check.inv, true)? != check.inv.files.len()
            {
                return Err(Payload);
            }
            proofs.insert(
                t.target.clone(),
                (t.manifest_sha256.clone(), check.proof.ok_or(Payload)?),
            );
            dir.verify()?;
        }
        if root.entries()? != entries {
            return Err(Payload);
        }
        root.verify()?;
        Ok(proofs)
    }
    pub fn stage(&self) -> Result<PendingVersion, Failure> {
        self.stage_guarded(&|| Ok(()))
    }
    pub fn stage_guarded(&self, guard: StageGuard<'_>) -> Result<PendingVersion, Failure> {
        guard()?;
        self.verify_input()?;
        self.staging.require_local_write()?;
        let (unit, free) = self.staging.available()?;
        rlq_vault::fsx::space([self.peak_bytes], unit, free, false).map_err(|_| Failure::Space)?;
        let source = SourcePlan::review(self.input, self.version, self.signer)?;
        if source.evidence().manifest_sha256 != self.source.manifest_sha256 {
            return Err(Authentication);
        }
        let previous = self.ready_dir()?;
        if let Some(expected) = self.reuse {
            let directory = previous.ok_or(Payload)?;
            let id = directory.identity();
            if (id.device, id.inode) != expected {
                return Err(Payload);
            }
            for t in &self.targets {
                guard()?;
                let dir = self.input.child(&t.target)?;
                let p = StagePlan::inspect(
                    &dir,
                    self.staging,
                    self.version,
                    &t.target,
                    self.signer,
                    false,
                )?;
                if records::digest(&p.raw) != t.manifest_sha256 {
                    return Err(Authentication);
                }
            }
            let proofs = self.proofs(&directory)?;
            guard()?;
            self.verify_input()?;
            return Ok(PendingVersion {
                name: self.ready.clone(),
                directory,
                proofs,
            });
        }
        if previous.is_some() {
            return Err(Payload);
        }
        let mut salt = [0; 16];
        getrandom::fill(&mut salt).map_err(|_| Payload)?;
        let name = format!(".version-{}.partial", records::digest(&salt));
        guard()?;
        self.verify_input()?;
        let directory = self.staging.mkdir(&name)?;
        source.stage_guarded(&directory, guard)?;
        for t in &self.targets {
            guard()?;
            let dir = self.input.child(&t.target)?;
            let p = StagePlan::review(&dir, self.staging, self.version, &t.target, self.signer)?;
            if records::digest(&p.raw) != t.manifest_sha256 {
                return Err(Authentication);
            }
            let item = p.stage_guarded(guard)?;
            guard()?;
            self.verify_input()?;
            self.staging
                .promote(&item.name, item.directory.identity(), &directory, &t.target)?;
        }
        let proofs = self.proofs(&directory)?;
        guard()?;
        self.verify_input()?;
        self.staging
            .promote(&name, directory.identity(), self.staging, &self.ready)?;
        let ready = self.staging.child(&self.ready)?;
        if ready.identity() != directory.identity() {
            return Err(Payload);
        }
        guard()?;
        self.verify_input()?;
        Ok(PendingVersion {
            name: self.ready.clone(),
            directory: ready,
            proofs,
        })
    }
}
#[cfg(test)]
mod tests;
