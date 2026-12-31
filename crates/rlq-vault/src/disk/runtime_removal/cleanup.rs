//! Authenticate the original selection independently of mutable staging and
//! journal records. A ticket identifies data and never supplies approval.
use super::*;
use crate::fsx::Object;
use base64::prelude::*;
use ed25519_dalek::{Signature, Signer};
mod kit;
#[cfg(test)]
mod restart;
pub use kit::KitRemoval;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
enum Origin {
    Model {
        group: Option<String>,
        leaf: String,
        parent: (u64, u64),
    },
    Retained {
        job: Uuid,
        parent: (u64, u64),
    },
}

// Only stored in the private profile. Omit the field on old selections so
// their signed checkpoint hashes remain byte-for-byte reproducible.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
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

// A crash can leave every signed entry in staging. Do not sign a new
// selection which the bounded recovery scan could never finish.
fn cleanup_capacity(dirs: usize, files: usize) -> Result<()> {
    ensure(dirs.checked_add(files).is_some_and(|n| n <= 131_072))
}

#[test]
fn cleanup_budget_includes_all_parents_and_records() -> Result<()> {
    let files = 65_536 + 9;
    cleanup_capacity(131_072 - files, files)?;
    assert_eq!(cleanup_capacity(131_073 - files, files), Err(BAD));
    assert_eq!(cleanup_capacity(usize::MAX, 1), Err(BAD));
    Ok(())
}

#[derive(Default, PartialEq)]
struct Remaining {
    dirs: BTreeMap<String, Object>,
    stamps: BTreeMap<String, Stamp>,
    files: BTreeMap<String, (u64, String)>,
}
impl Remaining {
    fn scan(&mut self, dir: &Directory, prefix: &str, depth: usize, ticket: &Ticket) -> Result<()> {
        ensure(depth <= crate::paths::PAYLOAD_DEPTH)?;
        dir.controlled()?;
        for (name, folder) in dir.entries()? {
            let path = format!("{prefix}{name}");
            ensure(path.len() <= 4096)?;
            cleanup_capacity(self.dirs.len(), self.files.len().checked_add(1).ok_or(BAD)?)?;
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
        self.state.verify_dependencies(v)?;
        Ticket::capture(
            &self.root,
            &self.files,
            operation,
            scope(v, &self.version, signer)?,
            key,
            |path| self.hashes.get(path).cloned().ok_or(BAD),
        )
    }
}
impl Ticket {
    fn capture(
        root: &Directory,
        files: &BTreeMap<String, Stamp>,
        operation: Uuid,
        scope: String,
        key: &records::Identity,
        digest: impl Fn(&str) -> Result<String>,
    ) -> Result<String> {
        Self::capture_with_origin(root, files, operation, scope, key, None, digest)
    }
    fn capture_with_origin(
        root: &Directory,
        files: &BTreeMap<String, Stamp>,
        operation: Uuid,
        scope: String,
        key: &records::Identity,
        origin: impl Into<Option<Origin>>,
        digest: impl Fn(&str) -> Result<String>,
    ) -> Result<String> {
        cleanup_capacity(0, files.len())?;
        root.checked_tree(files)?;
        let mut dirs = BTreeMap::new();
        for path in files.keys() {
            let mut part = path.as_str();
            while let Some((prefix, _)) = part.rsplit_once('/') {
                if dirs.contains_key(prefix) {
                    break;
                }
                cleanup_capacity(dirs.len().checked_add(1).ok_or(BAD)?, files.len())?;
                dirs.insert(prefix.to_owned(), id(&root.relative(prefix, false)?));
                part = prefix;
            }
        }
        let ticket = Ticket {
            origin: origin.into(),
            operation,
            scope,
            root: id(root),
            dirs,
            files: files
                .iter()
                .map(|(path, stamp)| Ok((path.clone(), (hash(stamp)?, digest(path)?))))
                .collect::<Result<_>>()?,
        };
        ticket.sign(key)
    }
    fn sign(&self, key: &records::Identity) -> Result<String> {
        let data = serde_json::to_string(self).map_err(|_| BAD)?;
        let sig = key.0.sign(&statement(&data));
        Ok(format!("{}.{data}", BASE64_STANDARD.encode(sig.to_bytes())))
    }
}

pub struct RuntimeCleanup {
    ticket: Ticket,
    staging: Object,
    installed: Directory,
    version: String,
    remaining: Remaining,
    state: Retention,
    root: Option<Directory>,
}
impl RuntimeCleanup {
    pub fn review(
        v: &Vault,
        local: &Directory,
        version: &str,
        signer: &str,
        raw: &str,
        key: &records::Identity,
    ) -> Result<Option<Self>> {
        ensure(crate::paths::component(version))?;
        let ticket = Ticket::verify(raw, key)?;
        ensure(ticket.origin.is_none() && ticket.scope == scope(v, version, signer)?)?;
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
            installed,
            version: version.into(),
            remaining,
            state: Retention::capture(v, local, version)?,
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
        self.state.retained
    }
    pub fn dependent_kits(&self, v: &Vault) -> Result<Vec<String>> {
        self.state.verify_dependencies(v)?;
        Ok(self.state.dependent_kits())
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
            id(&self.installed),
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
                && v.root.child("engines")?.child("llama.cpp")?.identity()
                    == self.installed.identity()
                && (!self.retained() || release),
        )?;
        let staged = format!("remove-engine-{}", self.operation());
        let verify = || {
            tx.verify()?;
            self.installed.controlled()?;
            v.staging.controlled()?;
            ensure(maybe(self.installed.child(&self.version))?.is_none())?;
            if let Some(root) = &self.root {
                root.verify()?;
            } else {
                // A missing stage permits retirement only, never a new move or unlink.
                ensure(maybe(v.staging.child(&staged))?.is_none())?;
            }
            self.state.verify(v)
        };
        let check_tree = || {
            verify()?;
            let mut remaining = Remaining::default();
            if let Some(root) = &self.root {
                remaining.scan(root, "", 0, &self.ticket)?;
            }
            ensure(remaining == self.remaining)?;
            verify()
        };
        // A signed selection can be visible in staging before either parent
        // flush returned. Restore both barriers before retiring the receipt.
        if let Some(root) = &self.root {
            self.installed.recover_promotion(
                &self.version,
                root.identity(),
                &v.staging,
                &staged,
                verify,
            )?;
        }
        check_tree()?;
        tx.record(operation, Phase::Intent, "engines_cleanup")?;
        verify()?;
        retire()?;
        check_tree()?;
        if let Some(root) = self.root {
            root.unlink_reviewed(&self.remaining.stamps, &self.remaining.dirs, |_| {
                tx.verify()?;
                self.state.verify_dependencies(v)
            })?;
        }
        self.state.verify_dependencies(v)?;
        tx.record(operation, Phase::Completed, "engines_cleanup")
    }
}

