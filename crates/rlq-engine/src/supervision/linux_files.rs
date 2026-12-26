//! Build file-specific read and exec grants. Never grant a model parent,
//! credential directory or an entire system library tree.
use super::*;
use std::{collections::BTreeMap, fs, os::unix::fs::MetadataExt, path::Path};
const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grant {
    pub(super) id: Object,
    pub(super) execute: bool,
}

#[derive(Clone, Default)]
pub(super) struct Policy {
    files: BTreeMap<PathBuf, Grant>,
    worker: bool,
}

pub(super) fn object(meta: &fs::Metadata) -> Object {
    Object {
        device: meta.dev(),
        inode: meta.ino(),
    }
}

fn regular(path: &Path) -> io::Result<Object> {
    let meta = path.symlink_metadata()?;
    if !path.is_absolute()
        || !meta.is_file()
        || path.canonicalize()?.as_os_str() != path.as_os_str()
    {
        return Err(DENY.into());
    }
    Ok(object(&meta))
}

impl Policy {
    pub(super) fn add(&mut self, path: &Path, expected: Object, execute: bool) -> io::Result<()> {
        if regular(path)? != expected
            || self.files.values().any(|grant| grant.id == expected)
            || self.files.contains_key(path)
        {
            return Err(DENY.into());
        }
        self.files.insert(
            path.to_owned(),
            Grant {
                id: expected,
                execute,
            },
        );
        Ok(())
    }
    pub(super) fn entries(&self) -> impl Iterator<Item = (&Path, Grant)> {
        self.files
            .iter()
            .map(|(path, grant)| (path.as_path(), *grant))
    }
    pub(super) fn arguments(&self, cmd: &mut Command) -> io::Result<()> {
        for (path, grant) in self.entries() {
            if regular(path)? != grant.id {
                return Err(DENY.into());
            }
            let mut rule = OsString::from(if grant.execute {
                "path-beneath:read-file,execute:"
            } else {
                "path-beneath:read-file:"
            });
            rule.push(path);
            cmd.arg("--landlock-rule").arg(rule);
        }
        if self.worker {
            // These refer to the post-unshare worker itself, never to the
            // watcher. Only the namespace probe reads these procfs files.
            cmd.arg("--landlock-rule")
                .arg("path-beneath:read-dir:/proc/self/fd");
            for path in ["uid_map", "gid_map", "net/dev"] {
                cmd.arg("--landlock-rule")
                    .arg(format!("path-beneath:read-file:/proc/self/{path}"));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn trusted_system(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    if !["/lib", "/lib64", "/usr/lib", "/usr/lib64"]
        .iter()
        .any(|root| path.starts_with(root))
    {
        return None;
    }
    for ancestor in path.ancestors() {
        let m = ancestor.symlink_metadata().ok()?;
        if m.uid() != 0
            || m.mode() & 0o022 != 0
            || !(if ancestor == path {
                m.is_file()
            } else {
                m.is_dir()
            })
        {
            return None;
        }
    }
    Some(path)
}

#[cfg(target_os = "linux")]
impl Policy {
    // Shared with executable map inspection so a restricted process cannot
    // supply the search directories or introduce a new system dependency.
    pub(super) fn system() -> io::Result<(Self, PathBuf)> {
        let (interpreter, multiarch) = match std::env::consts::ARCH {
            "x86_64" => ("/lib64/ld-linux-x86-64.so.2", "/usr/lib/x86_64-linux-gnu"),
            "aarch64" => ("/lib/ld-linux-aarch64.so.1", "/usr/lib/aarch64-linux-gnu"),
            _ => return Err(DENY.into()),
        };
        let loader = trusted_system(Path::new(interpreter)).ok_or(DENY)?;
        let mut policy = Self::default();
        policy.add(&loader, regular(&loader)?, true)?;
        policy.libraries(multiarch, crate::archive::stored::ELF_SYSTEM)?;
        Ok((policy, loader))
    }
    fn libraries(&mut self, multiarch: &str, names: &[&str]) -> io::Result<()> {
        for folder in [multiarch, "/usr/lib64", "/usr/lib", "/lib64", "/lib"] {
            for name in names {
                if let Some(path) = trusted_system(&Path::new(folder).join(name))
                    && !self.files.contains_key(&path)
                {
                    self.add(&path, regular(&path)?, false)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn for_helpers(&self, tools: [&Path; 2]) -> io::Result<Self> {
        let mut outer = self.clone();
        for tool in tools {
            outer.add(tool, regular(tool)?, true)?;
        }
        let multiarch = match std::env::consts::ARCH {
            "x86_64" => "/usr/lib/x86_64-linux-gnu",
            "aarch64" => "/usr/lib/aarch64-linux-gnu",
            _ => return Err(DENY.into()),
        };
        // Only the outer layer needs the utilities' dependencies. Never
        // include these files in server grants or runtime map acceptance.
        outer.libraries(
            multiarch,
            &[
                "libcap-ng.so.0",
                "libcap.so.2",
                "libselinux.so.1",
                "libpcre2-8.so.0",
                "libapparmor.so.1",
                "libmount.so.1",
                "libblkid.so.1",
                "libsmartcols.so.1",
                "liblastlog2.so.2",
            ],
        )?;
        Ok(outer)
    }
    pub(super) fn is_worker(&self) -> bool {
        self.worker
    }
    pub(super) fn worker(program: &Path, control: &Path, held: &AccessFile) -> io::Result<Self> {
        let (mut policy, _) = Self::system()?;
        policy.worker = true;
        policy.add(program, object(&fs::metadata("/proc/self/exe")?), true)?;
        policy.add(control, held.identity().map_err(|_| DENY)?, false)?;
        Ok(policy)
    }
}

#[test]
fn read_rules_are_file_specific_and_rechecked() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let root = Path::new("/tmp")
        .canonicalize()?
        .join(format!("rlq-grants-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let dir = Directory::absolute(&root)?;
    dir.put_new("server", b"inert")?;
    dir.put_new("model with spaces", b"fixture")?;
    let server = root.join("server");
    let model = root.join("model with spaces");
    let alias = root.join("alias");
    let mut policy = Policy::default();
    assert!(policy.add(&root, dir.identity(), false).is_err());
    assert!(policy.add(&server, regular(&model)?, true).is_err());
    symlink(&model, &alias)?;
    assert!(policy.add(&alias, regular(&model)?, false).is_err());
    fs::remove_file(&alias)?;
    policy.add(&server, regular(&server)?, true)?;
    policy.add(&model, regular(&model)?, false)?;
    assert!(policy.add(&model, regular(&model)?, true).is_err());
    fs::hard_link(&model, &alias)?;
    assert!(policy.add(&alias, regular(&alias)?, true).is_err());
    fs::remove_file(&alias)?;
    let mut command = Command::new("unused");
    policy.arguments(&mut command)?;
    let data = format!("path-beneath:read-file:{}", model.display());
    let code = format!("path-beneath:read-file,execute:{}", server.display());
    assert!(
        command
            .get_args()
            .eq(["--landlock-rule", &data, "--landlock-rule", &code])
    );
    fs::rename(&model, &alias)?;
    dir.put_new("model with spaces", b"fixture")?;
    assert!(policy.arguments(&mut Command::new("unused")).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn only_the_worker_can_enumerate_its_own_descriptors() -> io::Result<()> {
    for worker in [false, true] {
        let policy = Policy {
            worker,
            ..Policy::default()
        };
        let mut cmd = Command::new("unused");
        policy.arguments(&mut cmd)?;
        let grants: Vec<_> = cmd
            .get_args()
            .filter(|s| s.to_string_lossy().contains("read-dir"))
            .collect();
        if worker {
            assert_eq!(grants, ["path-beneath:read-dir:/proc/self/fd"]);
        } else {
            assert!(grants.is_empty());
        }
    }
    Ok(())
}
