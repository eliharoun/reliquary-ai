//! Disposable primitives only. fs_at shares delete access and can override
//! readonly on deletion. These observations are not isolation from concurrent
//! changes, or permission to use this procedure on a real vault.
use super::*;
use fs_at::os::windows::{FileExt, OpenOptionsExt as _};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_TRAVERSE,
};

const BYTES: &[u8] = b"discardable fixture";

fn finish(parent: &Directory, name: &str, held: File) -> Result<()> {
    parent.check_chain()?;
    if held.metadata()?.permissions().readonly() {
        return Err(BAD);
    }
    held.delete_by_handle().map_err(|(_, error)| error)?;
    parent.check_chain()?;
    if Directory::exact(&parent.file, name)? {
        return Err(BAD);
    }
    parent.check_chain()
}

struct StagedFile {
    name: String,
    handle: File,
    stamp: Stamp,
}

impl StagedFile {
    fn create(parent: &Directory) -> Result<Self> {
        let name = crate::fsx::temporary()?;
        parent.check_chain()?;
        let mut handle = fs_at::OpenOptions::default()
            .desired_access(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
            .follow(false)
            .create_new(true)
            .open_at(&parent.file, &name)?;
        recheck(parent, &name, &handle)?;
        handle.write_all(BYTES)?;
        handle.sync_all()?;
        let stamp = Stamp::read(&handle)?;
        recheck(parent, &name, &handle)?;
        Ok(Self {
            name,
            handle,
            stamp,
        })
    }

    fn rollback(self, parent: &Directory) -> Result<()> {
        let Self {
            name,
            handle,
            stamp,
        } = self;
        if Stamp::read(&handle)? != stamp
            || checked_digest(parent.read(&name)?, stamp)? != records::digest(BYTES)
            || Stamp::read(&handle)? != stamp
        {
            return Err(BAD);
        }
        recheck(parent, &name, &handle)?;
        finish(parent, &name, handle)
    }
}

struct EmptyStage {
    name: String,
    handle: File,
    id: Id,
}

impl EmptyStage {
    fn create(parent: &Directory) -> Result<Self> {
        // fs_at 0.2.1 mkdir_at hardcodes access without FILE_READ_ATTRIBUTES.
        // Instead request that access at exclusive creation. Supplying NT
        // create options overrides follow(false), so set both WDK bits here.
        const FILE_DIRECTORY_FILE: u32 = 1;
        const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let name = crate::fsx::temporary()?;
        parent.check_chain()?;
        let handle = fs_at::OpenOptions::default()
            .desired_access(DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
            .create_options(FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT)
            .follow(false)
            .create_new(true)
            .open_dir_at(&parent.file, &name)?;
        let id = info(&handle, true)?.0;
        let stage = Self { name, handle, id };
        stage.check(parent)?;
        Ok(stage)
    }

    fn check(&self, parent: &Directory) -> Result<()> {
        let named = parent.child(&self.name)?;
        if named.identity().last() != Some(&self.id) || info(&self.handle, true)?.0 != self.id {
            return Err(BAD);
        }
        named.check_names(&[])
    }

    fn rollback(self, parent: &Directory) -> Result<()> {
        self.check(parent)?;
        finish(parent, &self.name, self.handle)
    }
}

#[test]
fn windows_rollback_consumes_only_held_file_then_empty_stage() -> Result<()> {
    fixture(|path, root| {
        let stage = EmptyStage::create(&root)?;
        let folder = root.child(&stage.name)?;
        let file = StagedFile::create(&folder)?;
        let location = path.join(&stage.name).join(&file.name);
        assert_eq!(stage.check(&root), Err(BAD));
        assert_eq!(fs::read(&location)?, BYTES);
        file.rollback(&folder)?;
        assert!(!location.try_exists()?);
        drop(folder);
        stage.rollback(&root)?;
        assert!(root.entries()?.is_empty());
        Ok(())
    })
}

#[test]
fn windows_rollback_preserves_changed_or_replaced_file() -> Result<()> {
    fixture(|path, dir| {
        let mut changed = StagedFile::create(&dir)?;
        let leaf = path.join(&changed.name);
        changed.handle.rewind()?;
        changed.handle.write_all(b"X")?;
        changed.handle.sync_all()?;
        // Even a current stamp and matching length cannot replace byte verification.
        changed.stamp = Stamp::read(&changed.handle)?;
        assert_eq!(changed.rollback(&dir), Err(BAD));
        assert_eq!(fs::read(leaf)?, b"Xiscardable fixture");

        let original = StagedFile::create(&dir)?;
        let leaf = path.join(&original.name);
        let held = path.join("held");
        fs::rename(&leaf, &held)?;
        fs::write(&leaf, BYTES)?;
        assert_eq!(original.rollback(&dir), Err(BAD));
        assert_eq!(fs::read(leaf)?, BYTES);
        assert_eq!(fs::read(held)?, BYTES);
        Ok(())
    })
}

#[test]
fn windows_rollback_preserves_readonly_and_linked_files() -> Result<()> {
    fixture(|path, dir| {
        let mut protected = StagedFile::create(&dir)?;
        let leaf = path.join(&protected.name);
        let original = protected.handle.metadata()?.permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        protected.handle.set_permissions(readonly)?;
        protected.stamp = Stamp::read(&protected.handle)?;
        let refused = protected.rollback(&dir);
        let preserved = fs::metadata(&leaf)?.permissions().readonly();
        fs::set_permissions(&leaf, original)?;
        assert_eq!(refused, Err(BAD));
        assert!(preserved);
        assert_eq!(fs::read(leaf)?, BYTES);

        let linked = StagedFile::create(&dir)?;
        let leaf = path.join(&linked.name);
        let other = path.join("alias");
        fs::hard_link(&leaf, &other)?;
        assert_eq!(linked.rollback(&dir), Err(BAD));
        assert_eq!(fs::read(leaf)?, BYTES);
        assert_eq!(fs::read(other)?, BYTES);
        Ok(())
    })
}

#[test]
fn windows_rollback_refuses_stale_ancestor_or_unexpected_child() -> Result<()> {
    fixture(|path, root| {
        for name in ["old", "new"] {
            fs::create_dir_all(path.join(name).join("parent"))?;
        }
        let mut parent = root.relative("old/parent", false)?;
        let file = StagedFile::create(&parent)?;
        let leaf = path.join("old/parent").join(&file.name);
        let empty = EmptyStage::create(&parent)?;
        let staged = path.join("old/parent").join(&empty.name);
        // Model a substituted ancestor, independent of OS directory rename rules.
        let (_, edge) = parent.parents.first_mut().ok_or(BAD)?;
        *edge = Arc::from("new");
        assert_eq!(file.rollback(&parent), Err(BAD));
        assert_eq!(empty.rollback(&parent), Err(BAD));
        assert_eq!(fs::read(leaf)?, BYTES);
        assert!(staged.is_dir());

        let busy = EmptyStage::create(&root)?;
        let extra = path.join(&busy.name).join("extra");
        fs::write(&extra, b"keep")?;
        assert_eq!(busy.rollback(&root), Err(BAD));
        assert_eq!(fs::read(extra)?, b"keep");
        Ok(())
    })
}