#[test]
fn engine_restart_binds_both_parents_before_retirement() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let local = base.mkdir("host")?;
    let key = local.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let engines = v.root.mkdir("engines")?;
    let installed = engines.mkdir("llama.cpp")?;
    let version = "v1.2.3";
    let dir = installed.mkdir(version)?;
    dir.put_new("source.tar.gz", b"fixture")?;
    let mut removal = RuntimeRemoval::capture(&v, &local, version)?;
    removal.selection(&dir, &BTreeSet::from(["source.tar.gz".to_string()]))?;
    let tx = v.writer(Uuid::now_v7())?;
    let op = Uuid::now_v7();
    let raw = removal.ticket(&v, op, "signer", &key)?;
    let inspect = || RuntimeCleanup::review(&v, &local, version, "signer", &raw, &key)?.ok_or(BAD);
    let stage = format!("remove-engine-{op}");
    let root = tmp.join(&fixture).join("vault");
    let parent = root.join("engines/llama.cpp");
    let detached = root.join("engines/old");
    // Simulate interruption directly after rename, without either parent sync.
    std::fs::rename(
        parent.join(version),
        root.join(".reliquary/staging").join(&stage),
    )?;
    let reviewed = inspect()?;
    let binding = reviewed.binding()?;
    std::fs::rename(&parent, &detached)?;
    engines.mkdir("llama.cpp")?;
    assert_ne!(binding, inspect()?.binding()?);
    let refused = |review: RuntimeCleanup| {
        let mut retired = false;
        assert!(
            review
                .apply(&v, &tx, Uuid::now_v7(), true, || {
                    retired = true;
                    Ok(())
                })
                .is_err()
        );
        assert!(!retired);
    };
    refused(reviewed);
    std::fs::remove_dir(&parent)?;
    std::fs::rename(&detached, &parent)?;
    let reviewed = inspect()?;
    installed.mkdir(version)?;
    refused(reviewed);
    std::fs::remove_dir(parent.join(version))?;
    assert_eq!(v.staging.child(&stage)?.identity(), dir.identity());
    inspect()?.apply(&v, &tx, Uuid::now_v7(), true, || Ok(()))?;
    let absent = inspect()?;
    assert!(absent.absent());
    let replacement = v.staging.mkdir(&stage)?;
    refused(absent);
    replacement.verify()?;
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}

