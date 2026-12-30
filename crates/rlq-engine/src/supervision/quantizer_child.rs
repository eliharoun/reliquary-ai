//! Drain only the sandboxed sizing command's diagnostics. The caller owns
//! the trusted command, environment, sandbox profile and working directory.
use super::*;
use rustix::fs::{OFlags, fcntl_setfl};
use std::io::Read;

const LIMIT: usize = 16 << 20;
const TICK: Duration = Duration::from_millis(5);

struct SizingChild {
    child: Child,
    group: Pid,
    reaped: bool,
}

// Darwin can deny the group signal as the leader exits, before its exit
// status is waitable. Retry only the non-reaping observation. A denial
// without a witnessed exit must remain a cleanup error.
fn exited_after_denial(
    mut observe: impl FnMut() -> Result<bool, Errno>,
    mut retry: impl FnMut() -> bool,
) -> bool {
    loop {
        match observe() {
            Ok(true) => return true,
            Ok(false) | Err(Errno::INTR) if retry() => (),
            _ => return false,
        }
    }
}

impl SizingChild {
    fn stop(&mut self) -> io::Result<()> {
        // The leader is still ours (including after a successful waitid).
        // Never signal this numeric group again once the leader is reaped.
        let start = Instant::now();
        let signal = match process::kill_process_group(self.group, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(Errno::PERM)
                if exited_after_denial(
                    || {
                        process::waitid(
                            WaitId::Pid(self.group),
                            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
                        )
                        .map(|status| status.is_some())
                    },
                    || {
                        if start.elapsed() >= Duration::from_secs(2) {
                            return false;
                        }
                        std::thread::sleep(TICK);
                        start.elapsed() < Duration::from_secs(2)
                    },
                ) =>
            {
                Ok(())
            }
            Err(e) => {
                let _ = self.child.kill();
                Err(e)
            }
        };
        while self.child.try_wait()?.is_none() {
            if start.elapsed() >= Duration::from_secs(2) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(TICK);
        }
        self.reaped = true;
        signal?;
        while !group_gone(
            process::test_kill_process_group(self.group),
            start.elapsed(),
        )? {
            std::thread::sleep(TICK);
        }
        Ok(())
    }
}

impl Drop for SizingChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.stop();
        }
    }
}

pub(super) fn capture(
    cmd: &mut Command,
    timeout: Duration,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let start = Instant::now();
    let mut live = || -> io::Result<()> {
        check()?;
        if start.elapsed() >= timeout {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    };
    if !std::path::Path::new(cmd.get_program()).is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    live()?;
    probe::bounded_descriptors()?;
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let mut run = SizingChild {
        group: Pid::from_child(&child),
        child,
        reaped: false,
    };
    let result = (|| -> io::Result<Vec<u8>> {
        let mut pipe = run.child.stderr.take().ok_or(io::ErrorKind::BrokenPipe)?;
        fcntl_setfl(&pipe, OFlags::NONBLOCK)?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(LIMIT)
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        let mut buf = [0; 16384];
        loop {
            live()?;
            match pipe.read(&mut buf) {
                Ok(0) => {
                    // Closing stderr alone is not success. Observe exit without
                    // releasing the process group ID until cleanup.
                    match process::waitid(
                        WaitId::Pid(run.group),
                        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
                    ) {
                        Ok(Some(status)) if status.exit_status() == Some(0) => return Ok(output),
                        Ok(Some(_)) => return Err(io::ErrorKind::PermissionDenied.into()),
                        Ok(None) => std::thread::sleep(TICK),
                        Err(Errno::INTR) => continue,
                        Err(e) => return Err(e.into()),
                    }
                }
                Ok(n) => {
                    if output.len() + n > LIMIT {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    output.extend_from_slice(buf.get(..n).ok_or(io::ErrorKind::InvalidData)?);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    let mut fds = [PollFd::new(&pipe, PollFlags::IN)];
                    let delay = Timespec {
                        tv_sec: 0,
                        tv_nsec: 5_000_000,
                    };
                    match poll(&mut fds, Some(&delay)) {
                        Ok(_) | Err(Errno::INTR) => (),
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(e) => return Err(e),
            }
        }
    })();
    run.stop()?;
    let output = result?;
    live()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn signal_denial_requires_a_witnessed_exit() {
        let mut observations = [Ok(false), Err(Errno::INTR), Ok(true)].into_iter();
        let mut retries = 0;
        assert!(exited_after_denial(
            || observations.next().ok_or(Errno::INVAL)?,
            || {
                retries += 1;
                retries <= 2
            }
        ));
        assert_eq!(retries, 2);
        for pending in [Ok(false), Err(Errno::INTR)] {
            assert!(!exited_after_denial(|| pending, || false));
        }
        assert!(!exited_after_denial(
            || Err(Errno::CHILD),
            || panic!("lost ownership of the child")
        ));
    }

    #[test]
    #[ignore = "private re-exec for bounded diagnostic capture"]
    fn writer() -> io::Result<()> {
        let Some(mode) = std::env::var_os("RLQ_TEST_SIZE_PIPE") else {
            return Ok(());
        };
        assert_eq!(io::stdin().read(&mut [0])?, 0);
        io::stdout().write_all(b"not part of diagnostics")?;
        let mut output = io::stderr().lock();
        let block = [b'x'; 8192];
        for _ in 0..LIMIT / block.len() {
            output.write_all(&block)?;
        }
        if mode == "excess" {
            output.write_all(b"!")?;
        }
        Ok(())
    }

    #[test]
    fn bounded_stderr_only() -> io::Result<()> {
        let fixture = |mode: &str| {
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.env_clear().env("RLQ_TEST_SIZE_PIPE", mode).args([
                "--ignored",
                "--exact",
                "supervision::quantizer_child::tests::writer",
                "--nocapture",
            ]);
            capture(&mut cmd, Duration::from_secs(15), || Ok(()))
        };
        let bytes = fixture("exact")?;
        assert_eq!(bytes.len(), LIMIT);
        assert!(bytes.iter().all(|b| *b == b'x'));
        drop(bytes);
        assert_eq!(
            fixture("excess").err().map(|e| e.kind()),
            Some(io::ErrorKind::InvalidData)
        );
        Ok(())
    }

    #[test]
    fn requires_clean_exit_and_live_authority() {
        let deadline = Duration::from_secs(5);
        let mut invalid = Command::new("/usr/bin/false");
        assert!(matches!(capture(invalid.env_clear(), deadline, || Ok(())),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied));
        let mut sleeper = Command::new("/bin/sleep");
        sleeper.env_clear().arg("10");
        let result = capture(&mut sleeper, Duration::from_millis(100), || Ok(()));
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::TimedOut));
        let mut calls = 0;
        let result = capture(&mut sleeper, deadline, || {
            calls += 1;
            if calls >= 3 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::Interrupted));
        assert_eq!(calls, 3);
    }
}
