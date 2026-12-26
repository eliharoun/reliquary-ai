//! Only test local IPC. Do not issue a lookup or accept a caller-provided
//! endpoint. A successful connect exposes a path even if other probes fail.
use super::*;
use Coverage::{Blocked, Reachable, Untested};
use std::os::unix::fs::MetadataExt;

#[cfg(target_os = "linux")]
const PATHS: [&str; 2] = [
    "/run/systemd/resolve/io.systemd.Resolve",
    "/var/run/nscd/socket",
];

fn combine(paths: [Coverage; 2]) -> Coverage {
    if paths.contains(&Reachable) {
        Reachable
    } else if paths == [Blocked; 2] {
        Blocked
    } else {
        Untested
    }
}

fn confirm(result: Coverage, stable_controls: bool) -> Coverage {
    match result {
        Blocked if !stable_controls => Untested,
        other => other,
    }
}

fn classify(result: io::Result<()>) -> Coverage {
    match result {
        Ok(()) => Reachable,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Blocked,
        _ => Untested,
    }
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    let meta = path.symlink_metadata().ok()?;
    (meta.file_type().is_socket() && meta.nlink() == 1).then_some((meta.dev(), meta.ino()))
}

fn observe(path: &Path) -> Coverage {
    let Some(before) = identity(path) else {
        return Untested;
    };
    let (Ok(stream), Ok(address)) = (resolver_socket(), rustix::net::SocketAddrUnix::new(path))
    else {
        return Untested;
    };
    let result = classify(rustix::net::connect(&stream, &address).map_err(Into::into));
    confirm(result, identity(path) == Some(before))
}

#[cfg(target_os = "linux")]
pub(super) fn worker() -> Coverage {
    combine(PATHS.map(|path| observe(Path::new(path))))
}

// Hold both socket inodes across the worker trial. Replaced, queued or
// missing controls cannot support a claim that access was denied.
#[cfg(target_os = "linux")]
pub(super) struct Controls([Option<std::fs::File>; 2]);

#[cfg(target_os = "linux")]
impl Controls {
    pub(super) fn start() -> Self {
        use rustix::fs::{Mode, OFlags, open};
        Self(PATHS.map(|name| {
            let path = Path::new(name);
            let held = std::fs::File::from(
                open(
                    path,
                    OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .ok()?,
            );
            Self::working(path, &held).then_some(held)
        }))
    }
    fn working(path: &Path, held: &std::fs::File) -> bool {
        let Ok(meta) = held.metadata() else {
            return false;
        };
        let expected = Some((meta.dev(), meta.ino()));
        meta.file_type().is_socket()
            && identity(path) == expected
            && observe(path) == Reachable
            && identity(path) == expected
    }
    pub(super) fn finish(self, result: Coverage) -> Coverage {
        let stable = self.0.iter().zip(PATHS).all(|(held, path)| {
            held.as_ref()
                .is_some_and(|file| Self::working(Path::new(path), file))
        });
        confirm(result, stable)
    }
}

#[test]
fn incomplete_resolver_controls_never_prove_a_denial() {
    for first in [Blocked, Untested, Reachable] {
        for second in [Blocked, Untested, Reachable] {
            let evidence = combine([first, second]);
            if first == Reachable || second == Reachable {
                assert_eq!(confirm(evidence, false), Reachable);
                assert_eq!(confirm(evidence, true), Reachable);
            } else {
                assert_eq!(confirm(evidence, false), Untested);
                assert_eq!(
                    confirm(evidence, true),
                    if first == Blocked && second == Blocked {
                        Blocked
                    } else {
                        Untested
                    }
                );
            }
        }
    }
    assert_eq!(classify(Ok(())), Reachable);
    assert_eq!(classify(refuse()), Blocked);
    for kind in [
        io::ErrorKind::WouldBlock,
        io::ErrorKind::TimedOut,
        io::ErrorKind::NotFound,
        io::ErrorKind::ConnectionRefused,
    ] {
        assert_eq!(classify(Err(kind.into())), Untested);
    }
}

#[test]
#[ignore = "requires a disposable local Unix listener"]
fn socket_policy_resolver_connect_sends_nothing() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, symlink},
    };
    let root = Path::new("/tmp")
        .canonicalize()?
        .join(format!("rlq-resolver-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let path = root.join(ProbeSocket::NAME);
    assert_eq!(observe(&path), Untested);
    let ipc = ProbeSocket::bind(&root, Directory::absolute(&root)?.identity())?;
    assert_eq!(observe(&path), Reachable);
    // The probe must already have closed its stream without a request.
    let (mut peer, _) = ipc.listener().accept()?;
    peer.set_nonblocking(true)?;
    assert_eq!(peer.read(&mut [0; 1])?, 0);
    let alias = root.join("alias");
    symlink(&path, &alias)?;
    assert_eq!(observe(&alias), Untested);
    assert!(matches!(ipc.listener().accept(),Err(e) if e.kind()==io::ErrorKind::WouldBlock));
    fs::remove_file(alias)?;
    ipc.finish()?;
    fs::remove_dir(root)?;
    Ok(())
}
