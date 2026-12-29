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

impl FetchSet {
    pub fn review(
        input: &Directory,
        version: &str,
        key: &str,
        all: bool,
        only: Option<&str>,
    ) -> Result<Self, Failure> {
        let ids = set::selection(all, only)?;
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
        input.verify()?;
        Ok(Self { commit, archives })
    }

    /// Recheck the external signed instructions independently of the staged
    /// copies. A successful audit of those copies cannot detect a withdrawal.
    pub fn verify_records(&self, input: &Directory, key: &str) -> Result<(), Failure> {
        input.verify()?;
        for item in &self.archives {
            if let Some(id) = &item.target {
                item.verify_record(&input.child(id)?, key)?;
            } else {
                item.verify_record(input, key)?;
            }
        }
        input.verify()?;
        Ok(())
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
    ) -> Result<(), Failure> {
        let complete = self.completed(root, parent, version, key)?;
        if complete.len() != self.archives.len() {
            return Err(Payload);
        }
        Ok(())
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
