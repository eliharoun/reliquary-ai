//! Linux watcher launch boundary. Do not assume a successful spawn means
//! unshare has completed or even that its requested options were accepted.
use super::linux_files::Policy;
use std::{io, path::Path, process::Command};
const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;
const TOOL: &str = "/usr/bin/unshare";
const RESTRICT: &str = "/usr/bin/setpriv";
// unshare must finish writing the user and group mappings first. Use the
// inherited working directory, never a user-supplied path in the rule.
const HANDLED: &str = "fs:read-dir,read-file,execute,write-file,remove-dir,remove-file,make-char,make-dir,make-reg,make-sock,make-fifo,make-block,make-sym,refer,truncate";
const ALLOWED: &str =
    "path-beneath:read-dir,read-file,write-file,remove-file,make-reg,make-sock,truncate:.";
type Identity = (u64, u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pair {
    user: Identity,
    net: Identity,
}
impl Pair {
    fn separate(self, parent: Self) -> bool {
        let ids = [parent.user, parent.net, self.user, self.net];
        ids.into_iter().all(|(_, ino)| ino != 0)
            && std::collections::BTreeSet::from(ids).len() == ids.len()
    }
}

fn trusted(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o6022 == 0 && mode & 1 != 0
}
fn invocation(program: &Path, policy: &Policy) -> io::Result<Command> {
    if !program.is_absolute() {
        return Err(DENY.into());
    }
    let mut cmd = Command::new(TOOL);
    cmd.env_clear()
        .args(["--user", "--map-current-user", "--net", "--"])
        .args([
            RESTRICT,
            "--no-new-privs",
            "--landlock-access",
            HANDLED,
            "--landlock-rule",
            ALLOWED,
        ]);
    policy.arguments(&mut cmd)?;
    cmd.arg("--").arg(program);
    Ok(cmd)
}

#[test]
fn require_two_distinct_namespaces() {
    let host = Pair {
        user: (1, 1),
        net: (1, 2),
    };
    let child = Pair {
        user: (1, 3),
        net: (1, 4),
    };
    assert!(child.separate(host));
    for invalid in [
        host,
        Pair {
            user: host.user,
            ..child
        },
        Pair {
            net: host.net,
            ..child
        },
        Pair {
            net: child.user,
            ..child
        },
        Pair {
            user: host.net,
            ..child
        },
        Pair {
            net: (2, 0),
            ..child
        },
    ] {
        assert!(!invalid.separate(host));
    }
}
#[test]
fn fixed_unprivileged_helper() -> io::Result<()> {
    assert!(trusted(0, 0o100755));
    assert!(!trusted(501, 0o755));
    for mode in [0o4755, 0o2755, 0o775, 0o757, 0o644] {
        assert!(!trusted(0, mode));
    }
    assert!(invocation(Path::new("server"), &Policy::default()).is_err());
    let cmd = invocation(Path::new("/private/a b"), &Policy::default())?;
    assert_eq!(cmd.get_program(), TOOL);
    assert!(cmd.get_args().eq([
        "--user",
        "--map-current-user",
        "--net",
        "--",
        "/usr/bin/setpriv",
        "--no-new-privs",
        "--landlock-access",
        "fs:read-dir,read-file,execute,write-file,remove-dir,remove-file,make-char,make-dir,make-reg,make-sock,make-fifo,make-block,make-sym,refer,truncate",
        "--landlock-rule",
        "path-beneath:read-dir,read-file,write-file,remove-file,make-reg,make-sock,truncate:.",
        "--",
        "/private/a b"
    ]));
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) mod native {
    use super::*;
    use rustix::{fs, process};
    use std::{
        fs::File,
        os::unix::fs::MetadataExt,
        sync::OnceLock,
        time::{Duration, Instant},
    };

    pub(in crate::supervision) fn require_user() -> io::Result<()> {
        if process::geteuid().as_raw() == 0
            || process::getuid() != process::geteuid()
            || process::getgid() != process::getegid()
            || process::getegid().as_raw() == 0
        {
            return Err(DENY.into());
        }
        Ok(())
    }
    pub(in crate::supervision) fn command(program: &Path, policy: &Policy) -> io::Result<Command> {
        require_user()?;
        // Refuse hosts without kernel support for the complete mutation
        // policy, including truncate, before relying on the helper.
        drop(super::super::landlock::file_rules()?);
        invocation(program, policy)
    }
    pub(in crate::supervision) fn helper_policy(policy: &Policy) -> io::Result<Policy> {
        for tool in [TOOL, RESTRICT] {
            for path in Path::new(tool).ancestors() {
                let meta = path.symlink_metadata()?;
                if !trusted(meta.uid(), meta.mode())
                    || !(if path == Path::new(tool) {
                        meta.is_file()
                    } else {
                        meta.is_dir()
                    })
                {
                    return Err(DENY.into());
                }
            }
        }
        policy.for_helpers([Path::new(TOOL), Path::new(RESTRICT)])
    }

    struct Handles {
        user: File,
        net: File,
    }
    impl Handles {
        fn open(pid: u32) -> io::Result<Self> {
            let flags = fs::OFlags::DIRECTORY
                | fs::OFlags::CLOEXEC
                | fs::OFlags::NOFOLLOW
                | fs::OFlags::RDONLY;
            let proc = fs::open("/proc", flags, fs::Mode::empty())?;
            let child = fs::openat(&proc, pid.to_string(), flags, fs::Mode::empty())?;
            let ns = fs::openat(&child, "ns", flags, fs::Mode::empty())?;
            for fd in [&proc, &child, &ns] {
                if fs::fstatfs(fd)?.f_type != fs::PROC_SUPER_MAGIC {
                    return Err(DENY.into());
                }
            }
            // Follow only these kernel namespace links. Retain both files so
            // the observed identifiers cannot be recycled during this job.
            let open = |name: &str| {
                fs::openat(
                    &ns,
                    name,
                    fs::OFlags::RDONLY | fs::OFlags::CLOEXEC,
                    fs::Mode::empty(),
                )
                .map(File::from)
            };
            Ok(Self {
                user: open("user")?,
                net: open("net")?,
            })
        }
        fn pair(&self) -> io::Result<Pair> {
            let id = |m: std::fs::Metadata| (m.dev(), m.ino());
            Ok(Pair {
                user: id(self.user.metadata()?),
                net: id(self.net.metadata()?),
            })
        }
    }

    pub(in crate::supervision) struct Boundary {
        host: Handles,
        child: OnceLock<Handles>,
        rejected: OnceLock<()>,
    }
    impl Boundary {
        pub(in crate::supervision) fn new() -> io::Result<Self> {
            Ok(Self {
                host: Handles::open(std::process::id())?,
                child: OnceLock::new(),
                rejected: OnceLock::new(),
            })
        }
        pub(in crate::supervision) fn wait(
            &self,
            pid: u32,
            mut check: impl FnMut() -> io::Result<()>,
        ) -> io::Result<()> {
            let start = Instant::now();
            let parent = self.host.pair()?;
            loop {
                check()?;
                if start.elapsed() >= Duration::from_secs(2) {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                // During uid mapping procfs access may briefly be unavailable.
                if let Ok(handles) = Handles::open(pid)
                    && handles.pair()?.separate(parent)
                    && super::super::landlock::check_child(pid).is_ok()
                {
                    self.child.set(handles).map_err(|_| DENY)?;
                    return self.verify(pid);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        pub(in crate::supervision) fn verify(&self, pid: u32) -> io::Result<()> {
            let matches = || -> io::Result<bool> {
                super::super::landlock::check_child(pid)?;
                Ok(self.rejected.get().is_none()
                    && self.host.pair()? == Handles::open(std::process::id())?.pair()?
                    && self.child.get().ok_or(DENY)?.pair()? == Handles::open(pid)?.pair()?)
            };
            if !matches!(matches(), Ok(true)) {
                let _ = self.rejected.set(());
                return Err(DENY.into());
            }
            Ok(())
        }
    }
}
