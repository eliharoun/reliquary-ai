//! Signed archive requirements before the first network request.
use super::*;

/// Private metadata bound to the approval, including signed records and
/// short files. Only fully audited archives may supply bytes for reuse.
#[derive(Serialize, PartialEq, Eq)]
pub struct FetchSnapshot {
    root: rlq_vault::fsx::Object,
    targets: BTreeMap<String, rlq_vault::fsx::Object>,
    files: BTreeMap<String, Stamp>,
}

pub struct FetchSet {
    pub commit: String,
    pub archives: Vec<Requirement>,
    records: FetchSnapshot,
}
pub struct Requirement {
    pub target: Option<String>,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    raw: Vec<u8>,
    sig: Vec<u8>,
}

fn signed(dir: &Directory, base: &str, key: &str) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    let raw = bounded(dir, base, 4 << 20)?;
    let sig = bounded(dir, &format!("{base}.sig"), 88)?;
    records::authenticate_runtime(key, &raw, &sig).map_err(|_| Authentication)?;
    dir.verify()?;
    Ok((raw, sig))
}

impl FetchSnapshot {
    // The external input may contain other releases or targets. Bind only
    // the selected records, without requiring a private, writable directory.
    fn external<'a>(
        input: &Directory,
        ids: impl Iterator<Item = &'a str>,
    ) -> Result<Self, Failure> {
        input.verify()?;
        let mut files = BTreeMap::new();
        let mut targets = BTreeMap::new();
        let stamp = |dir: &Directory, name: &str| {
            Stamp::read(&dir.read(name).map_err(|_| Authentication)?).map_err(|_| Authentication)
        };
        for name in ["source.json", "source.json.sig"] {
            files.insert(name.to_owned(), stamp(input, name)?);
        }
        for id in ids {
            let target = input.child(id)?;
            targets.insert(id.to_owned(), target.identity());
            for name in ["engine.json", "engine.json.sig"] {
                files.insert(format!("{id}/{name}"), stamp(&target, name)?);
            }
            target.verify()?;
        }
        input.verify()?;
        Ok(Self {
            root: input.identity(),
            targets,
            files,
        })
    }
}

impl FetchSet {
    pub fn review(
        input: &Directory,
        version: &str,
        key: &str,
        all: bool,
        only: Option<&str>,
    ) -> Result<Self, Failure> {
        let ids = set::selection(all, only)?;
        let records = FetchSnapshot::external(input, ids.iter().copied())?;
        let (raw, sig) = signed(input, "source.json", key)?;
        let (commit, bytes, sha256) = source::fetch_record(&raw, version)?;
        let mut archives = vec![Requirement {
            target: None,
            name: "source.tar.gz".into(),
            bytes,
            sha256,
            raw,
            sig,
        }];
        for id in ids {
            let (raw, sig) = signed(&input.child(id)?, "engine.json", key)?;
            let m: Manifest = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
                .map_err(|_| Payload)?;
            m.inventory(version, id)?;
            if m.commit != commit {
                return Err(Payload);
            }
            archives.push(Requirement {
                target: Some(m.target),
                name: m.asset,
                bytes: m.asset_bytes,
                sha256: m.asset_sha256,
                raw,
                sig,
            });
        }
        let reviewed = Self {
            commit,
            archives,
            records,
        };
        reviewed.check_records(input)?;
        Ok(reviewed)
    }

    pub fn record_snapshot(&self) -> &FetchSnapshot {
        &self.records
    }

    fn check_records(&self, input: &Directory) -> Result<(), Failure> {
        let ids = self.archives.iter().filter_map(|a| a.target.as_deref());
        if FetchSnapshot::external(input, ids)? != self.records {
            return Err(Payload);
        }
        Ok(())
    }

    /// Recheck the external signed instructions independently of the staged
    /// copies. A successful audit of those copies cannot detect a withdrawal.
    pub fn verify_records(&self, input: &Directory, key: &str) -> Result<(), Failure> {
        self.check_records(input)?;
        for item in &self.archives {
            if let Some(id) = &item.target {
                item.verify_record(&input.child(id)?, key)?;
            } else {
                item.verify_record(input, key)?;
            }
        }
        self.check_records(input)
    }

