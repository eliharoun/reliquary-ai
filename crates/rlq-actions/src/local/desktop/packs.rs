//! The worker owns the displayed pack. The view can select an entry, never
//! supply a repository, revision, file list or credential for this operation.
use super::*;
use rlq_vault::fsx::Stamp;
use std::fs::File;

pub struct DesktopPack {
    path: PathBuf,
    directory: Directory,
    file: File,
    stamp: Stamp,
    digest: String,
    pack: StarterPack,
}

fn read(file: &File, expected: Stamp) -> Result<String> {
    if expected.len > pack::MAX {
        return Err(Fault::Invalid);
    }
    let mut raw = String::new();
    file.take(pack::MAX + 1)
        .read_to_string(&mut raw)
        .map_err(|_| Fault::Invalid)?;
    if raw.len() as u64 != expected.len || Stamp::read(file)? != expected {
        return Err(Fault::Changed);
    }
    Ok(raw)
}

impl DesktopPack {
    pub fn open(path: &str) -> Result<Self> {
        let path = host_path(path.into())?;
        let (directory, leaf) = parent(&path)?;
        let file = directory.read(leaf)?;
        let stamp = Stamp::read(&file)?;
        let raw = read(&file, stamp)?;
        let pack: StarterPack = toml::from_str(&raw).map_err(|_| Fault::Invalid)?;
        pack.validate()?;
        let displayed = Self {
            path,
            directory,
            file,
            stamp,
            digest: records::digest(raw.as_bytes()),
            pack,
        };
        displayed.verify()?;
        Ok(displayed)
    }

    pub fn pack(&self) -> &StarterPack {
        &self.pack
    }

    fn verify(&self) -> Result<()> {
        let (directory, leaf) = parent(&self.path)?;
        if directory.identity() != self.directory.identity()
            || Stamp::read(&self.file)? != self.stamp
        {
            return Err(Fault::Changed);
        }
        let file = directory.read(leaf)?;
        if Stamp::read(&file)? != self.stamp
            || records::digest(read(&file, self.stamp)?.as_bytes()) != self.digest
        {
            return Err(Fault::Changed);
        }
        let (current, leaf) = parent(&self.path)?;
        if current.identity() != self.directory.identity()
            || Stamp::read(&current.read(leaf)?)? != self.stamp
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    #[cfg(feature = "https")]
    fn selection(&self, index: Option<usize>) -> Result<Input> {
        let position = match index {
            Some(n) => n.checked_sub(1).ok_or(Fault::Invalid)?,
            None if self.pack.models.len() == 1 => 0,
            None => {
                return Ok(Input::PackSave {
                    pack: self.pack.clone(),
                });
            }
        };
        self.pack
            .requests()?
            .into_iter()
            .nth(position)
            .ok_or(Fault::Invalid)
    }

    /// Only a separate user request can initiate public metadata resolution.
    #[cfg(feature = "https")]
    pub fn review(self, context: Context, index: Option<usize>) -> Result<DesktopReview> {
        let context = DesktopReview::online(context)?;
        let input = self.selection(index)?;
        self.verify().map_err(|_| Fault::Changed)?;
        let plan = context.plan(input)?;
        self.verify().map_err(|_| Fault::Changed)?;
        DesktopReview::checked(context, plan)
    }
}

impl DesktopReview {
    /// Public pinned editions only. Unknown aliases never trigger a Hub search.
    #[cfg(feature = "https")]
    pub fn family_info(alias: &str) -> Result<Search> {
        crate::catalogue::curated_for(alias, false, true)?.ok_or(Fault::Invalid)
    }

    #[cfg(feature = "https")]
    pub fn family(context: Context, alias: String, variant: String) -> Result<Self> {
        let context = Self::online(context)?;
        let plan = context.plan(Input::Family { alias, variant })?;
        Approval::desktop(&plan)?;
        Self::checked(context, plan)
    }

    pub fn pack_export(context: Context, folder: PathBuf) -> Result<Self> {
        if context.caller != "desktop" || !context.offline || context.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let to = host_path(folder)?
            .join("reliquary-pack.toml")
            .into_os_string()
            .into_string()
            .map_err(|_| Fault::Invalid)?;
        let plan = context.plan(Input::PackExport { to })?;
        if !matches!(&plan.input, Input::PackExport { to } if to == &plan.destination) {
            return Err(Fault::Restricted);
        }
        Self::checked(context, plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "https")]
    #[test]
    fn family_editions_are_catalogue_only_and_anonymous() -> Result<()> {
        assert!(matches!(
            DesktopReview::family_info("owner/unlisted"),
            Err(Fault::Invalid)
        ));
        let requests = crate::catalogue::family_requests;
        assert!(requests("owner/unlisted", "chat").is_err());
        assert!(requests("qwen", "archive").is_err());
        assert!(requests("qwen", "images").is_err());
        for (alias, variant, count) in [
            ("qwen", "chat", 1),
            ("qwen", "original", 1),
            ("qwen", "both", 2),
            ("smolvlm", "images", 1),
        ] {
            let batch = requests(alias, variant)?;
            assert_eq!(batch.len(), count);
            assert!(batch.iter().all(|request| matches!(request,
                Input::Hub {use_hf_token:false, cached_token:false, revision, ..}
                if crate::catalogue::hex(revision, 40))));
        }
        Ok(())
    }

