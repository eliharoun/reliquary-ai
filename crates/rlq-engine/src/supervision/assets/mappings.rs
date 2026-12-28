//! Supplemental observation of file-backed mappings, never an execution grant.
//! Inspect just the authenticated child, whose exit has not yet been reaped.
use super::*;
use crate::health::Reason;
use rustix::fs::{OFlags, fcntl_setfl};
use std::{collections::BTreeMap, os::unix::ffi::OsStrExt, path::Path};

const MAX: usize = 2 << 20;
type Identity = (u64, u64);

fn system(path: &Path, identity: Identity) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || !(path.starts_with("/usr/lib") || path.starts_with("/System/Library"))
    {
        return false;
    }
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    meta.is_file()
        && meta.uid() == 0
        && meta.mode() & 0o022 == 0
        && (meta.dev(), meta.ino()) == identity
        && path
            .canonicalize()
            .is_ok_and(|p| p.as_os_str() == path.as_os_str())
}

// NUL terminates each field. A newline follows each complete set of fields.
// Reject unexpected field sets, duplicate entries, partial output and aliases.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Rejection {
    Live(Reason),
    Observer,
    Deadline,
    Warning,
    ObserverExit,
    Format,
    Duplicate,
    HeldIdentity,
    SystemIdentity,
    UnexpectedPath,
    Program,
    Loader,
    Library,
}

impl From<Reason> for Rejection {
    fn from(reason: Reason) -> Self {
        Self::Live(reason)
    }
}

fn review(
    bytes: &[u8],
    pid: u32,
    program: &Path,
    allowed: &BTreeMap<&Path, Identity>,
    required: &BTreeSet<String>,
) -> Result<(), Rejection> {
    use Rejection::*;
    if bytes.len() > MAX || pid == 0 {
        return Err(Format);
    }
    let mut rest = bytes
        .strip_prefix(format!("p{pid}\0\n").as_bytes())
        .ok_or(Format)?;
    let mut seen = BTreeSet::new();
    while !rest.is_empty() {
        if seen.len() >= 8192 {
            return Err(Format);
        }
        rest = rest.strip_prefix(b"ftxt\0tREG\0D0x").ok_or(Format)?;
        let (dev, tail) = field(rest).ok_or(Format)?;
        let (inode, tail) = field(tail.strip_prefix(b"i").ok_or(Format)?).ok_or(Format)?;
        let (name, tail) = field(tail.strip_prefix(b"n").ok_or(Format)?).ok_or(Format)?;
        rest = tail.strip_prefix(b"\n").ok_or(Format)?;
        if dev.len() > 16
            || inode.len() > 20
            || name.len() > 4096
            || !dev.bytes().all(|b| b.is_ascii_hexdigit())
            || !inode.bytes().all(|b| b.is_ascii_digit())
            || name.chars().any(char::is_control)
        {
            return Err(Format);
        }
        let id = (
            u64::from_str_radix(dev, 16).map_err(|_| Format)?,
            inode.parse::<u64>().map_err(|_| Format)?,
        );
        let path = Path::new(name);
        if !path.is_absolute() {
            return Err(Format);
        }
        if !seen.insert(name) {
            return Err(Duplicate);
        }
        if let Some((expected, stamp)) = allowed.get_key_value(path) {
            if expected.as_os_str().as_bytes() != name.as_bytes() || *stamp != id {
                return Err(HeldIdentity);
            }
        } else if !system(path, id) {
            return Err(
                if path.starts_with("/usr/lib") || path.starts_with("/System/Library") {
                    SystemIdentity
                } else {
                    UnexpectedPath
                },
            );
        }
    }
    if !allowed.contains_key(program) || !seen.contains(program.to_str().ok_or(Format)?) {
        return Err(Program);
    }
    if !seen.contains("/usr/lib/dyld") {
        return Err(Loader);
    }
    if !required.iter().all(|p| seen.contains(p.as_str())) {
        return Err(Library);
    }
    Ok(())
}
fn field(bytes: &[u8]) -> Option<(&str, &[u8])> {
    let end = bytes.iter().position(|b| *b == 0)?;
    if end == 0 {
        return None;
    }
    Some((
        std::str::from_utf8(bytes.get(..end)?).ok()?,
        bytes.get(end + 1..)?,
    ))
}

