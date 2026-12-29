//! Exercise the read-only sizing boundary with the application worker alone.
use super::*;
use rlq_vault::fsx::DiagnosticSession;
use std::os::unix::fs::MetadataExt;

pub(super) struct Controls {
    dir: Directory,
    read: AccessFile,
    write: AccessFile,
}
impl Controls {
    pub(super) fn create(path: &Path, expected: Object) -> io::Result<Self> {
        let dir = Directory::absolute(path).map_err(|e| e.0)?;
        if dir.identity() != expected {
            return refuse();
        }
        let read = dir.read_control().map_err(|e| e.0)?;
        let write = dir.write_control().map_err(|e| e.0)?;
        let controls = Self { dir, read, write };
        controls.verify()?;
        Ok(controls)
    }
    fn verify(&self) -> io::Result<()> {
        if self.dir.write_control_denied().map_err(|e| e.0)?
            || self.dir.read_control_denied().map_err(|e| e.0)?
            || self.read.read(&self.dir).map_err(|e| e.0)?.as_ref() != [b'0'; 64]
            || self.write.read(&self.dir).map_err(|e| e.0)?.as_ref() != [b'0'; 64]
        {
            return refuse();
        }
        Ok(())
    }
    pub(super) fn finish(mut self) -> io::Result<()> {
        self.verify()?;
        self.read.remove().map_err(|e| e.0)?;
        self.write.remove().map_err(|e| e.0)?;
        Ok(())
    }
}

#[doc(hidden)]
pub fn quantizer_probe_exit() -> u8 {
    if !std::fs::metadata("/dev/fd/0").is_ok_and(|m| m.file_type().is_fifo())
        || Directory::quantizer_worker_controls().is_err()
    {
        return 1;
    }
    if network_probe_exit() != DENIED {
        return 1;
    }
    match std::env::var_os(REQUEST) {
        None => DENIED,
        Some(request)
            if request
                .to_str()
                .is_some_and(|data| verify_reads(data).is_ok()) =>
        {
            BOUND
        }
        _ => 1,
    }
}

pub(crate) fn check_quantizer(check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    run(include_str!("quantizer.sb"), None, check)
}

fn run(
    policy: &str,
    assets: Option<&[ReadGrant]>,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    check()?;
    let worker = rlq_vault::fsx::trusted_worker_path().map_err(|e| e.0)?;
    let mut session = DiagnosticSession::create().map_err(|e| e.0)?;
    let cwd = session.path().join("work");
    let work = Directory::absolute(&cwd).map_err(|e| e.0)?;
    session.verify().map_err(|e| e.0)?;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    for (key, path) in [
        ("RLQ_PROGRAM=", worker.as_path()),
        ("RLQ_INPUT=", &cwd.join("read-control")),
    ] {
        let mut value = OsString::from(key);
        value.push(path);
        cmd.arg("-D").arg(value);
    }
    let mut profile = policy.to_owned();
    let mut request = String::new();
    if let Some(files) = assets {
        request = serde_json::to_string(files)?;
        if request.len() > MAX_REQUEST {
            return refuse();
        }
        for (index, file) in files.iter().enumerate() {
            let name = format!("RLQ_ASSET_{index}");
            let mut assignment = OsString::from(format!("{name}="));
            assignment.push(&file.path);
            cmd.arg("-D").arg(assignment);
            let permissions = file.kind.permissions();
            profile.push_str(&format!(
                "(allow {permissions} (literal (param \"{name}\")))\n"
            ));
        }
    }
    cmd.arg("-p").arg(profile).arg(worker);
    #[cfg(test)]
    cmd.args([
        "--ignored",
        "--exact",
        "supervision::probe::quantizer::worker",
        "--nocapture",
    ]);
    #[cfg(not(test))]
    cmd.arg("--quantizer-isolation-probe");
    exercise(cmd, &cwd, work.identity(), false, Some(&request), || {
        check()?;
        work.verify().map_err(|e| io::Error::from(e.0))
    })?;
    session.verify().map_err(|e| e.0)?;
    session.remove().map_err(|e| e.0)?;
    check()
}

#[test]
#[ignore = "private re-exec under the sizing policy"]
fn worker() {
    if Path::new("read-control").is_file() {
        std::process::exit(i32::from(quantizer_probe_exit()));
    }
}

#[test]
#[ignore = "disposable sandbox worker and loopback controls"]
fn socket_policy_quantizer() -> io::Result<()> {
    check_quantizer(|| Ok(()))?;
    let mut calls = 0;
    let result = check_quantizer(|| {
        calls += 1;
        if calls == 4 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    });
    assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::Interrupted));
    let policy = include_str!("quantizer.sb");
    for extra in [
        "(allow file-read-data)",
        "(allow file-write*)",
        "(allow network*)",
    ] {
        assert!(run(&format!("{policy}\n{extra}"), None, || Ok(())).is_err());
    }
    Ok(())
}

use rlq_vault::fsx::Stamp;
pub(super) const REQUEST: &str = "RLQ_SIZING_READS";
pub(super) const BOUND: u8 = 74;
const MAX_REQUEST: usize = 65536;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Asset {
    Model,
    Matrix,
    Library,
}

