//! Retire a verified private cache before unlinking. A retired directory
//! conveys no authority. Each attempt requires a new exact selection.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

type Files = BTreeMap<String, (u64, String)>;

#[derive(PartialEq, Eq, serde::Serialize)]
pub struct CacheRemoval {
    name: String,
    finish: bool,
    root: Object,
    dirs: BTreeMap<String, Object>,
    files: BTreeMap<String, Stamp>,
}

impl CacheRemoval {
    pub fn destination(&self) -> String {
        if self.finish {
            format!(".removing-{}", self.name)
        } else {
            self.name.clone()
        }
    }

    pub fn files(&self) -> &BTreeMap<String, Stamp> {
        &self.files
    }

    pub fn review(home: &Directory, name: &str, expected: &Files, finish: bool) -> Result<Self> {
        home.require_local_write()?;
        let key = name.strip_prefix("engine-cache-").ok_or(INVALID)?;
        ensure(
            key.len() == 64
                && key
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        )?;
        ensure(
            expected.contains_key("engine.json")
                && expected.contains_key("engine.json.sig")
                && expected.len() > 2,
        )?;
        let retired = format!(".removing-{name}");
        if !finish {
            home.check_alias(&retired)?;
            ensure(matches!(
                home.child(&retired),
                Err(Failure(io::ErrorKind::NotFound, ..))
            ))?;
        }
        let folder = home.child(if finish { &retired } else { name })?;
        let mut dirs = BTreeSet::new();
        for path in expected.keys() {
            ensure(
                matches!(path.as_str(), "engine.json" | "engine.json.sig")
                    || path.starts_with("payload/"),
            )?;
            let mut rest = path.as_str();
            while let Some((parent, _)) = rest.rsplit_once('/') {
                dirs.insert(parent);
                rest = parent;
            }
        }
        let mut selection = Self {
            name: name.into(),
            finish,
            root: folder.identity(),
            dirs: BTreeMap::new(),
            files: BTreeMap::new(),
        };
        selection.scan(&folder, "", &dirs, expected)?;
        // Unlink order is sorted files, then reverse-sorted directories.
        // Accept only a state reachable by interrupting that sequence.
        let removed = expected
            .len()
            .checked_sub(selection.files.len())
            .ok_or(INVALID)?;
        ensure(selection.files.keys().eq(expected.keys().skip(removed)))?;
        ensure(
            selection
                .dirs
                .keys()
                .map(String::as_str)
                .eq(dirs.iter().copied().take(selection.dirs.len())),
        )?;
        ensure(selection.dirs.len() == dirs.len() || selection.files.is_empty())?;
        ensure(finish || removed == 0)?;
        folder.verify()?;
        Ok(selection)
    }

    fn scan(
        &mut self,
        dir: &Directory,
        prefix: &str,
        dirs: &BTreeSet<&str>,
        expected: &Files,
    ) -> Result<()> {
        dir.require_local_write()?;
        for (name, folder) in dir.entries()? {
            let path = format!("{prefix}{name}");
            if folder {
                ensure(dirs.contains(path.as_str()))?;
                let child = dir.child(&name)?;
                self.dirs.insert(path.clone(), child.identity());
                self.scan(&child, &format!("{path}/"), dirs, expected)?;
            } else {
                let (size, hash) = expected.get(&path).ok_or(INVALID)?;
                dir.require_private_data(&name)?;
                let file = dir.read(&name)?;
                let stamp = Stamp::read(&file)?;
                ensure(stamp.len == *size && crate::disk::checked_digest(file, stamp)? == *hash)?;
                ensure(Stamp::read(&dir.read(&name)?)? == stamp)?;
                self.files.insert(path, stamp);
            }
        }
        dir.verify()
    }

    pub fn apply(
        mut self,
        writer: &Writer<'_>,
        source: &Directory,
        originals: &BTreeMap<String, Stamp>,
        expected: &Files,
        verify: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let home = writer.dir;
        let check = || {
            writer.verify()?;
            source.verify()?;
            verify()
        };
        check()?;
        ensure(self.root != source.identity() && originals.keys().eq(expected.keys()))?;
        ensure(Self::review(home, &self.name, expected, self.finish)? == self)?;
        for (path, stamp) in originals {
            ensure(
                Stamp::read(&source.read_path(path)?)? == *stamp
                    && self.files.get(path) != Some(stamp),
            )?;
        }
        if !self.finish {
            check()?;
            self.finish = true;
            home.promote(&self.name, self.root, home, &self.destination())?;
            ensure(Self::review(home, &self.name, expected, true)? == self)?;
        }
        let retired = home.child(&self.destination())?;
        ensure(retired.identity() == self.root)?;
        retired.unlink_reviewed(&self.files, &self.dirs, |current| {
            check()?;
            if let Some(path) = current {
                ensure(Some(&Stamp::read(&source.read_path(path)?)?) == originals.get(path))?;
            }
            Ok(())
        })
    }
}

#[test]
fn process_exit_after_first_cache_unlink() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::process::Command;
    use uuid::Uuid;
    let name = format!("engine-cache-{}", "a".repeat(64));
    let expected = Files::from_iter(
        ["engine.json", "engine.json.sig", "payload/server"]
            .map(|s| (s.to_string(), (5, crate::records::digest(b"inert")))),
    );
    let stamps = |dir: &Directory| {
        expected
            .keys()
            .map(|p| Ok((p.clone(), Stamp::read(&dir.read_path(p)?)?)))
            .collect::<Result<BTreeMap<_, _>>>()
    };
    if let Some(tmp) = std::env::var_os("RLQ_CACHE_UNLINK_TEST") {
        let root = Directory::absolute(std::path::Path::new(&tmp))?;
        let home = root.mkdir("profile")?;
        let source = root.mkdir("original")?;
        let cache = home.mkdir(&name)?;
        for dir in [&source, &cache] {
            dir.put_new("engine.json", b"inert")?;
            dir.put_new("engine.json.sig", b"inert")?;
            dir.mkdir("payload")?.put_new("server", b"inert")?;
        }
        let writer = home.lock(Uuid::now_v7())?;
        let selection = CacheRemoval::review(&home, &name, &expected, false)?;
        selection.apply(&writer, &source, &stamps(&source)?, &expected, || {
            if let Ok(retired) = home.child(&format!(".removing-{name}"))
                && matches!(
                    retired.read("engine.json"),
                    Err(Failure(io::ErrorKind::NotFound, ..))
                )
            {
                std::process::exit(79);
            }
            Ok(())
        })?;
        panic!("missed first cache unlink")
    }
    let tmp = std::env::temp_dir().canonicalize()?;
    let leaf = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let status = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "fsx::directory::cache_removal::process_exit_after_first_cache_unlink",
        ])
        .env("RLQ_CACHE_UNLINK_TEST", tmp.join(&leaf))
        .status()?;
    assert_eq!(status.code(), Some(79));
    let home = root.child("profile")?;
    let source = root.child("original")?;
    let originals = stamps(&source)?;
    let writer = home.lock(Uuid::now_v7())?;
    assert!(home.child(&name).is_err());
    let remaining = CacheRemoval::review(&home, &name, &expected, true)?;
    assert_eq!(remaining.files().len(), 2);
    assert!(!remaining.files().contains_key("engine.json"));
    let retired = remaining.destination();
    remaining.apply(&writer, &source, &originals, &expected, || Ok(()))?;
    assert!(home.child(&retired).is_err());
    assert_eq!(stamps(&source)?, originals);
    std::fs::remove_dir_all(tmp.join(leaf))?;
    Ok(())
}
