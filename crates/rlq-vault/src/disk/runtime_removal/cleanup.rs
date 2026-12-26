//! Authenticate the original selection independently of mutable staging and
//! journal records. A ticket identifies data and never supplies approval.
use super::*;
use crate::fsx::Object;
use base64::prelude::*;
use ed25519_dalek::{Signature, Signer};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    operation: Uuid,
    scope: String,
    root: (u64, u64),
    dirs: BTreeMap<String, (u64, u64)>,
    files: BTreeMap<String, (String, String)>,
}
fn hash(data: &impl serde::Serialize) -> Result<String> {
    Ok(records::digest(&serde_json::to_vec(data).map_err(|_| BAD)?))
}
fn id(d: &Directory) -> (u64, u64) {
    (d.identity().device, d.identity().inode)
}
fn scope(v: &Vault, version: &str, signer: &str) -> Result<String> {
    hash(&(
        v.id,
        v.descriptor_digest(),
        id(&v.root),
        id(&v.staging),
        version,
        signer,
    ))
}
fn statement(data: &str) -> Vec<u8> {
    [
        b"Reliquary-ai runtime removal v1\n".as_slice(),
        data.as_bytes(),
    ]
    .concat()
}

#[derive(Default, PartialEq)]
struct Remaining {
    dirs: BTreeMap<String, Object>,
    stamps: BTreeMap<String, Stamp>,
    files: BTreeMap<String, (u64, String)>,
}
impl Remaining {
    fn scan(&mut self, dir: &Directory, prefix: &str, depth: usize, ticket: &Ticket) -> Result<()> {
        ensure(depth < 64)?;
        dir.controlled()?;
        for (name, folder) in dir.entries()? {
            let path = format!("{prefix}{name}");
            ensure(path.len() <= 4096 && self.dirs.len() + self.files.len() < 131072)?;
            if folder {
                let child = dir.child(&name)?;
                ensure(ticket.dirs.get(&path) == Some(&id(&child)))?;
                self.dirs.insert(path.clone(), child.identity());
                self.scan(&child, &format!("{path}/"), depth + 1, ticket)?;
            } else {
                dir.require_private_data(&name)?;
                let file = dir.read(&name)?;
                let stamp = Stamp::read(&file)?;
                ensure(ticket.files.get(&path).map(|x| &x.0) == Some(&hash(&stamp)?))?;
                let digest = hex_digest(sha(file.try_clone()?)?);
                ensure(ticket.files.get(&path).map(|x| &x.1) == Some(&digest))?;
                ensure(Stamp::read(&file)? == stamp)?;
                self.files.insert(path.clone(), (stamp.len, digest));
                self.stamps.insert(path, stamp);
            }
        }
        dir.verify()
    }
}
impl RuntimeRemoval {
    pub fn ticket(
        &self,
        v: &Vault,
        operation: Uuid,
        signer: &str,
        key: &records::Identity,
    ) -> Result<String> {
        ensure(self.reviewed)?;
        self.root.checked_tree(&self.files)?;
        let mut dirs = BTreeMap::new();
        for path in self.files.keys() {
            let mut part = path.as_str();
            while let Some((prefix, _)) = part.rsplit_once('/') {
                if dirs.contains_key(prefix) {
                    break;
                }
                dirs.insert(prefix.to_owned(), id(&self.root.relative(prefix, false)?));
                part = prefix;
            }
        }
        let ticket = Ticket {
            operation,
            scope: scope(v, &self.version, signer)?,
            root: id(&self.root),
            dirs,
            files: self
                .files
                .iter()
                .map(|(path, stamp)| {
                    Ok((
                        path.clone(),
                        (hash(stamp)?, self.hashes.get(path).ok_or(BAD)?.clone()),
                    ))
                })
                .collect::<Result<_>>()?,
        };
        let data = serde_json::to_string(&ticket).map_err(|_| BAD)?;
        let sig = key.0.sign(&statement(&data));
        Ok(format!("{}.{data}", BASE64_STANDARD.encode(sig.to_bytes())))
    }
}

