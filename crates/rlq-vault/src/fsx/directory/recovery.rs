//! Older authenticated cleanup tickets identify a staged tree but not its
//! former parent. Flush every possible parent before permitting cleanup.
//! These observations cannot authorize a rename, a retry, or a deletion.
use super::*;
use crate::records;

fn parent<'a>(dir: &'a Directory, component: &str) -> Result<&'a Directory> {
    let (parent, name) = dir.parent.as_ref().ok_or(INVALID)?;
    ensure(name == component)?;
    parent.controlled()?;
    parent.same(component, &dir.file)?;
    Ok(parent)
}

fn candidates(sources: &Directory, retained: bool, name: &str) -> Result<Vec<(String, Object)>> {
    let mut entries = if retained {
        sources.staging_members()?
    } else {
        let parent = fs::fstat(&sources.file)?;
        sources.enumerate_with(false, 100_000, |st| {
            ensure(st.st_dev == parent.st_dev)?;
            Ok(Object {
                device: sources.identity.device,
                inode: st.st_ino,
            })
        })?
    };
    if retained {
        entries.retain(|(leaf, folder, _)| *folder && leaf != name && records::id(leaf).is_ok());
    } else {
        ensure(entries.iter().all(|(_, folder, _)| *folder))?;
    }
    Ok(entries
        .into_iter()
        .map(|(leaf, _, id)| (leaf, id))
        .collect())
}

// Names come only from a complete, alias-checked immediate listing. Avoid
// scanning the entire group list for each open, and bound descriptor use.
fn open_candidate(sources: &Directory, leaf: &str, expected: Object) -> Result<Directory> {
    sources.verify()?;
    ensure(paths::component(leaf))?;
    let file = File::from(fs::openat(
        &sources.file,
        leaf,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    sources.same(leaf, &file)?;
    ensure(object(&file)? == expected)?;
    let dir = Directory {
        file,
        identity: expected,
        #[cfg(target_os = "linux")]
        vault_mount: sources.vault_mount,
        parent: Some((std::sync::Arc::new(sources.copy_handle()?), leaf.to_owned())),
    };
    dir.controlled()?;
    Ok(dir)
}

impl Directory {
    pub(crate) fn recover_legacy(
        &self,
        name: &str,
        root: &Directory,
        sources: &Directory,
        trash: Option<&Directory>,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let retained = trash.is_none();
        let verify_handles = || -> Result<()> {
            self.controlled()?;
            let control = parent(self, "staging")?;
            let vault = parent(control, ".reliquary")?;
            root.controlled()?;
            ensure(parent(root, name)?.identity == self.identity)?;
            if let Some(trash) = trash {
                sources.controlled()?;
                trash.controlled()?;
                ensure(parent(sources, "models")?.identity == vault.identity)?;
                ensure(parent(trash, "trash")?.identity == control.identity)?;
            } else {
                ensure(sources.identity == self.identity && records::id(name).is_ok())?;
                sources.controlled()?;
            }
            Ok(())
        };
        authorize()?;
        verify_handles()?;
        let snapshot = candidates(sources, retained, name)?;
        let verify = || {
            authorize()?;
            verify_handles()?;
            ensure(
                self.staging_members()?
                    .iter()
                    .any(|(leaf, folder, id)| leaf == name && *folder && *id == root.identity),
            )?;
            ensure(candidates(sources, retained, name)? == snapshot)?;
            verify_handles()
        };
        crate::fsx::promotion_order::recover(
            verify,
            || Ok(self.file.sync_all()?),
            || {
                if let Some(trash) = trash {
                    trash.file.sync_all()?;
                    verify_handles()?;
                }
                for (index, (leaf, identity)) in snapshot.iter().enumerate() {
                    if index > 0 && index.is_multiple_of(32) {
                        authorize()?;
                        verify_handles()?;
                    }
                    let dir = open_candidate(sources, leaf, *identity)?;
                    dir.file.sync_all()?;
                    dir.controlled()?;
                }
                Ok(())
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn fixture(run: impl FnOnce(&Directory, &Directory, &Directory) -> Result<()>) -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = crate::fsx::temporary()?;
        let vault = Directory::absolute(&tmp)?.mkdir(&name)?;
        let control = vault.mkdir(".reliquary")?;
        let result = run(
            &control.mkdir("staging")?,
            &vault.mkdir("models")?,
            &control.mkdir("trash")?,
        );
        std::fs::remove_dir_all(tmp.join(name))?;
        result
    }

    #[test]
    fn legacy_retained_considers_only_other_uuid_parents() -> Result<()> {
        fixture(|stage, models, _| {
            let name = uuid::Uuid::now_v7().to_string();
            let root = stage.mkdir(&name)?;
            let source = uuid::Uuid::now_v7().to_string();
            let parent = stage.mkdir(&source)?;
            stage.put_new("unrelated", b"keep")?;
            stage.mkdir("transfer")?;
            parent.mkdir("child")?.put_new("payload", b"keep")?;
            assert_eq!(candidates(stage, true, &name)?, [(source, parent.identity)]);
            stage.recover_legacy(&name, &root, stage, None, || Ok(()))?;
            assert!(
                stage
                    .recover_legacy(&name, &root, models, None, || Ok(()))
                    .is_err()
            );
            assert!(
                stage
                    .recover_legacy(&name, &parent, stage, None, || Ok(()))
                    .is_err()
            );
            parent.child("child")?.read("payload")?;
            stage.read("unrelated")?;
            root.verify()
        })
    }

    #[test]
    fn legacy_disposal_detects_changed_parents_and_lost_authority() -> Result<()> {
        fixture(|stage, models, trash| {
            let name = "delete-trial";
            let root = stage.mkdir(name)?;
            let group = models.mkdir("group")?;
            root.put_new("payload", b"keep")?;
            let run = |check: &dyn Fn() -> Result<()>| {
                stage.recover_legacy(name, &root, models, Some(trash), check)
            };
            run(&|| Ok(()))?;
            let visits = Cell::new(0);
            assert!(
                run(&|| {
                    visits.set(visits.get() + 1);
                    if visits.get() == 4 {
                        models.promote("group", group.identity, stage, "held")?;
                        models.mkdir("group")?;
                    }
                    Ok(())
                })
                .is_err()
            );
            assert_ne!(models.child("group")?.identity, group.identity);
            assert_eq!(stage.child("held")?.identity, group.identity);
            let cancelled = Failure::io(io::ErrorKind::Interrupted);
            assert_eq!(run(&|| Err(cancelled)), Err(cancelled));
            models.put_new("unexpected", b"keep")?;
            assert!(run(&|| Ok(())).is_err());
            root.read("payload")?;
            Ok(())
        })
    }
}
