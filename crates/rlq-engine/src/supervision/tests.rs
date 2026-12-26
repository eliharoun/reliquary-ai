//! Only this test executable is ever started. Children time out even if a test fails.
use super::*;
use rlq_vault::fsx::Directory;
use std::{env, fs, io::Write, path::Path, process::Stdio};

type Test = Result<(), Box<dyn std::error::Error>>;
fn fixture(name: &str) -> io::Result<Command> {
    let mut cmd = Command::new(env::current_exe()?);
    cmd.env_clear().args([
        "--ignored",
        "--exact",
        &format!("supervision::tests::{name}"),
        "--nocapture",
    ]);
    Ok(cmd)
}
fn until(mut condition: impl FnMut() -> bool) -> io::Result<()> {
    let start = Instant::now();
    while !condition() {
        if start.elapsed() > Duration::from_secs(4) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
#[ignore = "private subprocess for process-tree tests"]
fn descendant() -> Test {
    if !Path::new("../watch-fixture").is_file() {
        return Ok(());
    }
    assert_eq!(env::var_os("HF_TOKEN"), None);
    let cwd = Directory::absolute(&env::current_dir()?)?;
    cwd.put_new("descendant", std::process::id().to_string().as_bytes())?;
    std::thread::sleep(Duration::from_secs(12));
    Ok(())
}
#[test]
#[ignore = "private subprocess for process-tree tests"]
fn leader() -> Test {
    if !Path::new("../watch-fixture").is_file() {
        return Ok(());
    }
    for key in ["HF_TOKEN", "HTTPS_PROXY", "HOME", "RUST_LOG"] {
        assert!(env::var_os(key).is_none())
    }
    assert_eq!(rustix::process::getpgrp(), rustix::process::getpid());
    let args = env::args_os().collect::<Vec<_>>();
    let [.., flag, key_path] = args.as_slice() else {
        return Err("missing key".into());
    };
    assert_eq!(flag, "--api-key-file");
    let file = Path::new(key_path);
    assert_eq!(
        file.parent(),
        Some(env::current_dir()?.with_file_name("keys").as_path())
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
    let key = zeroize::Zeroizing::new(fs::read_to_string(file)?);
    assert!(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(
        args.iter()
            .all(|arg| !arg.to_string_lossy().contains(key.as_str()))
    );
    assert!(env::vars_os().all(|(_, v)| !v.to_string_lossy().contains(key.as_str())));
    let cwd = Directory::absolute(&env::current_dir()?)?;
    assert!(cwd.entries()?.is_empty());
    cwd.put_new("leader", std::process::id().to_string().as_bytes())?;
    let mut child = fixture("descendant")?.spawn()?;
    until(|| Path::new("descendant").exists())?;
    if !Path::new("../exit").exists() {
        child.wait()?;
    }
    Ok(())
}
#[test]
#[ignore = "private subprocess for process-tree tests"]
fn watcher() -> Test {
    if !Path::new("watch-fixture").is_file() {
        return Ok(());
    }
    let parent = env::var("OWNER")?.parse()?;
    let cwd = env::current_dir()?.join("private");
    let expected = Directory::absolute(&cwd)?.identity();
    let mut spec = Launch {
        program: env::current_exe()?,
        arguments: vec![
            "--ignored".into(),
            "--exact".into(),
            "supervision::tests::leader".into(),
            "--".into(),
        ],
        keys: Directory::absolute(&cwd.with_file_name("keys"))?.identity(),
        key: zeroize::Zeroizing::new(crate::gateway::secret().map_err(|_| "entropy")?),
        cwd,
        expected,
    };
    assert!(Watcher::arm(0).is_err());
    let watcher = Watcher::arm(parent)?;
    if Path::new("extra").exists() {
        let _unrelated = fs::File::open("extra")?;
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("missing").exists() {
        spec.program = env::current_dir()?.join("nonexistent");
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::NotFound));
        return Ok(());
    }
    let mut job = watcher.spawn(spec)?;
    if Path::new("replace").exists() {
        until(|| Path::new("swapped").exists())?;
        assert!(job.tick().is_err());
        assert!(job.stop().is_err());
        Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"Refused")?;
        return Ok(());
    }
    if Path::new("drop").exists() {
        until(|| Path::new("private/descendant").exists())?;
        drop(job);
        Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"Dropped")?;
        return Ok(());
    }
    loop {
        if let Some(reason) = job.tick()? {
            job.stop()?;
            job.stop()?;
            Directory::absolute(&env::current_dir()?)?
                .put_new("stopped", format!("{reason:?}").as_bytes())?;
            return Ok(());
        }
    }
}
fn start(path: &Path) -> io::Result<Child> {
    fixture("watcher")?
        .current_dir(path)
        .env("OWNER", std::process::id().to_string())
        .env("HF_TOKEN", "fixture-only")
        .env("HTTPS_PROXY", "fixture-only")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
}
#[test]
#[ignore = "private subprocess for process-tree tests"]
fn owner() -> Test {
    if !Path::new("watch-fixture").is_file() {
        return Ok(());
    }
    let path = env::current_dir()?;
    let mut child = start(&path)?;
    until(|| {
        path.join("private/descendant").exists() || child.try_wait().ok().flatten().is_some()
    })?;
    // No destructors or graceful cancellation in the owner.
    std::process::exit(37)
}
#[test]
fn f25_orphan_prevention() -> Test {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::from(io::ErrorKind::Other))?;
    let tmp = env::temp_dir().canonicalize()?;
    let name = rlq_vault::records::digest(&nonce);
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    for (mode, expected) in [
        ("cancel", "Cancelled"),
        ("replace", "Refused"),
        ("exit", "Exited"),
        ("drop", "Dropped"),
        ("extra", "Refused"),
        ("missing", "Refused"),
        ("crash", "OwnerLost"),
    ] {
        let dir = root.mkdir(mode)?;
        dir.put_new("watch-fixture", b"fixture")?;
        let path = tmp.join(&name).join(mode);
        dir.mkdir("private")?;
        let keys = dir.mkdir("keys")?;
        if matches!(mode, "exit" | "extra" | "drop" | "replace" | "missing") {
            dir.put_new(mode, b"flag")?;
        }
        if mode == "crash" {
            let mut owner = fixture("owner")?
                .current_dir(&path)
                .stdout(Stdio::null())
                .spawn()?;
            assert_eq!(owner.wait()?.code(), Some(37));
        } else {
            let mut job = start(&path)?;
            if mode == "replace" {
                until(|| path.join("private/descendant").exists())?;
                let entries = keys.entries()?;
                let [(name, _)] = entries.as_slice() else {
                    return Err("missing key".into());
                };
                fs::remove_file(path.join("keys").join(name))?;
                keys.put_new(name, b"preserve")?;
                dir.put_new("swapped", b"flag")?;
            }
            if mode == "cancel" {
                until(|| path.join("private/descendant").exists())?;
                job.stdin
                    .as_mut()
                    .ok_or(io::Error::from(io::ErrorKind::BrokenPipe))?
                    .write_all(b"x")?;
            }
            until(|| job.try_wait().ok().flatten().is_some())?;
            assert!(job.wait()?.success());
        }
        if mode == "crash" {
            until(|| path.join("stopped").exists())?;
        }
        if mode == "replace" {
            let entries = keys.entries()?;
            let [(name, _)] = entries.as_slice() else {
                return Err("missing replacement".into());
            };
            assert_eq!(fs::read(path.join("keys").join(name))?, b"preserve");
        } else {
            assert!(keys.entries()?.is_empty());
        }
        if matches!(mode, "extra" | "missing") {
            assert!(dir.child("private")?.entries()?.is_empty());
            continue;
        }
        until(|| path.join("stopped").exists())?;
        assert_eq!(fs::read_to_string(path.join("stopped"))?, expected);
        for marker in ["leader", "descendant"] {
            let pid =
                Pid::from_raw(fs::read_to_string(path.join("private").join(marker))?.parse()?)
                    .ok_or(io::Error::from(io::ErrorKind::InvalidData))?;
            assert_eq!(rustix::process::test_kill_process(pid), Err(Errno::SRCH));
        }
    }
    fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}
