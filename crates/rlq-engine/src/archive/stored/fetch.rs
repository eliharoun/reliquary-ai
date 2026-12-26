//! Signed archive requirements before the first network request.
use super::*;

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

    /// Reopen every completed archive through the same signed, bounded
    /// parsers used by the offline installer. No extracted file is written.
    pub fn audit(
        &self,
        root: &Directory,
        parent: &Directory,
        version: &str,
        key: &str,
    ) -> Result<(), Failure> {
        root.require_local_write()?;
        let entries = root.entries()?;
        if entries.len() != self.archives.len() + 2 {
            return Err(Payload);
        }
        for item in &self.archives {
            let child;
            let dir = if let Some(id) = &item.target {
                child = root.child(id)?;
                child.require_local_write()?;
                if child.entries()?.len() != 3 {
                    return Err(Payload);
                }
                &child
            } else {
                root
            };
            for name in [item.record(), &format!("{}.sig", item.record()), &item.name] {
                dir.require_private_data(name)?;
            }
            let (raw, sig) = signed(dir, item.record(), key)?;
            if raw != item.raw || sig != item.sig {
                return Err(Authentication);
            }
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
            dir.verify()?;
        }
        if root.entries()? != entries {
            return Err(Payload);
        }
        root.verify()?;
        Ok(())
    }
}
impl Requirement {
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