    // Enumerate only the two expected levels, without following an
    // unexpected directory. Keep rechecks independent of archive sizes.
    fn snapshot(&self, root: &Directory) -> Result<FetchSnapshot, Failure> {
        root.require_local_write()?;
        let mut result = FetchSnapshot {
            root: root.identity(),
            targets: BTreeMap::new(),
            files: BTreeMap::new(),
        };
        let entries = root.entries()?;
        if entries.len() > self.archives.len() + 2 {
            return Err(Payload);
        }
        for (name, directory) in entries {
            if directory {
                if !self
                    .archives
                    .iter()
                    .any(|a| a.target.as_ref() == Some(&name))
                {
                    return Err(Payload);
                }
                let child = root.child(&name)?;
                child.require_local_write()?;
                result.targets.insert(name.clone(), child.identity());
                let members = child.entries()?;
                if members.len() > 3 {
                    return Err(Payload);
                }
                for (member, nested) in members {
                    if nested {
                        return Err(Payload);
                    }
                    child.require_private_data(&member)?;
                    let stamp = Stamp::read(&child.read(&member)?)?;
                    result.files.insert(format!("{name}/{member}"), stamp);
                }
                child.verify()?;
            } else {
                root.require_private_data(&name)?;
                result
                    .files
                    .insert(name.clone(), Stamp::read(&root.read(&name)?)?);
            }
        }
        root.verify()?;
        Ok(result)
    }

    pub fn verify_snapshot(
        &self,
        root: &Directory,
        expected: &FetchSnapshot,
    ) -> Result<(), Failure> {
        if &self.snapshot(root)? != expected {
            return Err(Payload);
        }
        Ok(())
    }

    /// Reopen every completed archive through the same signed, bounded
    /// parsers used by the offline installer. No extracted file is written.
    pub fn audit(
        &self,
        root: &Directory,
        parent: &Directory,
        version: &str,
        key: &str,
    ) -> Result<FetchSnapshot, Failure> {
        let (complete, snapshot) = self.review_partial(root, parent, version, key)?;
        if complete.len() != self.archives.len() {
            return Err(Payload);
        }
        Ok(snapshot)
    }

    pub fn completed(
        &self,
        root: &Directory,
        parent: &Directory,
        version: &str,
        key: &str,
    ) -> Result<BTreeMap<String, Stamp>, Failure> {
        self.review_partial(root, parent, version, key)
            .map(|(complete, _)| complete)
    }

    /// Accept only the prefix a sequential download may have produced.
    /// The final archive can be missing or short. It never earns reuse.
    pub fn review_partial(
        &self,
        root: &Directory,
        parent: &Directory,
        version: &str,
        key: &str,
    ) -> Result<(BTreeMap<String, Stamp>, FetchSnapshot), Failure> {
        let snapshot = self.snapshot(root)?;
        let entries = root.entries()?;
        let mut expected = Vec::new();
        let mut complete = BTreeMap::new();
        for item in &self.archives {
            let child;
            let dir = if let Some(id) = &item.target {
                if !entries.contains(&(id.clone(), true)) {
                    break;
                }
                expected.push((id.clone(), true));
                child = root.child(id)?;
                child.require_local_write()?;
                &child
            } else {
                root
            };
            let listing = dir.entries()?;
            let mut names = vec![];
            for (name, _) in item.records() {
                dir.require_private_data(name)?;
                names.push((name.to_owned(), false));
            }
            item.verify_record(dir, key)?;
            let mut stamp = None;
            if listing.contains(&(item.name.clone(), false)) {
                names.push((item.name.clone(), false));
                dir.require_private_data(&item.name)?;
                let before = Stamp::read(&dir.read(&item.name)?)?;
                if before.len > item.bytes {
                    return Err(Payload);
                }
                if before.len == item.bytes {
                    if let Some(id) = &item.target {
                        let p = StagePlan::inspect(dir, parent, version, id, key, false)?;
                        if p.raw != item.raw {
                            return Err(Authentication);
                        }
                    } else {
                        let p = SourcePlan::review(dir, version, key)?;
                        if p.evidence().manifest_sha256 != records::digest(&item.raw) {
                            return Err(Authentication);
                        }
                    }
                    stamp = Some(before);
                }
                if Stamp::read(&dir.read(&item.name)?)? != before {
                    return Err(Payload);
                }
            }
            if item.target.is_some() {
                names.sort();
                if listing != names || dir.entries()? != names {
                    return Err(Payload);
                }
            } else {
                expected.extend(names);
            }
            dir.verify()?;
            let Some(stamp) = stamp else { break };
            complete.insert(item.path(), stamp);
        }
        expected.sort();
        if entries != expected || root.entries()? != entries {
            return Err(Payload);
        }
        // Later archive scans may take minutes. Recheck every earlier
        // member and its directory before returning the reviewed prefix.
        self.verify_snapshot(root, &snapshot)?;
        Ok((complete, snapshot))
    }
}
impl Requirement {
    fn verify_record(&self, dir: &Directory, key: &str) -> Result<(), Failure> {
        let (raw, sig) = signed(dir, self.record(), key)?;
        if raw != self.raw || sig != self.sig {
            return Err(Authentication);
        }
        Ok(())
    }
    pub fn path(&self) -> String {
        match &self.target {
            Some(id) => format!("{id}/{}", self.name),
            None => self.name.clone(),
        }
    }
    fn record(&self) -> &'static str {
        if self.target.is_some() {
            "engine.json"
        } else {
            "source.json"
        }
    }
    pub fn records(&self) -> [(&'static str, &[u8]); 2] {
        let sig = if self.target.is_some() {
            "engine.json.sig"
        } else {
            "source.json.sig"
        };
        [(self.record(), &self.raw), (sig, &self.sig)]
    }
}

