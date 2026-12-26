//! Unix watcher-side lifecycle. Run in a dedicated process with its own
//! process group. The owner holds the only writer of the stdin control pipe.
//! No launch constructor is exposed until release and loader checks can issue it.
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    process::{self, Pid, Signal, WaitId, WaitIdOptions},
};
use std::{
    ffi::OsString,
    io,
    os::unix::{fs::FileTypeExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub struct Launch {
    program: PathBuf,
    arguments: Vec<OsString>,
    cwd: PathBuf,
    expected: rlq_vault::fsx::Object,
}
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    OwnerLost,
    Cancelled,
    Exited,
}

pub struct Watcher {
    owner: Pid,
    #[cfg(target_os = "linux")]
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Watcher {
    pub fn arm(expected: u32) -> io::Result<Self> {
        let owner = process::getppid()
            .filter(|pid| pid.as_raw_pid() as u32 == expected && !pid.is_init())
            .ok_or(io::ErrorKind::PermissionDenied)?;
        if process::getpgrp() != process::getpid()
            || !std::fs::metadata("/dev/fd/0")?.file_type().is_fifo()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(target_os = "linux")]
        let lost = {
            let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            signal_hook::flag::register(signal_hook::consts::SIGUSR1, flag.clone())?;
            process::set_parent_process_death_signal(Some(Signal::USR1))?;
            process::set_child_subreaper(Some(Pid::INIT))?;
            flag
        };
        let watch = Self {
            owner,
            #[cfg(target_os = "linux")]
            lost,
        };
        watch.check()?;
        Ok(watch)
    }
    fn lost(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        process::getppid() != Some(self.owner)
    }
    fn control(&self, ms: i64) -> io::Result<Option<End>> {
        if self.lost() {
            return Ok(Some(End::OwnerLost));
        }
        let input = io::stdin();
        let mut fds = [PollFd::new(&input, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: ms * 1_000_000,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) | Err(Errno::INTR) => (),
            Err(e) => return Err(e.into()),
        }
        let [fd] = fds;
        let events = fd.revents();
        Ok(if self.lost() || events.contains(PollFlags::HUP) {
            Some(End::OwnerLost)
        } else if !events.is_empty() {
            Some(End::Cancelled)
        } else {
            None
        })
    }
    fn check(&self) -> io::Result<()> {
        if self.control(0)?.is_some() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
    pub fn spawn(self, spec: Launch) -> io::Result<Job> {
        self.check()?;
        if !spec.program.is_absolute() || !spec.cwd.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // A dedicated watcher requires only standard I/O. Account for
        // the directory stream itself while its descriptor is still live.
        {
            use std::os::fd::AsRawFd;
            let directory = rustix::fs::Dir::new(std::fs::File::open("/dev/fd")?)?;
            let own = directory.fd()?.as_raw_fd().to_string();
            let mut expected = std::collections::BTreeSet::from(["0", "1", "2", own.as_str()]);
            for entry in directory {
                let item = entry?;
                let fd = item
                    .file_name()
                    .to_str()
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                if !matches!(fd, "." | "..") && !expected.remove(fd) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
            if !expected.is_empty() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        let cwd = rlq_vault::fsx::Directory::absolute(&spec.cwd)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        cwd.require_local_write()
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        if cwd.identity() != spec.expected
            || !cwd
                .entries()
                .map_err(|_| io::ErrorKind::PermissionDenied)?
                .is_empty()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.check()?;
        let child = Command::new(spec.program)
            .args(spec.arguments)
            .current_dir(&spec.cwd)
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let group = Pid::from_child(&child);
        let job = Job {
            watch: self,
            group,
            child: Some(child),
        };
        job.watch.check()?;
        if process::getpgid(Some(group))? != group
            || rlq_vault::fsx::Directory::absolute(&spec.cwd)
                .map_err(|_| io::ErrorKind::PermissionDenied)?
                .identity()
                != cwd.identity()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(job)
    }
}
pub struct Job {
    watch: Watcher,
    group: Pid,
    child: Option<Child>,
}
impl Job {
    pub fn pid(&self) -> u32 {
        self.group.as_raw_pid() as u32
    }
    // Never reap the leader until the group has been signalled. Its PID
    // must stay reserved even when it exits before its descendants.
    fn exited(&self) -> io::Result<bool> {
        loop {
            match process::waitid(
                WaitId::Pid(self.group),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            ) {
                Err(Errno::INTR) => continue,
                other => return Ok(other?.is_some()),
            }
        }
    }
    pub fn tick(&mut self) -> io::Result<Option<End>> {
        if self.child.is_none() {
            self.stop()?;
            return Ok(Some(End::Exited));
        }
        let reason = if self.exited()? {
            Some(End::Exited)
        } else {
            self.watch.control(40)?
        };
        if reason.is_some() {
            self.stop()?
        }
        Ok(reason)
    }
    pub fn stop(&mut self) -> io::Result<()> {
        let start = Instant::now();
        if self.child.is_some() {
            self.exited()?;
            match process::kill_process_group(self.group, Signal::KILL) {
                Ok(()) | Err(Errno::SRCH) => (),
                Err(e) => return Err(e.into()),
            }
            if let Some(child) = &mut self.child {
                while child.try_wait()?.is_none() {
                    if start.elapsed() >= Duration::from_secs(2) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                self.child = None;
            }
        }
        loop {
            #[cfg(target_os = "linux")]
            loop {
                match process::waitpgid(self.group, process::WaitOptions::NOHANG) {
                    Ok(Some(_)) | Err(Errno::INTR) => continue,
                    Ok(None) | Err(Errno::CHILD) => break,
                    Err(e) => return Err(e.into()),
                }
            }
            match process::test_kill_process_group(self.group) {
                Err(Errno::SRCH) => return Ok(()),
                Err(e) => return Err(e.into()),
                Ok(()) if start.elapsed() >= Duration::from_secs(2) => {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.stop();
        }
    }
}

#[cfg(test)]
mod tests;
