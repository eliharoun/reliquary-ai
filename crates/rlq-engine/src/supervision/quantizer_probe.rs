//! Exercise the read-only sizing boundary with the application worker alone.
use super::*;
use rlq_vault::fsx::DiagnosticSession;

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
    network_probe_exit()
}

pub(crate) fn check_quantizer(check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    run(include_str!("quantizer.sb"), check)
}

fn run(policy: &str, mut check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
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
    cmd.arg("-p").arg(policy).arg(worker);
    #[cfg(test)]
    cmd.args([
        "--ignored",
        "--exact",
        "supervision::probe::quantizer::worker",
        "--nocapture",
    ]);
    #[cfg(not(test))]
    cmd.arg("--quantizer-isolation-probe");
    exercise(cmd, &cwd, work.identity(), false, true, || {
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
        assert!(run(&format!("{policy}\n{extra}"), || Ok(())).is_err());
    }
    Ok(())
}