#[test]
fn signed_fetch_observations_survive_promotion_but_not_replacement() -> Result<(), Failure> {
    const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
    const VERSION: &str = "v1.2.3";
    const TARGET: &str = "macos-arm64-metal";
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let leaf = crate::gateway::secret().map_err(|_| Payload)?;
    let parent = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let stage = parent.mkdir("stage")?;
    let source = include_bytes!("source/source.json");
    let signature = include_bytes!("source/tar.sig");
    stage.put_new("source.json", source)?;
    stage.put_new("source.json.sig", include_bytes!("source/source.json.sig"))?;
    let target = stage.mkdir(TARGET)?;
    target.put_new("engine.json", include_bytes!("stage/tar.json"))?;
    target.put_new("engine.json.sig", signature)?;
    let review = || FetchSet::review(&stage, VERSION, KEY, false, Some(TARGET));
    let replace = |dir: &Directory, relative: &str, name: &str, bytes: &[u8]| {
        dir.put_new("replacement", bytes)?;
        let path = tmp.join(&leaf).join(relative);
        std::fs::rename(path.join("replacement"), path.join(name)).map_err(|_| Payload)
    };
    let initial = review()?;
    initial.verify_records(&stage, KEY)?;
    replace(&stage, "stage", "source.json", source)?;
    assert!(initial.verify_records(&stage, KEY).is_err());
    let second = review()?;
    assert!(initial.record_snapshot() != second.record_snapshot());
    replace(
        &target,
        "stage/macos-arm64-metal",
        "engine.json.sig",
        signature,
    )?;
    assert!(second.verify_records(&stage, KEY).is_err());
    let set = review()?;
    assert!(second.record_snapshot() != set.record_snapshot());
    assert!(set.audit(&stage, &parent, VERSION, KEY).is_err());
    stage.put_new("source.tar.gz", include_bytes!("source/source.tar.gz"))?;
    target.put_new(
        "llama-v1.2.3-bin-macos-arm64.tar.gz",
        include_bytes!("stage/tar.bin"),
    )?;
    set.verify_records(&stage, KEY)?;
    let audited = set.audit(&stage, &parent, VERSION, KEY)?;
    parent.promote("stage", stage.identity(), &parent, "published")?;
    let published = parent.child("published")?;
    set.verify_snapshot(&published, &audited)?;
    replace(&published, "published", "source.json", source)?;
    assert!(set.verify_snapshot(&published, &audited).is_err());
    assert!(set.audit(&published, &parent, VERSION, KEY)? != audited);
    std::fs::remove_dir_all(tmp.join(leaf)).map_err(|_| Payload)
}