impl Asset {
    fn permissions(self) -> &'static str {
        match self {
            Self::Model | Self::Matrix => "file-read-data",
            Self::Library => "file-read-data file-map-executable",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadGrant {
    path: PathBuf,
    stamp_sha256: String,
    kind: Asset,
}

impl ReadGrant {
    fn from(path: &Path, stamp: Stamp, kind: Asset) -> io::Result<Self> {
        if !path.is_absolute()
            || path.canonicalize()?.as_os_str() != path.as_os_str()
            || stamp.len == 0
            || path.starts_with("/System/Library")
            || path.starts_with("/usr/lib")
        {
            return refuse();
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || (meta.dev(), meta.ino()) != (stamp.device, stamp.inode)
            || meta.len() != stamp.len
            || meta.mode() & 0o111 != 0
        {
            return refuse();
        }
        Ok(Self {
            path: path.to_owned(),
            stamp_sha256: rlq_vault::records::digest(&serde_json::to_vec(&stamp)?),
            kind,
        })
    }
}

// Called only after sentinel, channel and network denials. No model parsing,
// mapping, content disclosure, write opens or library loading in this worker.
fn verify_reads(data: &str) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    if data.len() > MAX_REQUEST {
        return refuse();
    }
    let files: Vec<ReadGrant> = serde_json::from_str(data)?;
    if files.is_empty() {
        return refuse();
    }
    for grant in files {
        if !grant.path.is_absolute()
            || !blocked(std::fs::read_dir(
                grant.path.parent().ok_or(io::ErrorKind::InvalidData)?,
            ))
        {
            return refuse();
        }
        let mut file = std::fs::File::from(open(
            &grant.path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let stamp = Stamp::read(&file).map_err(|e| e.0)?;
        if file.metadata()?.mode() & 0o111 != 0
            || rlq_vault::records::digest(&serde_json::to_vec(&stamp)?) != grant.stamp_sha256
        {
            return refuse();
        }
        file.read_exact(&mut [0; 1])?;
        if Stamp::read(&file).map_err(|e| e.0)? != stamp {
            return refuse();
        }
    }
    Ok(())
}

pub(crate) fn check_quantizer_parent(
    model: &Path,
    stamp: Stamp,
    matrix: Option<(&Path, Stamp)>,
    libraries: &[(PathBuf, Stamp)],
    check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let worker = rlq_vault::fsx::trusted_worker_path()
        .map_err(|e| e.0)?
        .symlink_metadata()?;
    let mut assets = Vec::new();
    let mut seen = std::collections::BTreeSet::from([(worker.dev(), worker.ino())]);
    let mut paths = std::collections::BTreeSet::new();
    let mut add = |path: &Path, stamp: Stamp, kind| {
        if !seen.insert((stamp.device, stamp.inode)) || !paths.insert(path.to_owned()) {
            return refuse();
        }
        assets.push(ReadGrant::from(path, stamp, kind)?);
        Ok(())
    };
    add(model, stamp, Asset::Model)?;
    if let Some((path, stamp)) = matrix {
        add(path, stamp, Asset::Matrix)?;
    }
    for (path, stamp) in libraries {
        add(path, *stamp, Asset::Library)?;
    }
    run(include_str!("quantizer.sb"), Some(&assets), check)
}

#[test]
#[ignore = "local controls with exact sizing file grants"]
fn socket_policy_sizing_files() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = DiagnosticSession::create()?;
    let root = session.path().join("work");
    let dir = Directory::absolute(&root)?;
    let mut model = dir.read_control()?;
    let mut library = dir.write_control()?;
    let path = root.join(model.name());
    let stamp = Stamp::read(&dir.read(model.name())?)?;
    let lib = (
        root.join(library.name()),
        Stamp::read(&dir.read(library.name())?)?,
    );
    let libs = std::slice::from_ref(&lib);
    check_quantizer_parent(&path, stamp, None, libs, || Ok(()))?;
    let mut changed = stamp;
    changed.modified.0 = changed.modified.0.saturating_sub(1);
    assert!(check_quantizer_parent(&path, changed, None, &[], || Ok(())).is_err());
    assert!(
        check_quantizer_parent(&path, stamp, None, &[(path.clone(), stamp)], || Ok(())).is_err()
    );
    let keys = session.path().join("keys");
    let folder = Directory::absolute(&keys)?;
    let mut matrix = folder.read_control()?;
    let file = keys.join(matrix.name());
    let measured = Stamp::read(&folder.read(matrix.name())?)?;
    let input = Some((file.as_path(), measured));
    check_quantizer_parent(&path, stamp, input, libs, || Ok(()))?;
    check_quantizer_parent(&path, stamp, input, &[], || Ok(()))?;
    let mut old = measured;
    old.modified.0 = old.modified.0.saturating_sub(1);
    for bad in [
        (&file, old),
        (&path, stamp),
        (&lib.0, lib.1),
        (&path, measured),
    ] {
        assert!(
            check_quantizer_parent(&path, stamp, Some((bad.0, bad.1)), libs, || Ok(())).is_err()
        );
    }
    let worker = rlq_vault::fsx::trusted_worker_path()?;
    let self_stamp = Stamp::read(&std::fs::File::open(&worker)?)?;
    assert!(ReadGrant::from(&worker, self_stamp, Asset::Matrix).is_err());
    assert!(
        check_quantizer_parent(&path, stamp, Some((&worker, self_stamp)), libs, || Ok(())).is_err()
    );
    matrix.remove()?;
    let mut stale = lib.1;
    stale.modified.0 = stale.modified.0.saturating_sub(1);
    assert!(check_quantizer_parent(&path, stamp, None, &[(lib.0, stale)], || Ok(())).is_err());
    assert!(verify_reads("[]").is_err());
    assert!(verify_reads(&" ".repeat(MAX_REQUEST + 1)).is_err());
    model.remove()?;
    library.remove()?;
    session.remove()?;
    Ok(())
}

#[test]
fn quantizer_maps_only_libraries() {
    assert_eq!(Asset::Model.permissions(), "file-read-data");
    assert_eq!(Asset::Matrix.permissions(), "file-read-data");
    assert_eq!(
        Asset::Library.permissions(),
        "file-read-data file-map-executable"
    );
}
