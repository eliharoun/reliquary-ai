//! Pin the host loader and library resolutions before arming a staged server.
//! A later scan can invalidate this snapshot, never expand its grants.
use super::*;
use std::collections::BTreeSet;

#[derive(PartialEq, Eq)]
pub(in crate::supervision) struct System {
    pub(in crate::supervision) policy: Policy,
    pub(in crate::supervision) loader: PathBuf,
    // Retain each spelling as well as the canonical target. A symlink can
    // switch to another already-granted image without changing either file.
    links: BTreeMap<PathBuf, PathBuf>,
    changes: BTreeMap<PathBuf, (i64, i64)>,
}

impl System {
    fn resolve(
        interpreter: &Path,
        folders: &[&Path],
        names: &[&str],
        resolve: impl Fn(&Path) -> Option<PathBuf>,
    ) -> io::Result<Self> {
        let loader = resolve(interpreter).ok_or(DENY)?;
        let mut policy = Policy::default();
        policy.add(&loader, regular(&loader)?, true)?;
        let mut links = BTreeMap::new();
        for folder in folders {
            for name in names {
                let link = folder.join(name);
                if let Some(path) = resolve(&link) {
                    if path == loader {
                        return Err(DENY.into());
                    }
                    if !policy.files.contains_key(&path) {
                        policy.add(&path, regular(&path)?, false)?;
                    }
                    links.insert(link, path);
                }
            }
        }
        let mut changes = BTreeMap::new();
        for (path, grant) in policy.entries() {
            let meta = path.symlink_metadata()?;
            if !meta.is_file() || object(&meta) != grant.id {
                return Err(DENY.into());
            }
            changes.insert(path.to_path_buf(), (meta.ctime(), meta.ctime_nsec()));
        }
        Ok(Self {
            policy,
            loader,
            links,
            changes,
        })
    }

    pub(in crate::supervision) fn required(
        &self,
        names: &BTreeSet<String>,
    ) -> io::Result<BTreeSet<String>> {
        let mut required = BTreeSet::new();
        for name in names {
            let mut resolved = self
                .links
                .iter()
                .filter(|(path, _)| path.file_name() == Some(name.as_ref()))
                .map(|(_, target)| target);
            let file = resolved.next().ok_or(DENY)?;
            if resolved.any(|target| target != file) {
                return Err(DENY.into());
            }
            required.insert(file.to_str().ok_or(DENY)?.to_owned());
        }
        Ok(required)
    }

    // A signed import name only identifies a permitted system dependency.
    // Require an unambiguous current host resolution for native selection.
    // Never use the inspecting machine to qualify a foreign archive.
    pub(in crate::supervision) fn preflight(
        host: (&str, &str),
        target: &str,
        names: &BTreeSet<String>,
        capture: impl Fn() -> io::Result<Self>,
        check_storage: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        if host.0 != "linux"
            || crate::supervision::strict_target(host).is_none_or(|(native, _)| native != target)
        {
            return Ok(());
        }
        check_storage()?;
        let system = capture()?;
        system.required(names)?;
        system.check_against(capture()?)?;
        check_storage()
    }

    #[cfg(target_os = "linux")]
    pub(in crate::supervision) fn capture() -> io::Result<Self> {
        let (interpreter, multiarch) = match std::env::consts::ARCH {
            "x86_64" => ("/lib64/ld-linux-x86-64.so.2", "/usr/lib/x86_64-linux-gnu"),
            "aarch64" => ("/lib/ld-linux-aarch64.so.1", "/usr/lib/aarch64-linux-gnu"),
            _ => return Err(DENY.into()),
        };
        Self::resolve(
            Path::new(interpreter),
            &[multiarch, "/usr/lib64", "/usr/lib", "/lib64", "/lib"].map(Path::new),
            crate::archive::stored::ELF_SYSTEM,
            trusted_system,
        )
    }