impl Ticket {
    fn verify(raw: &str, key: &records::Identity) -> Result<Self> {
        let (sig, data) = raw.split_once('.').ok_or(BAD)?;
        ensure(sig.len() == 88)?;
        let signature = Signature::from_slice(&BASE64_STANDARD.decode(sig).map_err(|_| BAD)?)
            .map_err(|_| BAD)?;
        key.0
            .verifying_key()
            .verify_strict(&statement(data), &signature)
            .map_err(|_| BAD)?;
        let ticket: Ticket = serde_json::from_str(data).map_err(|_| BAD)?;
        Ok(ticket)
    }
}

// Domain separation from runtime tickets is inside the signed scope.
// Neither the local catalogue nor the journal supplies filesystem paths.
fn model_scope(v: &Vault, model: Uuid, approval: &str) -> Result<String> {
    hash(&(
        "model-disposal-v1",
        v.id,
        v.descriptor_digest(),
        id(&v.root),
        id(&v.staging),
        model,
        approval,
    ))
}
fn model_parent(v: &Vault, group: Option<&str>) -> Result<Directory> {
    let parent = match group {
        Some(group) => v.models.child(group)?,
        None => v.trash.copy_handle()?,
    };
    parent.controlled()?;
    Ok(parent)
}

fn model_source<'a>(v: &Vault, ticket: &'a Ticket) -> Result<Option<(Directory, &'a str)>> {
    let Some(origin) = &ticket.origin else {
        return Ok(None);
    };
    let Origin::Model {
        group,
        leaf,
        parent,
    } = origin
    else {
        return Err(BAD);
    };
    let dir = model_parent(v, group.as_deref())?;
    ensure(id(&dir) == *parent && crate::paths::component(leaf))?;
    ensure(maybe(dir.child(leaf))?.is_none())?;
    dir.verify()?;
    Ok(Some((dir, leaf)))
}

