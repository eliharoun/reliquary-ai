//! Require a working local IPC path on both sides of the restricted probe.
//! No query is sent. This does not establish DNS isolation.
use super::{Path, UnixStream, blocked, io, refuse, resolver_socket};
use std::os::unix::fs::{FileTypeExt, MetadataExt};

const SOCKET: &str = "/private/var/run/mDNSResponder";

fn connect(stream: &UnixStream, path: &Path) -> io::Result<()> {
    let address = rustix::net::SocketAddrUnix::new(path)?;
    rustix::net::connect(stream, &address)?;
    Ok(())
}

pub(super) fn require_denial() -> io::Result<()> {
    let stream = resolver_socket()?;
    if !blocked(connect(&stream, Path::new(SOCKET))) {
        return refuse();
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

fn identity(path: &Path) -> io::Result<Identity> {
    let meta = path.symlink_metadata()?;
    if !meta.file_type().is_socket() || meta.nlink() != 1 {
        return refuse();
    }
    Ok(Identity {
        device: meta.dev(),
        inode: meta.ino(),
        changed: (meta.ctime(), meta.ctime_nsec()),
    })
}

// Never keep a resolver connection open during worker launch.
pub(super) struct Control<'a> {
    path: &'a Path,
    expected: Identity,
}

impl<'a> Control<'a> {
    pub(super) fn start() -> io::Result<Self> {
        Self::observe(Path::new(SOCKET))
    }

    fn observe(path: &'a Path) -> io::Result<Self> {
        let control = Self {
            path,
            expected: identity(path)?,
        };
        control.check()?;
        Ok(control)
    }

    fn check(&self) -> io::Result<()> {
        if identity(self.path)? != self.expected {
            return refuse();
        }
        connect(&resolver_socket()?, self.path)?;
        if identity(self.path)? != self.expected {
            return refuse();
        }
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        self.check()
    }
}

#[test]
#[ignore = "requires a disposable local Unix listener"]
fn socket_policy_resolver_must_stay_available() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::fsx::Directory;
    use std::{
        fs,
        io::Read,
        os::unix::{fs::symlink, net::UnixListener},
    };

    let base = Path::new("/tmp").canonicalize()?;
    let leaf = format!("rlq-mac-resolver-{}", std::process::id());
    let directory = Directory::absolute(&base)?.mkdir(&leaf)?;
    let root = base.join(leaf);
    let path = root.join("socket");
    let other = root.join("other");
    assert!(Control::observe(&path).is_err());
    directory.put_new("socket", b"file")?;
    assert!(Control::observe(&path).is_err());
    fs::remove_file(&path)?;

    let listener = UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    let empty = || -> io::Result<()> {
        let (mut peer, _) = listener.accept()?;
        peer.set_nonblocking(true)?;
        assert_eq!(peer.read(&mut [0; 1])?, 0);
        Ok(())
    };
    let control = Control::observe(&path)?;
    empty()?;
    control.finish()?;
    empty()?;

    let removed = Control::observe(&path)?;
    empty()?;
    fs::rename(&path, &other)?;
    assert!(removed.finish().is_err());
    symlink(&other, &path)?;
    assert!(Control::observe(&path).is_err());
    assert!(matches!(listener.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    fs::remove_file(&path)?;
    fs::rename(&other, &path)?;

    let replaced = Control::observe(&path)?;
    empty()?;
    fs::rename(&path, &other)?;
    let replacement = UnixListener::bind(&path)?;
    replacement.set_nonblocking(true)?;
    assert!(replaced.finish().is_err());
    assert!(matches!(replacement.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));

    let stopped = Control::observe(&path)?;
    drop(replacement);
    assert!(stopped.finish().is_err());
    drop(listener);
    fs::remove_file(path)?;
    fs::remove_file(other)?;
    fs::remove_dir(root)?;
    Ok(())
}
