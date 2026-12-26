//! One fixed import. No inherited configuration or access to a model repository.
use super::*;
use crate::provider::{Mode, tested_cli};
use rlq_vault::fsx::SessionTree;
use std::path::Path;

const BIN: &str = "/Applications/Ollama.app/Contents/Resources/ollama";
const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

/// A probe can only report whether exec closed the parent's descriptors.
#[doc(hidden)]
pub fn import_probe_exit() -> u8 {
    if probe::no_inherited_channels().is_ok() {
        73
    } else {
        1
    }
}

fn channels() -> io::Result<()> {
    let worker = rlq_vault::fsx::trusted_worker_path().map_err(|_| DENY)?;
    probe::bounded_descriptors()?;
    let mut child = Command::new(worker)
        .arg("--import-channel-probe")
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.code() == Some(73) => return Ok(()),
            Ok(Some(_)) => return Err(DENY.into()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                child.wait()?;
                return Err(DENY.into());
            }
        }
    }
}

pub fn import(
    tree: &SessionTree,
    work: &Path,
    id: &str,
    port: u16,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    rlq_vault::records::id(id).map_err(|_| DENY)?;
    if port != 11434 && port < 49152 {
        return Err(DENY.into());
    }
    let verify = || {
        tree.verify_ollama(work).map_err(|_| DENY)?;
        check()
    };
    verify()?;
    channels()?;
    if tested_cli(Mode::Ollama) != Some("0.35.1") {
        return Err(DENY.into());
    }
    let policy = include_str!("ollama.sb").replace("PORT_NUMBER", &port.to_string());
    let mut param = OsString::from("ROOT=");
    param.push(work);
    probe::bounded_descriptors()?;
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-D")
        .arg(param)
        .args([
            "-p",
            &policy,
            BIN,
            "create",
            &format!("reliquary/{id}"),
            "-f",
            "Modelfile",
        ])
        .current_dir(work)
        .env_clear()
        .env("HOME", work)
        .env("TMPDIR", work)
        .env("OLLAMA_HOST", format!("127.0.0.1:{port}"))
        .env("OLLAMA_NO_CLOUD", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let end = Instant::now() + Duration::from_secs(1800);
    let result = (|| loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() || tested_cli(Mode::Ollama) != Some("0.35.1") {
                return Err(DENY.into());
            }
            return verify();
        }
        verify()?;
        if Instant::now() >= end {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(200));
    })();
    if result.is_err() {
        let _ = child.kill();
        child.wait()?;
    }
    result
}