impl Disposal {
    pub fn ticket(
        &self,
        v: &Vault,
        operation: Uuid,
        approval: &str,
        key: &records::Identity,
    ) -> Result<String> {
        ensure(self.check.pin.vault == v.id)?;
        let parent = model_parent(v, self.group.as_deref())?;
        let verify = || {
            self.dir.verify()?;
            ensure(parent.child(&self.leaf)?.identity() == self.dir.identity())
        };
        verify()?;
        let ticket = Ticket::capture_with_origin(
            &self.dir,
            &self.files,
            operation,
            model_scope(v, self.check.pin.model, approval)?,
            key,
            Origin::Model {
                group: self.group.clone(),
                leaf: self.leaf.clone(),
                parent: id(&parent),
            },
            |path| {
                let file = self.dir.read_path(path)?;
                let stamp = self.files.get(path).ok_or(BAD)?;
                ensure(Stamp::read(&file)? == *stamp)?;
                let result = hex_digest(sha(file.try_clone()?)?);
                ensure(Stamp::read(&file)? == *stamp)?;
                Ok(result)
            },
        )?;
        verify()?;
        Ok(ticket)
    }
}
pub struct ModelCleanup {
    ticket: Ticket,
    root: Option<Directory>,
    leaf: String,
    remaining: Remaining,
    staging: Object,
}
impl ModelCleanup {
    pub fn review(
        v: &Vault,
        model: Uuid,
        approval: &str,
        raw: &str,
        key: &records::Identity,
    ) -> Result<Self> {
        let ticket = Ticket::verify(raw, key)?;
        ensure(ticket.scope == model_scope(v, model, approval)?)?;
        model_source(v, &ticket)?;
        v.staging.controlled()?;
        let leaf = format!("delete-{}-{model}", ticket.operation);
        let root = maybe(v.staging.child(&leaf))?;
        let mut remaining = Remaining::default();
        if let Some(dir) = &root {
            ensure(id(dir) == ticket.root)?;
            remaining.scan(dir, "", 0, &ticket)?;
        }
        v.unchanged()?;
        Ok(Self {
            ticket,
            root,
            leaf,
            remaining,
            staging: v.staging.identity(),
        })
    }
    pub fn operation(&self) -> Uuid {
        self.ticket.operation
    }
    pub fn absent(&self) -> bool {
        self.root.is_none()
    }
    pub fn files(&self) -> &BTreeMap<String, (u64, String)> {
        &self.remaining.files
    }
    pub fn binding(&self) -> Result<String> {
        hash(&(
            &self.ticket,
            self.absent(),
            &self.remaining.files,
            self.remaining.dirs.keys().collect::<Vec<_>>(),
        ))
    }
    pub fn apply(
        self,
        v: &Vault,
        tx: &Transaction<'_>,
        operation: Uuid,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        tx.verify()?;
        ensure(tx.staging_identity() == self.staging && v.staging.identity() == self.staging)?;
        let source = model_source(v, &self.ticket)?;
        let Some(root) = self.root else {
            // Only the host record can be retired. Never fall through to unlink,
            // even if a directory appears after this preview.
            v.staging.controlled()?;
            ensure(maybe(v.staging.child(&self.leaf))?.is_none())?;
            authorize()?;
            tx.verify()?;
            model_source(v, &self.ticket)?;
            return ensure(maybe(v.staging.child(&self.leaf))?.is_none());
        };
        let verify = || {
            tx.verify()?;
            root.verify()?;
            if let Some((parent, name)) = &source {
                parent.check_promoted(name, root.identity(), &v.staging, &self.leaf)?;
            }
            Ok(())
        };
        match &source {
            Some((parent, name)) => {
                parent.recover_promotion(name, root.identity(), &v.staging, &self.leaf, || {
                    tx.verify()?;
                    root.verify()
                })?
            }
            None => v.recover_legacy_disposal(&self.leaf, &root, || tx.verify())?,
        }
        let mut remaining = Remaining::default();
        verify()?;
        remaining.scan(&root, "", 0, &self.ticket)?;
        ensure(remaining == self.remaining)?;
        verify()?;
        tx.record(operation, Phase::Intent, "delete_cleanup")?;
        verify()?;
        authorize()?;
        verify()?;
        root.unlink_reviewed(&remaining.stamps, &remaining.dirs, |_| verify())?;
        tx.record(operation, Phase::Completed, "delete_cleanup")
    }
}

