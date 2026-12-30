//! A signed private selection identifies the remnants of one installed kit.
//! It never authorizes a later cleanup or supplies arbitrary paths.
use super::*;
use crate::kit::Media;
use std::cell::Cell;

pub struct KitRemoval {
    kit: String,
    signer: String,
    owner: String,
    scope: String,
    root: Option<Directory>,
    remaining: Remaining,
    staged: Option<Uuid>,
    issued: Cell<Option<Uuid>>,
}

fn kit_scope(v: &Vault, kit: &str, signer: &str) -> Result<String> {
    v.unchanged()?;
    v.recovery.controlled()?;
    v.staging.controlled()?;
    hash(&(
        "kit-removal-v1",
        v.id,
        v.descriptor_digest(),
        id(&v.root),
        id(&v.recovery),
        id(&v.staging),
        kit,
        signer,
    ))
}

fn stage(op: Uuid) -> String {
    format!("remove-kit-{op}")
}

fn check(root: &Directory, remaining: &Remaining) -> Result<()> {
    root.controlled()?;
    if remaining.stamps.is_empty() {
        ensure(root.entries()?.is_empty())
    } else {
        root.checked_data_tree(&remaining.stamps)
    }
}

impl KitRemoval {
    pub fn review(
        v: &Vault,
        kit: &str,
        key: &str,
        pending: Option<&str>,
        identity: &records::Identity,
    ) -> Result<Self> {
        ensure(records::hex(kit, 64))?;
        let signer = records::digest(records::public(key).map_err(|_| BAD)?.as_bytes());
        let scope = kit_scope(v, kit, &signer)?;
        let leaf = format!("kit-{kit}");
        let mut selected = Self {
            kit: kit.into(),
            signer,
            owner: identity.public_key(),
            scope,
            root: None,
            remaining: Remaining::default(),
            staged: None,
            issued: Cell::new(None),
        };
        let mut original = None;
        if let Some(raw) = pending {
            let ticket = Ticket::verify(raw, identity)?;
            ensure(ticket.origin.is_none() && ticket.scope == selected.scope)?;
            let staged = maybe(v.staging.child(&stage(ticket.operation)))?;
            if let Some(installed) = maybe(v.recovery.child(&leaf))? {
                // Interrupted after saving the ticket but before the rename.
                // Only the original complete selection can be reviewed anew.
                ensure(staged.is_none() && id(&installed) == ticket.root)?;
                original = Some(ticket);
            } else {
                if let Some(dir) = &staged {
                    ensure(id(dir) == ticket.root)?;
                    selected.remaining.scan(dir, "", 0, &ticket)?;
                    check(dir, &selected.remaining)?;
                }
                selected.staged = Some(ticket.operation);
                selected.root = staged;
                selected.verify_location(v)?;
                return Ok(selected);
            }
        }
        let media = Media::verify_installed(&v.recovery, kit, key)?;
        let (dir, files) = media.into_removal();
        if let Some(ticket) = &original {
            ensure(ticket.root == id(&dir) && ticket.files.len() == files.len())?;
            ensure(maybe(v.staging.child(&stage(ticket.operation)))?.is_none())?;
        }
        for (name, stamp, sha256) in files {
            if let Some(ticket) = &original {
                let (expected, digest) = ticket.files.get(name).ok_or(BAD)?;
                ensure(*expected == hash(&stamp)? && *digest == sha256)?;
            }
            selected
                .remaining
                .files
                .insert(name.into(), (stamp.len, sha256));
            selected.remaining.stamps.insert(name.into(), stamp);
        }
        selected.root = Some(dir);
        selected.verify_location(v)?;
        Ok(selected)
    }

    pub fn files(&self) -> &BTreeMap<String, (u64, String)> {
        &self.remaining.files
    }

    pub fn staged(&self) -> Option<Uuid> {
        self.staged
    }

    pub fn binding(&self) -> Result<String> {
        hash(&(
            &self.scope,
            &self.owner,
            self.staged,
            self.root.as_ref().map(id),
            &self.remaining.stamps,
            &self.remaining.files,
        ))
    }

