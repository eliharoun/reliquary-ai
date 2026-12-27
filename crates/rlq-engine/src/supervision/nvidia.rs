//! Fixed system utility only. No search path, shell, model or vault argument.
use super::*;
use rustix::fs::{OFlags, fcntl_setfl};
use std::io::Read;

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;
const LIMIT: usize = 16 * 1024;

fn trusted(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o6022 == 0 && mode & 0o001 != 0
}

fn verify(mut source: impl Read, size: u64, hash: &str) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    if !(64..=64 * 1024 * 1024).contains(&size) {
        return Err(DENY.into());
    }
    let mut header = [0; 20];
    source.read_exact(&mut header)?;
    let machine = if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "aarch64") {
        183
    } else {
        return Err(DENY.into());
    };
    if !header.starts_with(b"\x7fELF\x02\x01\x01") || !header.ends_with(&[machine, 0]) {
        return Err(DENY.into());
    }
    let mut h = Sha256::new();
    h.update(header);
    let mut count = 20;
    let mut buf = [0; 8192];
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > size {
            return Err(DENY.into());
        }
        h.update(buf.get(..n).ok_or(DENY)?);
    }
    if count != size || rlq_vault::records::hex_digest(h.finalize().into()) != hash {
        return Err(DENY.into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub struct Nvidia(std::fs::File);

#[cfg(target_os = "linux")]
impl Nvidia {
    pub fn open(hash: &str) -> io::Result<Self> {
        use rustix::fs::{self, Mode};
        use std::os::unix::fs::MetadataExt;
        if process::getuid().is_root()
            || process::getuid() != process::geteuid()
            || process::getgid() != process::getegid()
        {
            return Err(DENY.into());
        }
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let mut dir = fs::open("/", flags | OFlags::DIRECTORY, Mode::empty())?;
        for part in [Some("usr"), Some("bin"), None] {
            let meta = fs::fstat(&dir)?;
            if !trusted(meta.st_uid, meta.st_mode) {
                return Err(DENY.into());
            }
            let Some(part) = part else { break };
            dir = fs::openat(&dir, part, flags | OFlags::DIRECTORY, Mode::empty())?;
        }
        let file = std::fs::File::from(fs::openat(&dir, "nvidia-smi", flags, Mode::empty())?);
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 || !trusted(m.uid(), m.mode()) {
            return Err(DENY.into());
        }
        verify(&file, m.len(), hash)?;
        Ok(Self(file))
    }

    pub fn identity(&self) -> io::Result<(u64, u64, i64, i64)> {
        use std::os::unix::fs::MetadataExt;
        let m = self.0.metadata()?;
        Ok((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
    }

    pub fn query(self) -> io::Result<Vec<u8>> {
        use std::os::fd::AsRawFd;
        std::thread::Builder::new()
            .spawn(move || {
                let dir = std::fs::File::open("/proc/self/fd")?;
                if rustix::fs::fstatfs(&dir)?.f_type != rustix::fs::PROC_SUPER_MAGIC {
                    return Err(DENY.into());
                }
                // Reject any additional channel that would survive exec.
                for entry in std::fs::read_dir("/proc/self/fd")? {
                    let fd = entry?
                        .file_name()
                        .to_str()
                        .ok_or(DENY)?
                        .parse::<u32>()
                        .map_err(|_| DENY)?;
                    if fd <= 2 {
                        continue;
                    }
                    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))?;
                    let flags = info
                        .lines()
                        .find_map(|line| line.strip_prefix("flags:"))
                        .ok_or(DENY)?;
                    if u32::from_str_radix(flags.trim(), 8).map_err(|_| DENY)?
                        & OFlags::CLOEXEC.bits()
                        == 0
                    {
                        return Err(DENY.into());
                    }
                }
                if !matches!(
                    landlock::restrict()?,
                    crate::isolation::Method::LandlockTcpUdp
                ) {
                    return Err(DENY.into());
                }
                let mut cmd = Command::new(format!("/proc/self/fd/{}", self.0.as_raw_fd()));
                cmd.arg0("/usr/bin/nvidia-smi").args([
                    "--query-gpu=index,memory.total,memory.free",
                    "--format=csv,noheader,nounits",
                ]);
                capture(cmd, Duration::from_secs(5))
            })?
            .join()
            .map_err(|_| DENY)?
    }
}

struct Query(Child);
impl Drop for Query {
    fn drop(&mut self) {
        if let Some(group) = Pid::from_raw(self.0.id() as i32) {
            let _ = process::kill_process_group(group, Signal::KILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn capture(mut cmd: Command, timeout: Duration) -> io::Result<Vec<u8>> {
    let start = Instant::now();
    let mut child = Query(
        cmd.current_dir("/")
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?,
    );
    let mut stdout = child.0.stdout.take().ok_or(DENY)?;
    let mut stderr = child.0.stderr.take().ok_or(DENY)?;
    fcntl_setfl(&stdout, OFlags::NONBLOCK)?;
    fcntl_setfl(&stderr, OFlags::NONBLOCK)?;
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        if start.elapsed() >= timeout {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match stdout.read(&mut buf) {
            Ok(0) => {
                let pid = Pid::from_raw(child.0.id() as i32).ok_or(DENY)?;
                if let Some(status) = process::waitid(
                    WaitId::Pid(pid),
                    WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
                )? {
                    if status.exit_status() != Some(0) || !matches!(stderr.read(&mut [0]), Ok(0)) {
                        return Err(DENY.into());
                    }
                    return Ok(bytes);
                }
            }
            Ok(n) => {
                if bytes.len() + n > LIMIT {
                    return Err(DENY.into());
                }
                bytes.extend_from_slice(buf.get(..n).ok_or(DENY)?);
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn pin_requires_a_bounded_native_image_and_system_owner() {
    assert!(trusted(0, 0o755));
    assert!(!trusted(1, 0o755));
    for mode in [0o6755, 0o775, 0o757, 0o644] {
        assert!(!trusted(0, mode))
    }
    let mut image = Vec::from(b"\x7fELF\x02\x01\x01".as_slice());
    image.resize(18, 0);
    image.push(if cfg!(target_arch = "x86_64") {
        62
    } else {
        183
    });
    image.resize(64, 0);
    let hash = rlq_vault::records::digest(&image);
    assert!(verify(image.as_slice(), 64, &hash).is_ok());
    assert!(verify(image.as_slice(), 65, &hash).is_err());
    image.push(0);
    assert!(verify(image.as_slice(), 65, &hash).is_err());
    assert!(verify(image.as_slice(), 64, &hash).is_err());
}

#[test]
fn query_requires_clean_bounded_exit() -> io::Result<()> {
    let run = |path, args: &[&str], ms| {
        let mut cmd = Command::new(path);
        cmd.args(args);
        capture(cmd, Duration::from_millis(ms))
    };
    assert_eq!(run("/bin/echo", &["0, 8, 7"], 1500)?, b"0, 8, 7\n");
    assert!(run("/bin/ls", &["/nonexistent-rlq-query"], 1500).is_err());
    assert!(run("/usr/bin/false", &[], 1500).is_err());
    assert!(run("/usr/bin/yes", &[], 1500).is_err());
    assert_eq!(
        run("/bin/sleep", &["3"], 50).err().map(|e| e.kind()),
        Some(io::ErrorKind::TimedOut)
    );
    Ok(())
}