#[test]
fn staged_disposal_authenticates_source_before_and_after_consent() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let fixture = Uuid::now_v7().to_string();
    let base = Directory::absolute(&tmp)?.mkdir(&fixture)?;
    let key = base.mkdir("host")?.identity_key(true)?;
    let v = Vault::create(&base, "vault", "Test", &key, b"test")?;
    let tx = v.writer(Uuid::now_v7())?;
    let group = v.models.mkdir("group")?;
    for (parent, name) in [(&group, Some("group")), (&v.trash, None)] {
        let model = Uuid::now_v7();
        let operation = Uuid::now_v7();
        let leaf = model.to_string();
        let staged = format!("delete-{operation}-{model}");
        let original = parent.mkdir(&leaf)?;
        original.put_new("data", b"fixture")?;
        let files = BTreeMap::from([("data".to_string(), Stamp::read(&original.read("data")?)?)]);
        let raw = Ticket::capture_with_origin(
            &original,
            &files,
            operation,
            model_scope(&v, model, "approval")?,
            &key,
            Origin::Model {
                group: name.map(String::from),
                leaf: leaf.clone(),
                parent: id(parent),
            },
            |_| Ok(records::digest(b"fixture")),
        )?;
        let review = |ticket: &str| ModelCleanup::review(&v, model, "approval", ticket, &key);
        assert!(review(&raw).is_err());
        parent.promote(&leaf, original.identity(), &v.staging, &staged)?;
        let mut invalid = Ticket::verify(&raw, &key)?;
        invalid.origin = None;
        let legacy = invalid.sign(&key)?;
        assert!(!legacy.contains("\"origin\""));
        let mut requested = false;
        assert!(
            review(&legacy)?
                .apply(&v, &tx, Uuid::now_v7(), || {
                    requested = true;
                    Err(BAD)
                })
                .is_err()
        );
        assert!(requested);
        invalid.origin = Some(Origin::Retained {
            job: operation,
            parent: id(parent),
        });
        assert!(review(&invalid.sign(&key)?).is_err());
        invalid.origin = Some(Origin::Model {
            group: name.map(String::from),
            leaf: leaf.clone(),
            parent: id(&v.staging),
        });
        assert!(review(&invalid.sign(&key)?).is_err());
        let late = review(&raw)?;
        assert!(
            late.apply(&v, &tx, Uuid::now_v7(), || {
                parent.mkdir(&leaf)?;
                Ok(())
            })
            .is_err()
        );
        let moved = v.staging.child(&staged)?;
        assert_eq!(
            limited(&moved, "data", 64)?.as_deref(),
            Some(b"fixture".as_slice())
        );
        assert!(review(&raw).is_err());
        parent
            .child(&leaf)?
            .unlink_reviewed(&BTreeMap::new(), &BTreeMap::new(), |_| Ok(()))?;
        review(&raw)?.apply(&v, &tx, Uuid::now_v7(), || Ok(()))?;
        assert!(review(&raw)?.absent());
    }
    drop(tx);
    std::fs::remove_dir_all(tmp.join(fixture))?;
    Ok(())
}

impl Vault {
    fn recover_legacy_disposal(
        &self,
        name: &str,
        root: &Directory,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.staging
            .recover_legacy(name, root, &self.models, Some(&self.trash), authorize)
    }
}

// The signed selection is written before moving unfinished streams. An
// unbound UUID, even one containing the right file names, is never eligible.
pub struct RetainedRepair {
    work: Option<Directory>,
    ticket: Ticket,
    root: Option<Directory>,
    checkpoint: Option<(Uuid, Phase, Stamp)>,
    remaining: Remaining,
}

fn retained_scope(v: &Vault, local: &Directory, job: Uuid) -> Result<String> {
    hash(&(
        "retained-repair-v1",
        v.id,
        v.descriptor_digest(),
        id(&v.root),
        id(&v.staging),
        id(local),
        job,
    ))
}

impl RetainedRepair {
    pub(in crate::disk) fn register(
        tx: &Transaction<'_>,
        local: &Directory,
        work_job: Uuid,
        work: &Directory,
        root: &Directory,
        files: &BTreeMap<String, Stamp>,
    ) -> Result<Uuid> {
        tx.verify()?;
        let v = tx.vault();
        let key = local.identity_key(false)?;
        ensure(key.public_key() == v.public_key)?;
        let job = Uuid::now_v7();
        ensure(work_job != job && records::id(&work_job.to_string()).is_ok())?;
        work.controlled()?;
        ensure(
            id(&v.staging.child(&work_job.to_string())?) == id(work)
                && id(&work.child("repair")?) == id(root),
        )?;
        let raw = Ticket::capture_with_origin(
            root,
            files,
            job,
            retained_scope(v, local, job)?,
            &key,
            Origin::Retained {
                job: work_job,
                parent: id(work),
            },
            |name| {
                ensure(matches!(
                    name,
                    "index.bin" | "index.copy.bin" | "recovery.bin"
                ))?;
                tx.verify()?;
                let file = root.read(name)?;
                let stamp = files.get(name).ok_or(BAD)?;
                ensure(Stamp::read(&file)? == *stamp)?;
                let digest = hex_digest(sha(file.try_clone()?)?);
                ensure(Stamp::read(&file)? == *stamp)?;
                Ok(digest)
            },
        )?;
        ensure(raw.len() <= 4096)?;
        root.checked_data_tree(files)?;
        local.put_new_guarded(&format!("retained-{job}.receipt"), raw.as_bytes(), || {
            tx.verify()
        })?;
        Ok(job)
    }

