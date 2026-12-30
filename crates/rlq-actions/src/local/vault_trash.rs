//! Recoverable, same-parent vault moves. The profile keeps the original
//! registration and the exact membership of the moved tree.
use super::*;
use rlq_vault::fsx::VaultTree;

pub(super) struct Review {
    pub root: Directory,
    pub destination: PathBuf,
    pub tree: VaultTree,
    pub baseline: String,
    source: PathBuf,
    absent: bool,
}
impl Context {
    pub(super) fn vault_review(
        &self,
        c: &Catalogue,
        vault: &str,
        input: &Input,
        id: Uuid,
    ) -> Result<Review> {
        if !matches!(self.caller.as_str(), "desktop" | "cli") || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let local = self.local(false)?.ok_or(Fault::Missing)?;
        let d = c.drives.get(vault).ok_or(Fault::Missing)?;
        if d.path != self.vault.to_str().ok_or(Fault::Invalid)?
            || c.requires_drive_record(vault)
            || preferences::read(&local)?.as_deref() == Some(vault)
        {
            return Err(Fault::Changed);
        }
        let moving = matches!(input, Input::TrashVault { .. });
        let purge = matches!(input, Input::PurgeVault { .. });
        let saved = c.vault_trash.get(vault);
        if moving == saved.is_some() || (!purge && saved.is_some_and(|s| s.purging)) {
            return Err(Fault::Changed);
        }
        let ticket = match saved {
            Some(s) => records::id(&s.ticket).map_err(|_| Fault::Damage)?,
            None => id,
        };
        let trash = self.vault.with_file_name(format!("rlq-trash-{ticket}"));
        separate(&trash, &self.home)?;
        // If a crash split the catalogue write from the rename, Restore
        // can close the ticket only at the matching original root.
        let already_home = matches!(input, Input::RestoreVault { .. })
            && optional(Directory::absolute(&trash))?.is_none();
        let source = if moving || already_home {
            self.vault.clone()
        } else {
            trash.clone()
        };
        let destination = if moving || purge {
            trash
        } else {
            self.vault.clone()
        };
        for (key, other) in &c.drives {
            if key != vault {
                let path = Path::new(&other.path);
                if path.starts_with(&source) || path.starts_with(&destination) {
                    return Err(Fault::Changed);
                }
            }
        }
        let (dir, name) = parent(&source)?;
        dir.require_vault_mount()?;
        if !already_home && !purge && optional(Directory::absolute(&destination))?.is_some() {
            return Err(Fault::Changed);
        }
        if purge && saved.is_some_and(|s| s.purging) && optional(dir.child(name))?.is_none() {
            let parent_id = digest(&dir.identity())?;
            if saved.is_none_or(|s| s.parent != parent_id) {
                return Err(Fault::Changed);
            }
            let baseline = digest(&("removed", &parent_id, &source))?;
            return Ok(Review {
                root: dir,
                source,
                destination: PathBuf::from("RELIQUARY_HOME/drives.json"),
                tree: VaultTree::default(),
                baseline,
                absent: true,
            });
        }
        let root = dir.child(name)?;
        let identity = digest(&(
            dir.identity(),
            root.identity(),
            vault,
            &d.path,
            &d.descriptor,
        ))?;
        if saved.is_some_and(|s| s.root != identity) {
            return Err(Fault::Changed);
        }
        let tree = root.vault_tree()?;
        let entries = tree.entries()?;
        if !saved.is_some_and(|s| s.purging) || entries.contains_key(".reliquary/vault.json") {
            let v = Vault::open(dir.child(name)?)?;
            if v.root.identity() != root.identity()
                || v.id.to_string() != vault
                || v.public_key != d.key
                || Some(v.descriptor_digest()) != d.descriptor.as_deref()
            {
                return Err(Fault::Changed);
            }
            v.preflight_writer()?;
        }
        if purge {
            let s = saved.ok_or(Fault::Changed)?;
            let entries = tree.ticket_entries(&root, local.local_id(false)?, Some(&s.entries))?;
            if (!s.purging && entries.len() != s.entries.len())
                || entries.iter().any(|(k, v)| s.entries.get(k) != Some(v))
            {
                return Err(Fault::Changed);
            }
        }
        let baseline = digest(&(&identity, &source, &destination, &entries))?;
        Ok(Review {
            root,
            tree,
            source,
            absent: false,
            destination,
            baseline,
        })
    }
    pub(super) fn apply_vault_review(
        &self,
        c: &mut Catalogue,
        vault: &str,
        p: &Plan,
        local: &Directory,
        verify: &dyn Fn() -> Result<()>,
        persist: &dyn Fn(&Catalogue) -> Result<()>,
    ) -> Result<()> {
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let r = self.vault_review(c, vault, &p.input, id)?;
        if digest(&(&r.baseline, &*c))? != p.baseline
            || (r.root.identity().device, r.root.identity().inode) != (p.device, p.directory)
        {
            return Err(Fault::Changed);
        }
        let (dir, name) = parent(&r.source)?;
        if r.absent {
            verify()?;
            if !p.permanent
                || dir.identity() != r.root.identity()
                || optional(dir.child(name))?.is_some()
                || Timestamp::now().as_second() >= p.expires_at
            {
                return Err(Fault::Changed);
            }
            c.finish_vault_purge(vault);
            return Ok(());
        }
        let guard = || {
            verify()?;
            r.root.verify()?;
            if Timestamp::now().as_second() >= p.expires_at
                || Directory::absolute(&r.source)?.identity() != r.root.identity()
            {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        let invalid = Failure::io(ErrorKind::InvalidData);
        let authority = || guard().map_err(|_| invalid);
        guard()?;
        if p.permanent {
            let entries = r.tree.entries()?;
            let _lock = if entries.contains_key(".reliquary/lock") {
                Some(r.root.trash_lock()?)
            } else {
                None
            };
            guard()?;
            c.vault_trash.get_mut(vault).ok_or(Fault::Missing)?.purging = true;
            persist(c)?;
            r.root.purge_vault(r.tree, authority)?;
            c.finish_vault_purge(vault);
        } else {
            let v = Vault::open(dir.child(name)?)?;
            if v.root.identity() != r.root.identity() {
                return Err(Fault::Changed);
            }
            if matches!(p.input, Input::RestoreVault { .. }) {
                let _lock = r.root.trash_lock()?;
                guard()?;
                v.unchanged()?;
                if r.root.vault_tree()?.entries()? != r.tree.entries()? {
                    return Err(Fault::Changed);
                }
                if r.source != r.destination {
                    let (_, target) = parent(&r.destination)?;
                    guard()?;
                    dir.promote(name, r.root.identity(), &dir, target)?;
                    if Directory::absolute(&r.destination)?.identity() != r.root.identity() {
                        return Err(Fault::Changed);
                    }
                }
                c.vault_trash.remove(vault);
                return Ok(());
            }
            let tx = v.guarded_writer(local.local_id(false)?, &authority)?;
            let mut before = r.tree.entries()?;
            let locked_tree = r.root.vault_tree()?;
            let entries = locked_tree.entries()?;
            let mut after = entries.clone();
            for map in [&mut before, &mut after] {
                map.remove(".reliquary/lock");
            }
            if before != after {
                return Err(Fault::Changed);
            }
            {
                let d = c.drives.get(vault).ok_or(Fault::Missing)?;
                let root = digest(&(
                    dir.identity(),
                    r.root.identity(),
                    vault,
                    &d.path,
                    &d.descriptor,
                ))?;
                c.vault_trash.insert(
                    vault.into(),
                    VaultTrash {
                        parent: digest(&dir.identity())?,
                        ticket: id.to_string(),
                        root,
                        entries: locked_tree.ticket_entries(
                            &r.root,
                            local.local_id(false)?,
                            None,
                        )?,
                        purging: false,
                    },
                );
                persist(c)?;
            }
            let (_, target) = parent(&r.destination)?;
            tx.verify()?;
            if r.root.vault_tree()?.entries()? != entries {
                return Err(Fault::Changed);
            }
            tx.verify()?;
            dir.promote(name, r.root.identity(), &dir, target)?;
            if Directory::absolute(&r.destination)?.identity() != r.root.identity() {
                return Err(Fault::Changed);
            }
        }
        Ok(())
    }
}
impl Catalogue {
    fn finish_vault_purge(&mut self, vault: &str) {
        self.trash.retain(|x| x.vault != vault);
        self.forget_drive(vault);
        self.vault_trash.remove(vault);
    }
    pub(super) fn forget_drive(&mut self, vault: &str) {
        self.drives.remove(vault);
        self.engine_recovery.remove(vault);
        self.capacity.remove(vault);
        self.source_alerts.remove(vault);
        self.inverse.retain(|k,i| k!=vault && !matches!(i,Inverse::DefaultVault{previous,..} if previous.as_deref()==Some(vault)));
    }
}