    fn verify_location(&self, v: &Vault) -> Result<()> {
        ensure(self.scope == kit_scope(v, &self.kit, &self.signer)?)?;
        let installed = maybe(v.recovery.child(&format!("kit-{}", self.kit)))?;
        let named = if let Some(operation) = self.staged {
            ensure(installed.is_none())?;
            maybe(v.staging.child(&stage(operation)))?
        } else {
            installed
        };
        ensure(named.as_ref().map(id) == self.root.as_ref().map(id))?;
        if let Some(root) = &self.root {
            check(root, &self.remaining)?;
        }
        Ok(())
    }

    pub fn ticket(&self, v: &Vault, operation: Uuid, key: &records::Identity) -> Result<String> {
        records::id(&operation.to_string()).map_err(|_| BAD)?;
        ensure(self.staged.is_none() && self.owner == key.public_key())?;
        ensure(
            self.issued.get().is_none() && maybe(v.staging.child(&stage(operation)))?.is_none(),
        )?;
        self.verify_location(v)?;
        let ticket = Ticket::capture(
            self.root.as_ref().ok_or(BAD)?,
            &self.remaining.stamps,
            operation,
            self.scope.clone(),
            key,
            |path| {
                self.files()
                    .get(path)
                    .map(|(_, digest)| digest.clone())
                    .ok_or(BAD)
            },
        )?;
        self.issued.set(Some(operation));
        Ok(ticket)
    }

    /// The caller must persist the signed ticket under the profile lock before
    /// starting. A fresh approval may only unlink the reviewed remainder.
    pub fn apply(self, v: &Vault, tx: &Transaction<'_>, operation: Uuid) -> Result<()> {
        self.apply_as(v, tx, operation, "cli")
    }

