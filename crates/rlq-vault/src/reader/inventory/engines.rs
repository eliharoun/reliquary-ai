//! Immediate directory names only. A recognised name or a source marker
//! does not verify a package, its contents, or permission to run anything.
use super::*;
use std::path::Path;

type Folders = BTreeMap<String, (Vec<String>, bool)>;

/// Map stable versions to (target folders, source marker present). The
/// caller supplies the release policy. No local profile or model scan.
pub fn engine_folders(
    path: &Path,
    version: impl Fn(&str) -> bool,
    target: impl Fn(&str) -> bool,
) -> Result<Folders> {
    inspect(path, version, target, || Ok(()))
}

fn inspect(
    path: &Path,
    version: impl Fn(&str) -> bool,
    target: impl Fn(&str) -> bool,
    before_recheck: impl FnOnce() -> Result<()>,
) -> Result<Folders> {
    let drive = Drive::open(path)?;
    let engines = maybe(drive.root.child("engines"))?;
    let versions = engines
        .as_ref()
        .map(|dir| maybe(dir.child("llama.cpp")))
        .transpose()?
        .flatten();
    let mut result = BTreeMap::new();
    if let Some(parent) = &versions {
        // staging_members includes the file identities in a bounded,
        // no-follow enumeration on both supported reader backends.
        let names = parent.staging_members()?;
        ensure(names.len() <= 128)?;
        let mut observations = Vec::new();
        for (name, folder, _) in &names {
            ensure(*folder && version(name))?;
            let dir = parent.child(name)?;
            let members = dir.staging_members()?;
            ensure(members.len() <= 64)?;
            let mut sources = Vec::new();
            let mut folders = Vec::new();
            let mut source_present = false;
            for (item, folder, _) in &members {
                match (item.as_str(), *folder) {
                    ("repair", true) => source_present = true,
                    ("source.json" | "source.json.sig" | "source.tar.gz" | "SHA256SUMS", false) => {
                        sources.push((item.clone(), Stamp::read(&dir.read(item)?)?));
                        source_present = true;
                    }
                    (_, true) if target(item) => folders.push(item.clone()),
                    _ => return Err(BAD),
                }
            }
            observations.push((name, dir, members, sources));
            result.insert(name.clone(), (folders, source_present));
        }
        before_recheck()?;
        for (name, dir, members, sources) in observations {
            let current = parent.child(name)?;
            ensure(current.identity() == dir.identity() && current.staging_members()? == members)?;
            for (file, stamp) in sources {
                ensure(Stamp::read(&current.read(&file)?)? == stamp)?;
            }
        }
        ensure(parent.staging_members()? == names)?;
    } else {
        before_recheck()?;
    }
    if let Some(held) = &engines {
        let current = maybe(held.child("llama.cpp"))?;
        ensure(
            current.as_ref().map(Directory::identity) == versions.as_ref().map(Directory::identity),
        )?;
    }
    let current = maybe(drive.root.child("engines"))?;
    ensure(current.as_ref().map(Directory::identity) == engines.as_ref().map(Directory::identity))?;
    drive.verify()?;
    Ok(result)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn trial(test: impl FnOnce(&Path, &Path) -> Result<()>) -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = uuid::Uuid::now_v7().to_string();
        let root = Directory::absolute(&tmp)?.mkdir(&name)?;
        let key = root.mkdir("profile")?.identity_key(true)?;
        crate::layout::Vault::create(&root, "drive", "Test", &key, b"fixture")?;
        let path = tmp.join(name);
        let drive = path.join("drive");
        let result = test(&drive, &drive.join("engines/llama.cpp"));
        fs::remove_dir_all(path)?;
        result
    }

    fn version(name: &str) -> bool {
        matches!(name, "v1.0.0" | "v2.0.0")
    }
    fn target(name: &str) -> bool {
        matches!(name, "windows-x64-cpu" | "linux-x64-cpu")
    }

    #[test]
    fn portable_engine_folders_are_names_only() -> Result<()> {
        trial(|drive, root| {
            let list = || engine_folders(drive, version, target);
            assert!(list()?.is_empty());
            assert!(!root.exists());
            let first = root.join("v1.0.0");
            fs::create_dir_all(first.join("windows-x64-cpu"))?;
            fs::create_dir(first.join("linux-x64-cpu"))?;
            fs::create_dir(first.join("repair"))?;
            fs::write(first.join("source.json"), b"unverified")?;
            fs::create_dir(root.join("v2.0.0"))?;
            assert_eq!(
                list()?,
                BTreeMap::from([
                    (
                        "v1.0.0".into(),
                        (vec!["linux-x64-cpu".into(), "windows-x64-cpu".into()], true)
                    ),
                    ("v2.0.0".into(), (vec![], false)),
                ])
            );
            for invalid in [
                root.join("nightly"),
                first.join("unknown"),
                first.join("source.json.sig"),
            ] {
                fs::create_dir(&invalid)?;
                assert!(list().is_err());
                fs::remove_dir(invalid)?;
            }
            let file = root.join("v2.0.0/windows-x64-cpu");
            fs::write(&file, b"inert")?;
            assert!(list().is_err());
            fs::remove_file(&file)?;
            symlink(&first, &file)?;
            assert!(list().is_err());
            Ok(())
        })
    }

    #[test]
    fn portable_engine_folders_recheck_every_level() -> Result<()> {
        trial(|drive, root| {
            let engines = drive.join("engines");
            let first = root.join("v1.0.0");
            let leaf = first.join("linux-x64-cpu");
            let source = first.join("source.json");
            let missing = inspect(drive, version, target, || {
                fs::create_dir_all(&leaf)?;
                Ok(())
            });
            assert!(missing.is_err() && leaf.exists());
            fs::write(&source, b"inert")?;
            fs::create_dir(root.join("v2.0.0"))?;
            let held = drive.join("held");
            for dir in [leaf.as_path(), first.as_path(), root, engines.as_path()] {
                let result = inspect(drive, version, target, || {
                    fs::rename(dir, &held)?;
                    fs::create_dir(dir)?;
                    for item in fs::read_dir(&held)? {
                        let item = item?;
                        fs::rename(item.path(), dir.join(item.file_name()))?;
                    }
                    Ok(())
                });
                assert!(held.exists() && result.is_err());
                fs::remove_dir(&held)?;
            }
            let changed = inspect(drive, version, target, || {
                fs::rename(&source, &held)?;
                fs::write(&source, b"inert")?;
                Ok(())
            });
            assert!(held.exists() && changed.is_err());
            let writer = drive.join(".reliquary/lock");
            let changed = inspect(drive, version, target, || {
                fs::write(&writer, b"intervening")?;
                Ok(())
            });
            assert!(writer.exists() && changed.is_err());
            Ok(())
        })
    }
}