struct Inspector(Child);
impl Drop for Inspector {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn observe(pid: u32, live: impl Fn() -> Result<(), Reason>) -> Result<Vec<u8>, Rejection> {
    use Rejection::Observer;
    live()?;
    probe::bounded_descriptors().map_err(|_| Observer)?;
    let id = pid.to_string();
    let mut helper = Inspector(
        Command::new("/usr/bin/sandbox-exec")
            .args([
                "-p",
                include_str!("mappings.sb"),
                "/usr/sbin/lsof",
                "-nPO",
                "-l",
                "-a",
                "-p",
                &id,
                "-d",
                "txt",
                "-F0pftDin",
            ])
            .current_dir("/")
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| Observer)?,
    );
    // Discard diagnostic text. Even a successful exit with a warning is
    // inconclusive. A full diagnostic pipe consumes the same deadline.
    let mut diagnostics = helper.0.stderr.take().ok_or(Observer)?;
    fcntl_setfl(&diagnostics, OFlags::NONBLOCK).map_err(|_| Observer)?;
    let mut pipe = helper.0.stdout.take().ok_or(Observer)?;
    fcntl_setfl(&pipe, OFlags::NONBLOCK).map_err(|_| Observer)?;
    let mut buf = [0u8; 8192];
    let mut bytes = Vec::new();
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(1) {
            return Err(Rejection::Deadline);
        }
        match pipe.read(&mut buf) {
            Ok(0) => {
                if let Some(status) = helper.0.try_wait().map_err(|_| Observer)? {
                    if !status.success() {
                        return Err(Rejection::ObserverExit);
                    }
                    if !matches!(diagnostics.read(&mut [0]), Ok(0)) {
                        return Err(Rejection::Warning);
                    }
                    live()?;
                    return Ok(bytes);
                }
            }
            Ok(n) => {
                if bytes.len() + n > MAX {
                    return Err(Observer);
                }
                bytes.extend_from_slice(buf.get(..n).ok_or(Observer)?);
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(_) => return Err(Observer),
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        live()?;
    }
}

impl Job {
    pub(super) async fn inspect_images(&self) -> Result<(), Reason> {
        self.mapping_review()
            .await
            .map_err(|rejection| match rejection {
                Rejection::Live(reason) => reason,
                _ => Reason::Identity,
            })
    }

    pub(super) async fn mapping_review(&self) -> Result<(), Rejection> {
        let files = &self.assets.files;
        let program = files.first().ok_or(Rejection::Program)?;
        let allowed = files
            .iter()
            .map(|held| (held.path.as_path(), (held.stamp.device, held.stamp.inode)))
            .collect();
        let bytes = observe(self.pid(), || self.alive()).await?;
        review(
            &bytes,
            self.pid(),
            &program.path,
            &allowed,
            &self.assets.required,
        )?;
        self.alive()?;
        Ok(())
    }
}

#[test]
fn mapped_image_contract() {
    let path = Path::new("/private/test server");
    let lib = Path::new("/private/leaf.dylib");
    let allowed = BTreeMap::from([
        (path, (15, 20)),
        (lib, (15, 21)),
        (Path::new("/usr/lib/dyld"), (15, 22)),
    ]);
    let header = "p17\0\n";
    let server = "ftxt\0tREG\0D0xf\0i20\0n/private/test server\0\n";
    let library = "ftxt\0tREG\0D0xf\0i21\0n/private/leaf.dylib\0\n";
    let loader = "ftxt\0tREG\0D0xf\0i22\0n/usr/lib/dyld\0\n";
    let valid = format!("{header}{server}{library}{loader}");
    let required = BTreeSet::from(["/private/leaf.dylib".to_owned()]);
    let check = |s: &str| review(s.as_bytes(), 17, path, &allowed, &required);
    assert_eq!(check(&valid), Ok(()));
    for (invalid, expected) in [
        (valid.replace(library, ""), Rejection::Library),
        (valid.replace(server, ""), Rejection::Program),
        (valid.replace(loader, ""), Rejection::Loader),
        (valid.replace("i21", "i22"), Rejection::HeldIdentity),
        (
            valid.replace("leaf.dylib", "unknown"),
            Rejection::UnexpectedPath,
        ),
        (valid.replace("p17", "p18"), Rejection::Format),
        (format!("{valid}{library}"), Rejection::Duplicate),
        (
            valid.replace("/private/leaf.dylib", "/usr/lib/../private/leaf.dylib"),
            Rejection::SystemIdentity,
        ),
    ] {
        assert_eq!(check(&invalid), Err(expected));
    }
    for bad in [
        valid.replace("0xf", "0xe"),
        valid.replace("leaf.dylib", "./leaf.dylib"),
        valid.replace("ftxt", "f3"),
        format!("{valid}x"),
        valid.trim_end().into(),
        valid.replace("leaf.dylib", "leaf\ndylib"),
    ] {
        assert!(check(&bad).is_err());
    }
}