    pub fn apply_as(
        self,
        v: &Vault,
        tx: &Transaction<'_>,
        operation: Uuid,
        caller: &str,
    ) -> Result<()> {
        records::id(&operation.to_string()).map_err(|_| BAD)?;
        let original = self.staged.unwrap_or(operation);
        let leaf = format!("kit-{}", self.kit);
        let name = stage(original);
        let verify = || {
            tx.verify()?;
            ensure(
                tx.vault().root.identity() == v.root.identity()
                    && tx.staging_identity() == v.staging.identity()
                    && kit_scope(v, &self.kit, &self.signer)? == self.scope,
            )
        };
        let retired = || {
            verify()?;
            ensure(maybe(v.recovery.child(&leaf))?.is_none())
        };
        verify()?;
        self.verify_location(v)?;
        let action = if self.staged.is_some() {
            tx.record_as(operation, Phase::Intent, "kit_cleanup", caller)?;
            retired()?;
            self.verify_location(v)?;
            // A visible retirement may have stopped before either parent
            // was synced. Recheck the approved remainder across both syncs
            // before unlinking even an empty stage.
            if let Some(root) = &self.root {
                v.recovery
                    .recover_promotion(&leaf, root.identity(), &v.staging, &name, || {
                        retired()?;
                        check(root, &self.remaining)
                    })?;
            }
            "kit_cleanup"
        } else {
            ensure(self.issued.get() == Some(operation))?;
            let root = self.root.as_ref().ok_or(BAD)?;
            tx.record_as(operation, Phase::Intent, "kit_remove", caller)?;
            v.recovery
                .promote_guarded(&leaf, root.identity(), &v.staging, &name, || {
                    verify()?;
                    self.verify_location(v)
                })?;
            retired()?;
            let moved = v.staging.child(&name)?;
            ensure(moved.identity() == root.identity())?;
            check(&moved, &self.remaining)?;
            tx.record_as(operation, Phase::Promoted, "kit_remove", caller)?;
            "kit_remove"
        };
        retired()?;
        let moved = maybe(v.staging.child(&name))?;
        ensure(moved.as_ref().map(id) == self.root.as_ref().map(id))?;
        if let Some(dir) = moved {
            check(&dir, &self.remaining)?;
            // The three members are flat and fsx unlinks in key order.
            // Recheck the entire expected suffix after each authority check.
            dir.unlink_reviewed(&self.remaining.stamps, &self.remaining.dirs, |next| {
                retired()?;
                dir.controlled()?;
                let Some(name) = next else {
                    return ensure(dir.entries()?.is_empty());
                };
                let suffix = self
                    .remaining
                    .stamps
                    .range(name.to_owned()..)
                    .map(|(key, stamp)| (key.clone(), *stamp))
                    .collect();
                dir.checked_data_tree(&suffix)
            })?;
        }
        retired()?;
        ensure(maybe(v.staging.child(&name))?.is_none())?;
        tx.record_as(operation, Phase::Completed, action, caller)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(
        run: impl FnOnce(&Vault, &records::Identity, &str, &str) -> Result<()>,
    ) -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = Uuid::now_v7().to_string();
        let base = Directory::absolute(&tmp)?.mkdir(&name)?;
        let owner = base.mkdir("private")?.identity_key(true)?;
        let v = Vault::create(&base, "vault", "Offline", &owner, b"test")?;
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../tests/contracts/kit-v1.json"
        ))
        .map_err(|_| BAD)?;
        let field = |field: &str| {
            fixture
                .get(field)
                .and_then(|value| value.as_str())
                .ok_or(BAD)
        };
        let kit = field("id")?;
        let folder = v.recovery.mkdir(&format!("kit-{kit}"))?;
        for file in ["kit.json", "kit.sig"] {
            folder.put_new(file, field(file)?.as_bytes())?;
        }
        folder.put_new("kit.tar.gz", b"inert")?;
        let guide = Stamp::read(&v.recovery.read("README.txt")?)?;
        let result = run(&v, &owner, kit, field("key")?);
        ensure(Stamp::read(&v.recovery.read("README.txt")?)? == guide)?;
        std::fs::remove_dir_all(tmp.join(name))?;
        result
    }

    #[test]
    fn kit_removal_requires_exact_signed_selection() -> Result<()> {
        fixture(|v, owner, kit, key| {
            let review = |pending: Option<&str>| KitRemoval::review(v, kit, key, pending, owner);
            let op = Uuid::now_v7();
            let tx = v.writer(Uuid::now_v7())?;
            assert!(KitRemoval::review(v, kit, &owner.public_key(), None, owner).is_err());
            assert!(review(None)?.apply(v, &tx, op).is_err());
            let current = review(None)?;
            let ticket = current.ticket(v, op, owner)?;
            assert_eq!(current.files().len(), 3);
            assert_eq!(current.binding()?, review(Some(&ticket))?.binding()?);
            assert!(review(Some(&format!("{ticket}x"))).is_err());
            assert!(current.apply(v, &tx, Uuid::now_v7()).is_err());
            let invalid = review(Some(&ticket))?;
            invalid.ticket(v, op, owner)?;
            assert!(invalid.apply_as(v, &tx, op, "agent").is_err());
            let fresh = review(Some(&ticket))?;
            fresh.ticket(v, op, owner)?;
            fresh.apply_as(v, &tx, op, "desktop")?;
            let mut phases = Vec::new();
            for (name, _) in v.journal.entries()? {
                let input = io::BufReader::new(v.journal.read(&name)?);
                assert!(!crate::fsx::replay(input, |event| {
                    assert_eq!(event.operation, op);
                    assert_eq!(event.caller, "desktop");
                    assert_eq!(event.action, "kit_remove");
                    phases.push(event.phase);
                    Ok(())
                })?);
            }
            assert_eq!(phases, [Phase::Intent, Phase::Promoted, Phase::Completed]);
            assert!(review(None).is_err());
            assert!(v.staging.entries()?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn kit_removal_resumes_only_reviewed_remainders() -> Result<()> {
        fixture(|v, owner, kit, key| {
            let op = Uuid::now_v7();
            let removal = KitRemoval::review(v, kit, key, None, owner)?;
            let ticket = removal.ticket(v, op, owner)?;
            let review = || KitRemoval::review(v, kit, key, Some(&ticket), owner);
            let interrupted = |item: KitRemoval, left| -> Result<()> {
                let stop = || {
                    let moved = maybe(v.staging.child(&stage(op)))?;
                    ensure(moved.map(|d| d.entries().map(|e| e.len())).transpose()? != left)
                };
                let tx = v.guarded_writer(Uuid::now_v7(), &stop)?;
                let next = if item.staged().is_some() {
                    Uuid::now_v7()
                } else {
                    op
                };
                assert!(item.apply(v, &tx, next).is_err());
                Ok(())
            };
            interrupted(removal, Some(3))?;
            assert!(KitRemoval::review(v, kit, &owner.public_key(), Some(&ticket), owner).is_err());
            assert_eq!(review()?.staged(), Some(op));
            assert!(review()?.ticket(v, Uuid::now_v7(), owner).is_err());
            let stale = review()?;
            interrupted(review()?, Some(2))?;
            assert_eq!(review()?.files().len(), 2);
            assert!(
                stale
                    .apply(v, &v.writer(Uuid::now_v7())?, Uuid::now_v7())
                    .is_err()
            );
            interrupted(review()?, Some(0))?;
            assert!(review()?.files().is_empty());
            let empty = review()?.binding()?;
            interrupted(review()?, None)?;
            assert!(v.staging.entries()?.is_empty());
            let absent = review()?;
            assert_ne!(empty, absent.binding()?);
            assert_eq!(absent.staged(), Some(op));
            absent.apply(v, &v.writer(Uuid::now_v7())?, Uuid::now_v7())?;
            Ok(())
        })
    }

    #[test]
    fn kit_removal_rechecks_authority_after_recovering_promotion() -> Result<()> {
        fixture(|v, owner, kit, key| {
            let op = Uuid::now_v7();
            let initial = KitRemoval::review(v, kit, key, None, owner)?;
            let ticket = initial.ticket(v, op, owner)?;
            let root = initial.root.as_ref().ok_or(BAD)?;
            v.recovery.promote(
                &format!("kit-{kit}"),
                root.identity(),
                &v.staging,
                &stage(op),
            )?;
            let review = || KitRemoval::review(v, kit, key, Some(&ticket), owner);
            let pending = review()?;
            let binding = pending.binding()?;
            assert_eq!(pending.files().len(), 3);
            assert!(v.journal.entries()?.is_empty());
            let checks = Cell::new(0);
            let denied = Failure::io(io::ErrorKind::PermissionDenied);
            let revoke = || {
                if !v.journal.entries()?.is_empty() {
                    // After cleanup intent: initial location check, then
                    // before and after each of the two parent syncs.
                    checks.set(checks.get() + 1);
                    if checks.get() == 4 {
                        return Err(denied);
                    }
                }
                Ok(())
            };
            {
                let tx = v.guarded_writer(Uuid::now_v7(), &revoke)?;
                assert_eq!(pending.apply(v, &tx, Uuid::now_v7()), Err(denied));
            }
            assert_eq!(checks.get(), 4);
            let fresh = review()?;
            assert_eq!(fresh.binding()?, binding);
            assert_eq!(fresh.files(), initial.files());
            fresh.apply(v, &v.writer(Uuid::now_v7())?, Uuid::now_v7())?;
            assert!(v.staging.entries()?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn kit_removal_refuses_replaced_or_extra_members() -> Result<()> {
        fixture(|v, owner, kit, key| {
            let op = Uuid::now_v7();
            let removal = KitRemoval::review(v, kit, key, None, owner)?;
            let ticket = removal.ticket(v, op, owner)?;
            let review = || KitRemoval::review(v, kit, key, Some(&ticket), owner);
            let stop = || {
                if let Some(dir) = maybe(v.staging.child(&stage(op)))? {
                    ensure(!dir.entries()?.is_empty())?;
                }
                Ok(())
            };
            {
                let tx = v.guarded_writer(Uuid::now_v7(), &stop)?;
                assert!(removal.apply(v, &tx, op).is_err());
            }
            let moved = v.staging.child(&stage(op))?;
            let stale = review()?;
            assert!(moved.entries()?.is_empty());
            moved.put_new("kit.tar.gz", b"inert")?;
            assert!(review().is_err());
            moved.put_new("foreign", b"keep")?;
            let tx = v.writer(Uuid::now_v7())?;
            assert!(stale.apply(v, &tx, Uuid::now_v7()).is_err());
            assert_eq!(moved.entries()?.len(), 2);
            Ok(())
        })
    }
}