    fn fixture() -> Result<(PathBuf, Directory, String)> {
        let tmp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let name = Uuid::now_v7().to_string();
        let dir = Directory::absolute(&tmp)?.mkdir(&name)?;
        let pack = StarterPack {
            format: 1,
            name: "sample".into(),
            description: "two entries".into(),
            models: ["first", "second"]
                .into_iter()
                .map(|name| PackEntry {
                    source: "huggingface".into(),
                    repo: format!("maker/{name}"),
                    revision: "a".repeat(40),
                    variant: "archive".into(),
                    files: vec![PackFile {
                        path: "files.bin".into(),
                        size: 3,
                        sha256: "b".repeat(64),
                    }],
                    notes: None,
                })
                .collect(),
        };
        let toml = toml::to_string(&pack).map_err(|_| Fault::Invalid)?;
        dir.put_new("pack.toml", toml.as_bytes())?;
        Ok((tmp.join(name), dir, toml))
    }

    #[test]
    fn offline_snapshot_rejects_file_and_parent_replacement() -> Result<()> {
        let (root, dir, raw) = fixture()?;
        let path = root.join("pack.toml");
        let open = || DesktopPack::open(path.to_str().ok_or(Fault::Invalid)?);
        let first = open()?;
        assert_eq!(first.pack().models.len(), 2);
        first.verify()?;
        std::fs::rename(&path, root.join("old")).map_err(|_| Fault::Storage)?;
        dir.put_new("pack.toml", raw.as_bytes())?;
        assert!(first.verify().is_err());
        let second = open()?;
        std::fs::write(&path, raw.replace("second", "others")).map_err(|_| Fault::Storage)?;
        assert!(second.verify().is_err());
        let third = open()?;
        let moved = root.with_file_name(Uuid::now_v7().to_string());
        std::fs::rename(&root, &moved).map_err(|_| Fault::Storage)?;
        assert!(third.verify().is_err());
        std::fs::remove_dir_all(moved).map_err(|_| Fault::Storage)
    }

    #[test]
    fn validate_all_entries_before_display_and_refuse_existing_export() -> Result<()> {
        let (root, dir, raw) = fixture()?;
        let path = root.join("pack.toml");
        let open = || DesktopPack::open(path.to_str().ok_or(Fault::Invalid)?);
        for invalid in [
            raw.replace("maker/second", "maker/first"),
            raw.replace("maker/second", "../secret"),
            format!("command='unexpected'\n{raw}"),
            " ".repeat(pack::MAX as usize + 1),
        ] {
            std::fs::write(&path, invalid).map_err(|_| Fault::Storage)?;
            assert!(matches!(open(), Err(Fault::Invalid)));
        }
        std::fs::remove_file(&path).map_err(|_| Fault::Storage)?;
        dir.put_new("reliquary-pack.toml", raw.as_bytes())?;
        std::os::unix::fs::symlink("reliquary-pack.toml", &path).map_err(|_| Fault::Storage)?;
        assert!(open().is_err());
        let (home, vault) = (root.join("home"), root.join("vault"));
        let other = Context::new(home.clone(), vault.clone(), true)?;
        assert!(matches!(
            DesktopReview::pack_export(other, root.clone()),
            Err(Fault::Restricted)
        ));
        let desktop = Context::desktop(home, vault)?;
        assert!(DesktopReview::pack_export(desktop, root.clone()).is_err());
        assert_eq!(
            std::fs::read(root.join("reliquary-pack.toml")).map_err(|_| Fault::Storage)?,
            raw.as_bytes()
        );
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[cfg(feature = "https")]
    #[test]
    fn one_based_selection_uses_only_held_entries() -> Result<()> {
        let (root, _, _) = fixture()?;
        let path = root.join("pack.toml");
        let path = path.to_str().ok_or(Fault::Invalid)?;
        let snapshot = DesktopPack::open(path)?;
        for invalid in [0, 3, usize::MAX] {
            assert!(matches!(
                snapshot.selection(Some(invalid)),
                Err(Fault::Invalid)
            ));
        }
        for index in [None, Some(1), Some(2)] {
            assert_eq!(snapshot.selection(index)?, pack_input(path, index)?);
        }
        let other = Context::new(root.join("home"), root.join("vault"), true)?;
        assert!(matches!(
            snapshot.review(other, None),
            Err(Fault::Restricted)
        ));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }
}
