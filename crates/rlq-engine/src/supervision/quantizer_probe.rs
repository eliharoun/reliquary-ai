//! Exercise sizing or a single precreated conversion output with the
//! application worker alone. The probe never writes model data.
#[path = "quantizer_limit.rs"]
mod limit;
#[cfg(test)]
#[path = "quantizer_output_test.rs"]
mod output_test;
use super::*;
use rlq_vault::fsx::DiagnosticSession;
use rlq_vault::fsx::QuantizerOutput;
use std::os::unix::fs::MetadataExt;

impl Watcher {
    // Irreversible. Only a dedicated worker with a live private control pipe
    // can set its limit, after staging and before starting the output probe.
    pub(crate) fn restrict_writer(&self, bytes: u64) -> io::Result<()> {
        self.check()?;
        limit::restrict(bytes)?;
        self.check()
    }

    pub(crate) fn check_writer(&self) -> io::Result<()> {
        self.check()
    }
}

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
                .is_some_and(|data| verify_grants(data).is_ok()) =>
        {
            BOUND
        }
        _ => 1,
    }
}

pub(crate) fn check_quantizer(check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    run(include_str!("quantizer.sb"), None, check)
}

fn add_permissions(cmd: &mut Command, profile: &mut String, files: &[FileGrant]) {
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

fn run(
    policy: &str,
    assets: Option<&[FileGrant]>,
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
        add_permissions(&mut cmd, &mut profile, files);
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
    Output(u64),
}

impl Asset {
    fn permissions(self) -> &'static str {
        match self {
            Self::Model | Self::Matrix => "file-read-data",
            Self::Library => "file-read-data file-map-executable",
            Self::Output(_) => "file-write-data",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileGrant {
    path: PathBuf,
    stamp_sha256: String,
    kind: Asset,
}

impl FileGrant {
    fn from(path: &Path, stamp: Stamp, kind: Asset) -> io::Result<Self> {
        if !path.is_absolute()
            || path.canonicalize()?.as_os_str() != path.as_os_str()
            || (stamp.len == 0) != matches!(kind, Asset::Output(_))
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
// mapping, content disclosure or library loading. Open the output without
// truncation, creation or any write, and require denial of read access.
fn verify_grants(data: &str) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    if data.len() > MAX_REQUEST {
        return refuse();
    }
    let files: Vec<FileGrant> = serde_json::from_str(data)?;
    if files.is_empty() {
        return refuse();
    }
    let mut saw_output = false;
    for grant in files {
        if !grant.path.is_absolute()
            || !blocked(std::fs::read_dir(
                grant.path.parent().ok_or(io::ErrorKind::InvalidData)?,
            ))
        {
            return refuse();
        }
        let flags = OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let open_as =
            |mode| open(&grant.path, flags | mode, Mode::empty()).map_err(io::Error::from);
        let writing = if let Asset::Output(bytes) = grant.kind {
            if saw_output
                || grant.path.file_name() != Some(std::ffi::OsStr::new("model.gguf"))
                || !blocked(open_as(OFlags::RDONLY))
            {
                return refuse();
            }
            limit::restrict(bytes)?;
            saw_output = true;
            true
        } else {
            false
        };
        let mut file = std::fs::File::from(open_as(if writing {
            OFlags::WRONLY
        } else {
            OFlags::RDONLY
        })?);
        let stamp = Stamp::read(&file).map_err(|e| e.0)?;
        if file.metadata()?.mode() & 0o111 != 0
            || rlq_vault::records::digest(&serde_json::to_vec(&stamp)?) != grant.stamp_sha256
        {
            return refuse();
        }
        if writing {
            if stamp.len != 0 || file.metadata()?.mode() & 0o7777 != 0o600 {
                return refuse();
            }
        } else {
            file.read_exact(&mut [0; 1])?;
        }
        if Stamp::read(&file).map_err(|e| e.0)? != stamp {
            return refuse();
        }
    }
    Ok(())
}

fn grants(
    model: &Path,
    stamp: Stamp,
    matrix: Option<(&Path, Stamp)>,
    libraries: &[(PathBuf, Stamp)],
) -> io::Result<Vec<FileGrant>> {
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
        assets.push(FileGrant::from(path, stamp, kind)?);
        Ok(())
    };
    add(model, stamp, Asset::Model)?;
    if let Some((path, stamp)) = matrix {
        add(path, stamp, Asset::Matrix)?;
    }
    for (path, stamp) in libraries {
        add(path, *stamp, Asset::Library)?;
    }
    Ok(assets)
}

fn add_output(assets: &mut Vec<FileGrant>, output: &QuantizerOutput) -> io::Result<()> {
    let path = output.path();
    let stamp = output.empty_stamp().map_err(|e| e.0)?;
    if stamp.len != 0
        || output.limit() == 0
        || !assets.iter().any(|a| matches!(a.kind, Asset::Matrix))
        || !assets.iter().any(|a| matches!(a.kind, Asset::Model))
        || assets
            .iter()
            .any(|a| matches!(a.kind, Asset::Output(_)) || a.path == path)
    {
        return refuse();
    }
    assets.push(FileGrant::from(path, stamp, Asset::Output(output.limit()))?);
    output.empty_stamp().map_err(|e| e.0)?;
    Ok(())
}

pub(crate) fn check_quantizer_output(
    model: (&Path, Stamp),
    matrix: (&Path, Stamp),
    libraries: &[(PathBuf, Stamp)],
    output: &QuantizerOutput,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let mut assets = grants(model.0, model.1, Some(matrix), libraries)?;
    add_output(&mut assets, output)?;
    run(include_str!("quantizer.sb"), Some(&assets), || {
        check()?;
        output.empty_stamp().map_err(|e| e.0)?;
        Ok(())
    })
}

pub(crate) fn check_quantizer_parent(
    model: &Path,
    stamp: Stamp,
    matrix: Option<(&Path, Stamp)>,
    libraries: &[(PathBuf, Stamp)],
    check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let assets = grants(model, stamp, matrix, libraries)?;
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
    let mut output = QuantizerOutput::new(&dir, &root, 1 << 20)?;
    check_quantizer_output((&path, stamp), (&file, measured), libs, &output, || Ok(()))?;
    let mut missing = grants(&path, stamp, None, libs)?;
    assert!(add_output(&mut missing, &output).is_err());
    let mut assets = grants(&path, stamp, input, libs)?;
    add_output(&mut assets, &output)?;
    assert!(add_output(&mut assets, &output).is_err());
    // A broader read allowance must fail even when all ordinary assets work.
    let leaky = format!(
        "{}\n(allow file-read-data (literal (param \"RLQ_ASSET_3\")))",
        include_str!("quantizer.sb")
    );
    assert!(run(&leaky, Some(&assets), || Ok(())).is_err());
    assert!(output.finish().is_err());
    output.remove()?;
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
    assert!(FileGrant::from(&worker, self_stamp, Asset::Matrix).is_err());
    assert!(
        check_quantizer_parent(&path, stamp, Some((&worker, self_stamp)), libs, || Ok(())).is_err()
    );
    matrix.remove()?;
    let mut stale = lib.1;
    stale.modified.0 = stale.modified.0.saturating_sub(1);
    assert!(check_quantizer_parent(&path, stamp, None, &[(lib.0, stale)], || Ok(())).is_err());
    assert!(verify_grants("[]").is_err());
    assert!(verify_grants(&" ".repeat(MAX_REQUEST + 1)).is_err());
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

// The caller owns the verified session and holds the only executable
// lease. Never take a renderer path, argument vector or inherited environment.
pub(crate) struct QuantizerSizing<'a> {
    pub(crate) program: &'a Path,
    pub(crate) executable: Stamp,
    pub(crate) model: (&'a Path, Stamp),
    pub(crate) matrix: (&'a Path, Stamp),
    pub(crate) libraries: &'a [(PathBuf, Stamp)],
    pub(crate) target: u64,
    pub(crate) requantize: bool,
}

impl QuantizerSizing<'_> {
    fn command(&self) -> io::Result<Command> {
        self.build(None)
    }

    fn build(&self, output: Option<&QuantizerOutput>) -> io::Result<Command> {
        let mut assets = grants(
            self.model.0,
            self.model.1,
            Some(self.matrix),
            self.libraries,
        )?;
        if let Some(out) = output {
            if out.limit() != self.target
                || out
                    .path()
                    .to_str()
                    .is_none_or(|p| p.chars().any(char::is_control))
            {
                return refuse();
            }
            limit::verify(out.limit())?;
            add_output(&mut assets, out)?;
        }
        let meta = self.program.symlink_metadata()?;
        if self.program.file_name() != Some(std::ffi::OsStr::new("llama-quantize"))
            || !self.program.is_absolute()
            || self.program.canonicalize()?.as_os_str() != self.program.as_os_str()
            || !meta.is_file()
            || meta.mode() & 0o7777 != 0o500
            || Stamp::read(&std::fs::File::open(self.program)?).map_err(|e| e.0)? != self.executable
            || self.matrix.0.file_name() != Some(std::ffi::OsStr::new("imatrix.gguf"))
            || self.target == 0
            || self.target > (1 << 53)
            || self.target >= self.model.1.len
            || self
                .model
                .0
                .to_str()
                .is_none_or(|s| s.chars().any(char::is_control))
        {
            return refuse();
        }
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.env_clear()
            .env("LC_ALL", "C")
            .current_dir(self.matrix.0.parent().ok_or(io::ErrorKind::InvalidInput)?);
        for (key, path) in [("RLQ_PROGRAM=", self.program), ("RLQ_INPUT=", self.model.0)] {
            let mut assignment = OsString::from(key);
            assignment.push(path);
            cmd.arg("-D").arg(assignment);
        }
        let mut profile = include_str!("quantizer.sb").to_owned();
        add_permissions(&mut cmd, &mut profile, &assets);
        cmd.arg("-p").arg(profile).arg(self.program);
        if output.is_none() {
            cmd.arg("--dry-run");
        }
        cmd.arg("--target-size")
            .arg(self.target.to_string())
            .args([
                "--target-exclude",
                "IQ1_S,IQ1_M,IQ2_XXS,IQ2_XS,IQ2_S,IQ3_XXS,IQ3_S,IQ4_XS,IQ4_NL",
            ])
            .arg("--imatrix")
            .arg(self.matrix.0);
        if self.requantize {
            cmd.arg("--allow-requantize");
        }
        // Required positional type and a single bounded scoring thread.
        cmd.arg(self.model.0);
        if let Some(out) = output {
            cmd.arg(out.path());
        }
        cmd.args(["F16", "1"]);
        Ok(cmd)
    }

    pub(crate) fn write_target(
        &self,
        output: &QuantizerOutput,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(u64, u64)> {
        check()?;
        let mut cmd = self.build(Some(output))?;
        let mut first = true;
        let mut last = None::<Instant>;
        let stderr = Zeroizing::new(crate::supervision::quantizer_child::capture(
            &mut cmd,
            Duration::from_secs(1800),
            || {
                check()?;
                if first {
                    limit::verify(self.target)?;
                    output.empty_stamp().map_err(|e| e.0)?;
                    first = false;
                    last = Some(Instant::now());
                } else if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
                    output.verify().map_err(|e| e.0)?;
                    last = Some(Instant::now());
                }
                Ok(())
            },
        )?);
        check()?;
        output.written_stamp().map_err(|e| e.0)?;
        crate::supervision::quantizer_summary::parse_writer(
            &stderr,
            self.target,
            self.model.0.to_str().ok_or(io::ErrorKind::InvalidData)?,
            output.path().to_str().ok_or(io::ErrorKind::InvalidData)?,
        )
    }

    pub(crate) fn estimate(
        &self,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(u64, u64)> {
        check()?;
        let mut cmd = self.command()?;
        let stderr = Zeroizing::new(crate::supervision::quantizer_child::capture(
            &mut cmd,
            Duration::from_secs(1800),
            &mut check,
        )?);
        check()?;
        let model = self.model.0.to_str().ok_or(io::ErrorKind::InvalidData)?;
        let banner =
            format!("main: calculating quantization size for '{model}' as F16 using 1 threads");
        if !stderr
            .split(|&b| b == b'\n')
            .any(|line| line == banner.as_bytes())
        {
            return refuse();
        }
        crate::supervision::quantizer_summary::parse(&stderr, self.target)
    }
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "local compiler and isolated synthetic sizing transcript"]
fn socket_policy_quantizer_command() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::fsx::SessionTree;
    // A test-owned argument checker, never an installed runtime or quantizer.
    let source = br#"
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <stdlib.h>
#include <errno.h>
int main(int argc, char **argv) {
    if ((argc != 11 && argc != 12) || strcmp(argv[1],"--dry-run")
        || strcmp(argv[2],"--target-size") || strcmp(argv[3],"1048576")
        || strcmp(argv[4],"--target-exclude")
        || strcmp(argv[5],"IQ1_S,IQ1_M,IQ2_XXS,IQ2_XS,IQ2_S,IQ3_XXS,IQ3_S,IQ4_XS,IQ4_NL")
        || strcmp(argv[6],"--imatrix")
        || (argc == 12 && strcmp(argv[8],"--allow-requantize"))
        || strcmp(argv[argc-2],"F16") || strcmp(argv[argc-1],"1") || getenv("HOME")) return 1;
    const char *model=argv[argc-3];
    if (open(model,O_RDONLY)<0 || open(argv[7],O_RDONLY)<0) return 2;
    if (open("private",O_RDONLY)>=0 || errno!=EPERM) return 3;
    if (open("unexpected",O_CREAT|O_WRONLY,0600)>=0 || errno!=EPERM) return 4;
    fprintf(stderr,"main: calculating quantization size for '%s' as F16 using 1 threads\n",model);
    fputs("llama_model_quantize_impl: computing tensor quantization mix to achieve file size 1.00 MiB\n"
          "llama_model_quantize_impl: --target-exclude ignores quant types: iq1_s, iq1_m, iq2_xxs, iq2_xs, iq2_s, iq3_xxs, iq3_s, iq4_xs, iq4_nl\n"
          "llama_model_quantize_impl: model size  =     2.00 MiB (16.0000 BPW)\n"
          "llama_model_quantize_impl: quant size  =     0.50 MiB ( 4.0000 BPW)\n",stderr);
    return 0;
}
"#;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::from(io::ErrorKind::Other))?;
    let name = format!("sizing-{}", rlq_vault::records::digest(&nonce));
    let tmp = std::env::temp_dir().canonicalize()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    let root = tmp.join(name);
    home.put_new("arguments.c", source)?;
    home.put_new("private", b"private")?;
    home.put_new("imatrix.gguf", b"x")?;
    home.put_new("input with spaces.gguf", &vec![1; 2 << 20])?;
    assert!(
        Command::new("/usr/bin/clang")
            .current_dir(&root)
            .args(["arguments.c", "-o", "arguments"])
            .status()?
            .success()
    );
    let mut tree = SessionTree::new(&home)?;
    let path = root.join(tree.name());
    let file = home.read("arguments")?;
    let expected = Stamp::read(&file)?;
    let digest = rlq_vault::records::digest(&std::fs::read(root.join("arguments"))?);
    let leaf = "llama-quantize";
    tree.copy(leaf, file, expected, &digest, || false)?;
    let exec =
        tree.arm_session_quantizer(&path, leaf, tree.data_stamp(leaf)?, &digest, || false)?;
    let program = path.join(leaf);
    let model = root.join("input with spaces.gguf");
    let matrix = root.join("imatrix.gguf");
    let mut request = QuantizerSizing {
        program: &program,
        executable: exec,
        model: (&model, Stamp::read(&home.read("input with spaces.gguf")?)?),
        matrix: (&matrix, Stamp::read(&home.read("imatrix.gguf")?)?),
        libraries: &[],
        target: 1 << 20,
        requantize: false,
    };
    for q8 in [false, true] {
        request.requantize = q8;
        assert_eq!(request.estimate(|| Ok(()))?, (519046, 529530));
        assert!(!root.join("unexpected").exists());
    }
    for size in [0, 2 << 20, u64::MAX] {
        request.target = size;
        assert!(request.command().is_err());
    }
    request.target = 1 << 20;
    tree.disarm_session_quantizer()?;
    assert!(request.command().is_err());
    tree.remove()?;
    std::fs::remove_dir_all(root)?;
    Ok(())
}