    fn ticket(v: &Vault, local: &Directory, job: Uuid) -> Result<Ticket> {
        let key = local.identity_key(false)?;
        ensure(key.public_key() == v.public_key)?;
        let name = format!("retained-{job}.receipt");
        local.require_private_data(&name)?;
        let raw = limited(local, &name, 4096)?.ok_or(BAD)?;
        let ticket = Ticket::verify(std::str::from_utf8(&raw).map_err(|_| BAD)?, &key)?;
        ensure(
            ticket.operation == job
                && ticket.scope == retained_scope(v, local, job)?
                && ticket.dirs.is_empty()
                && !ticket.files.is_empty()
                && ticket
                    .files
                    .keys()
                    .all(|n| matches!(n.as_str(), "index.bin" | "index.copy.bin" | "recovery.bin")),
        )?;
        Ok(ticket)
    }

    // This private checkpoint is only issued after all reviewed files are
    // gone. It cannot supply paths, select files or confer approval.
    fn empty_checkpoint(local: &Directory, ticket: &Ticket, operation: Uuid) -> Result<Ticket> {
        Ok(Ticket {
            origin: None,
            operation,
            scope: hash(&("discard-empty-v1", local.local_id(false)?, ticket))?,
            root: ticket.root,
            dirs: BTreeMap::new(),
            files: BTreeMap::new(),
        })
    }

    fn checkpoint(
        v: &Vault,
        local: &Directory,
        ticket: &Ticket,
    ) -> Result<Option<(Uuid, Phase, Stamp)>> {
        let name = format!("discard-{}-{}.pending", v.id, ticket.operation);
        let Some(file) = maybe(local.read(&name))? else {
            return Ok(None);
        };
        local.require_private_data(&name)?;
        let stamp = Stamp::read(&file)?;
        let raw = crate::proof::read_bounded(&file, stamp, 4096)?;
        let key = local.identity_key(false)?;
        ensure(key.public_key() == v.public_key)?;
        let saved = Ticket::verify(std::str::from_utf8(&raw).map_err(|_| BAD)?, &key)?;
        let op = saved.operation;
        ensure(
            records::id(&op.to_string()).is_ok()
                && hash(&saved)? == hash(&Self::empty_checkpoint(local, ticket, op)?)?,
        )?;
        let phase = v
            .discard_phase(local.local_id(false)?, op, ticket.operation)?
            .ok_or(BAD)?;
        ensure(Stamp::read(&local.read(&name)?)? == stamp)?;
        Ok(Some((op, phase, stamp)))
    }

    fn source(v: &Vault, ticket: &Ticket) -> Result<Option<Directory>> {
        match &ticket.origin {
            None => Ok(None),
            Some(Origin::Model { .. }) => Err(BAD),
            Some(Origin::Retained { job, parent }) => {
                ensure(*job != ticket.operation && records::id(&job.to_string()).is_ok())?;
                let work = maybe(v.staging.child(&job.to_string()))?;
                if let Some(dir) = &work {
                    dir.controlled()?;
                    ensure(id(dir) == *parent)?;
                    // An encoder may already have created a fresh repair
                    // directory. Only the retained identity is forbidden here.
                    ensure(maybe(dir.child("repair"))?.as_ref().map(id) != Some(ticket.root))?;
                }
                Ok(work)
            }
        }
    }

    pub fn review(v: &Vault, local: &Directory, job: Uuid) -> Result<Self> {
        v.unchanged()?;
        v.staging.controlled()?;
        let ticket = Self::ticket(v, local, job)?;
        let work = Self::source(v, &ticket)?;
        let checkpoint = Self::checkpoint(v, local, &ticket)?;
        let root = maybe(v.staging.child(&job.to_string()))?;
        let mut remaining = Remaining::default();
        if let Some(dir) = &root {
            ensure(id(dir) == ticket.root)?;
            if let Some((_, phase, _)) = checkpoint {
                ensure(phase == Phase::Intent && dir.entries()?.is_empty())?;
            }
            remaining.scan(dir, "", 0, &ticket)?;
            if !remaining.stamps.is_empty() {
                ensure(checkpoint.is_none())?;
                dir.checked_data_tree(&remaining.stamps)?;
            }
        } else {
            ensure(checkpoint.is_some())?;
        }
        v.unchanged()?;
        Ok(Self {
            work,
            ticket,
            root,
            checkpoint,
            remaining,
        })
    }
    pub fn files(&self) -> &BTreeMap<String, (u64, String)> {
        &self.remaining.files
    }
    pub fn binding(&self) -> Result<String> {
        hash(&(
            &self.ticket,
            self.work.as_ref().map(id),
            self.files(),
            self.root.is_some(),
            self.checkpoint,
        ))
    }