    #[cfg(target_os = "linux")]
    pub(in crate::supervision) fn check(&self) -> io::Result<()> {
        self.check_against(Self::capture()?)
    }

    fn check_against(&self, current: Self) -> io::Result<()> {
        if &current != self {
            return Err(DENY.into());
        }
        Ok(())
    }
}

#[test]
fn system_grants_bind_early_resolution() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-system-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    for file in ["ld", "one", "two"] {
        dir.put_new(file, b"inert")?;
    }
    let link = root.join("lib.so");
    let replace = |name: &str| symlink(root.join(name), &link);
    replace("one")?;
    let scan = || {
        System::resolve(
            &root.join("ld"),
            &[&root],
            &["lib.so", "one", "two"],
            |path| path.canonicalize().ok(),
        )
    };
    let held = scan()?;
    let host = ("linux", "x86_64");
    let target = "linux-x64-cpu";
    let needed = BTreeSet::from(["lib.so".to_owned()]);
    let storage = || Ok(());
    System::preflight(host, target, &needed, scan, storage)?;
    System::preflight(
        ("linux", "aarch64"),
        "linux-arm64-cpu",
        &needed,
        scan,
        storage,
    )?;
    assert!(
        System::preflight(
            host,
            target,
            &BTreeSet::from(["missing".into()]),
            scan,
            storage
        )
        .is_err()
    );
    // Missing execution support initially and a remount during review
    // must both defeat otherwise valid native dependency observations.
    for initial in [false, true] {
        let writable_executable = std::cell::Cell::new(initial);
        assert!(
            System::preflight(host, target, &needed, scan, || {
                if writable_executable.replace(false) {
                    Ok(())
                } else {
                    Err(DENY.into())
                }
            })
            .is_err()
        );
    }
    for other in [
        "linux-arm64-cpu",
        "linux-x64-vulkan",
        "macos-arm64-metal",
        "windows-x64-cpu",
    ] {
        System::preflight(
            host,
            other,
            &needed,
            || Err(DENY.into()),
            || Err(DENY.into()),
        )?;
    }
    assert!(System::preflight(host, target, &needed, || Err(DENY.into()), storage).is_err());
    assert!(held == scan()?);
    assert!(held.required(&BTreeSet::from(["missing".into()])).is_err());
    assert_eq!(
        held.required(&BTreeSet::from(["lib.so".into()]))?,
        BTreeSet::from([root
            .join("one")
            .to_str()
            .ok_or("non-UTF8 test path")?
            .to_owned()])
    );
    fs::remove_file(&link)?;
    replace("two")?;
    let changed = scan()?;
    assert!(held.policy == changed.policy && held != changed);
    let first = std::cell::Cell::new(true);
    assert!(
        System::preflight(
            host,
            target,
            &needed,
            || {
                let observation = scan()?;
                if first.replace(false) {
                    fs::remove_file(&link)?;
                    replace("one")?;
                }
                Ok(observation)
            },
            storage
        )
        .is_err()
    );
    fs::remove_file(&link)?;
    replace("two")?;
    let other = root.join("alt");
    fs::create_dir(&other)?;
    symlink(root.join("one"), other.join("lib.so"))?;
    let ambiguous = || {
        System::resolve(&root.join("ld"), &[&root, &other], &["lib.so"], |path| {
            path.canonicalize().ok()
        })
    };
    assert!(System::preflight(host, target, &needed, ambiguous, storage).is_err());
    assert!(
        ambiguous()?
            .required(&BTreeSet::from(["lib.so".into()]))
            .is_err()
    );
    fs::rename(root.join("two"), root.join("held"))?;
    dir.put_new("two", b"inert")?;
    assert!(changed != scan()?);
    let updated = scan()?;
    fs::rename(root.join("ld"), root.join("old-ld"))?;
    dir.put_new("ld", b"inert")?;
    assert!(updated != scan()?);
    fs::remove_dir_all(root)?;
    Ok(())
}