pub struct RuntimeCleanup {
    ticket: Ticket,
    staging: Object,
    version: String,
    remaining: Remaining,
    state: BTreeMap<String, Stamp>,
    root: Option<Directory>,
}
impl RuntimeCleanup {
    pub fn review(
        v: &Vault,
        version: &str,
        signer: &str,
        raw: &str,
        key: &records::Identity,
    ) -> Result<Option<Self>> {
        let (sig, data) = raw.split_once('.').ok_or(BAD)?;
        ensure(sig.len() == 88 && crate::paths::component(version))?;
        let signature = Signature::from_slice(&BASE64_STANDARD.decode(sig).map_err(|_| BAD)?)
            .map_err(|_| BAD)?;
        key.0
            .verifying_key()
            .verify_strict(&statement(data), &signature)
            .map_err(|_| BAD)?;
        let ticket: Ticket = serde_json::from_str(data).map_err(|_| BAD)?;
        ensure(ticket.scope == scope(v, version, signer)?)?;
        let installed = v.root.child("engines")?.child("llama.cpp")?;
        installed.controlled()?;
        v.staging.controlled()?;
        let root = maybe(
            v.staging
                .child(&format!("remove-engine-{}", ticket.operation)),
        )?;
        if let Some(original) = maybe(installed.child(version))? {
            ensure(root.is_none() && id(&original) == ticket.root)?;
            return Ok(None);
        }
        let mut remaining = Remaining::default();
        if let Some(dir) = &root {
            ensure(id(dir) == ticket.root)?;
            remaining.scan(dir, "", 0, &ticket)?;
        }
        Ok(Some(Self {
            ticket,
            staging: v.staging.identity(),
            version: version.into(),
            remaining,
            state: RuntimeRemoval::state(v)?,
            root,
        }))
    }
    pub fn operation(&self) -> Uuid {
        self.ticket.operation
    }
    pub fn absent(&self) -> bool {
        self.root.is_none()
    }
    pub fn retained(&self) -> bool {
        !self.state.is_empty()
    }
    pub fn anchor(&self, v: &Vault) -> Result<Directory> {
        self.root.as_ref().unwrap_or(&v.staging).copy_handle()
    }
    pub fn files(&self) -> &BTreeMap<String, (u64, String)> {
        &self.remaining.files
    }
    pub fn binding(&self) -> Result<String> {
        let dirs: Vec<_> = self.remaining.dirs.keys().collect();
        hash(&(
            &self.ticket,
            &self.state,
            &self.remaining.files,
            dirs,
            self.absent(),
        ))
    }
    pub fn apply(
        self,
        v: &Vault,
        tx: &Transaction<'_>,
        operation: Uuid,
        release: bool,
        retire: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        tx.verify()?;
        ensure(
            self.staging == v.staging.identity()
                && tx.staging_identity() == self.staging
                && (!self.retained() || release),
        )?;
        let verify = || {
            tx.verify()?;
            ensure(
                maybe(
                    v.root
                        .child("engines")?
                        .child("llama.cpp")?
                        .child(&self.version),
                )?
                .is_none(),
            )?;
            ensure(RuntimeRemoval::state(v)? == self.state)
        };
        let check_tree = || {
            verify()?;
            let mut remaining = Remaining::default();
            if let Some(root) = &self.root {
                root.verify()?;
                remaining.scan(root, "", 0, &self.ticket)?;
            } else {
                ensure(
                    maybe(
                        v.staging
                            .child(&format!("remove-engine-{}", self.operation())),
                    )?
                    .is_none(),
                )?;
            }
            ensure(remaining == self.remaining)?;
            verify()
        };
        check_tree()?;
        tx.record(operation, Phase::Intent, "engines_cleanup")?;
        verify()?;
        retire()?;
        check_tree()?;
        if let Some(root) = self.root {
            root.unlink_reviewed(&self.remaining.stamps, &self.remaining.dirs, |_| {
                tx.verify()
            })?;
        }
        tx.record(operation, Phase::Completed, "engines_cleanup")
    }
}