    pub fn apply(self, tx: &Transaction<'_>, local: &Directory, operation: Uuid) -> Result<()> {
        tx.verify()?;
        let v = tx.vault();
        let job = self.ticket.operation;
        let name = format!("discard-{}-{job}.pending", v.id);
        let fresh = Self::review(v, local, job)?;
        ensure(fresh.binding()? == self.binding()? && fresh.remaining == self.remaining)?;
        let signed = hash(&self.ticket)?;
        let verify = || {
            tx.verify()?;
            ensure(hash(&Self::ticket(v, local, job)?)? == signed)?;
            if let Some(work) = &self.work {
                work.verify()?;
            }
            ensure(Self::source(v, &self.ticket)?.as_ref().map(id) == self.work.as_ref().map(id))
        };
        let confirm = || {
            verify()?;
            ensure(
                maybe(v.staging.child(&job.to_string()))?.as_ref().map(id)
                    == self.root.as_ref().map(id),
            )
        };
        match (&self.ticket.origin, &self.root) {
            (None, Some(root)) => {
                v.staging
                    .recover_legacy(&job.to_string(), root, &v.staging, None, confirm)?
            }
            _ => v.staging.recover_retained(self.work.as_ref(), confirm)?,
        }
        if let Some(root) = &self.root {
            if self.remaining.stamps.is_empty() {
                root.controlled()?;
                ensure(root.entries()?.is_empty())?;
            } else {
                root.checked_data_tree(&self.remaining.stamps)?;
            }
        }
        verify()?;
        let op = if let Some((op, phase, _)) = self.checkpoint {
            if phase == Phase::Intent {
                v.journal.require_replay_space(1)?;
            }
            op
        } else {
            v.journal.require_replay_space(2)?;
            ensure(
                v.discard_phase(local.local_id(false)?, operation, job)?
                    .is_none(),
            )?;
            tx.retained_event(operation, Phase::Intent, job, false)?;
            operation
        };
        if let Some(root) = &self.root {
            root.unlink_reviewed(&self.remaining.stamps, &self.remaining.dirs, |path| {
                verify()?;
                root.verify()?;
                if path.is_none() {
                    ensure(root.entries()?.is_empty())?;
                    if self.checkpoint.is_none() {
                        let key = local.identity_key(false)?;
                        ensure(key.public_key() == v.public_key)?;
                        let raw = Self::empty_checkpoint(local, &self.ticket, op)?.sign(&key)?;
                        local.put_new_guarded(&name, raw.as_bytes(), verify)?;
                    }
                    let checkpoint = Self::checkpoint(v, local, &self.ticket)?.ok_or(BAD)?;
                    ensure(
                        checkpoint.0 == op
                            && checkpoint.1 == Phase::Intent
                            && self.checkpoint.is_none_or(|old| old == checkpoint),
                    )?;
                    #[cfg(test)]
                    publish::crash("discard", "empty");
                }
                verify()
            })?;
            #[cfg(test)]
            publish::crash("discard", "absent");
        }
        let absent = || {
            verify()?;
            ensure(maybe(v.staging.child(&job.to_string()))?.is_none())
        };
        absent()?;
        let (saved, phase, stamp) = Self::checkpoint(v, local, &self.ticket)?.ok_or(BAD)?;
        ensure(
            saved == op
                && self
                    .checkpoint
                    .is_none_or(|old| old == (saved, phase, stamp)),
        )?;
        if phase == Phase::Intent {
            absent()?;
            tx.retained_event(op, Phase::Completed, job, self.root.is_none())?;
            #[cfg(test)]
            publish::crash("discard", "logged");
        }
        local.finish_discard(&name, stamp, || {
            absent()?;
            ensure(v.discard_phase(local.local_id(false)?, op, job)? == Some(Phase::Completed))
        })
    }
}
