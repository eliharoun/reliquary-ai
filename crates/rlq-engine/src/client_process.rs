//! One preconfigured, trusted sandbox command. The caller owns identity,
//! environment and descriptor checks. Prompts travel only over the pipe.
use rustix::{
    fs::{OFlags, fcntl_setfl},
    io::Errno,
    process::{self, Pid, Signal, WaitId, WaitIdOptions},
};
use std::{
    io::{self, ErrorKind, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const OUTPUT_LIMIT: usize = 1 << 20;
const TICK: Duration = Duration::from_millis(10);

struct Group {
    child: Child,
    pid: Pid,
    reaped: bool,
}

impl Group {
    // Observe the exit without freeing the process group ID before cleanup.
    fn exited(&self) -> io::Result<Option<bool>> {
        match process::waitid(
            WaitId::Pid(self.pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        ) {
            Ok(status) => Ok(status.map(|s| s.exit_status() == Some(0))),
            Err(Errno::INTR) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn stop(&mut self) -> io::Result<()> {
        let started = Instant::now();
        let signal = match process::kill_process_group(self.pid, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            // Darwin may reject the signal if the leader is already dead.
            // Still require the entire group to disappear below.
            Err(Errno::PERM) if matches!(self.exited(), Ok(Some(_))) => Ok(()),
            Err(e) => {
                let _ = self.child.kill();
                Err(e)
            }
        };
        while self.child.try_wait()?.is_none() {
            if started.elapsed() >= Duration::from_secs(2) {
                return Err(ErrorKind::TimedOut.into());
            }
            std::thread::sleep(TICK);
        }
        self.reaped = true;
        signal?;
        loop {
            match process::test_kill_process_group(self.pid) {
                Err(Errno::SRCH) => return Ok(()),
                Ok(()) | Err(Errno::PERM) if started.elapsed() < Duration::from_secs(2) => {
                    std::thread::sleep(TICK);
                }
                Ok(()) => return Err(ErrorKind::TimedOut.into()),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.stop();
        }
    }
}

pub(crate) fn run(
    command: Command,
    prompt: &str,
    secret: &str,
    live: &dyn Fn() -> bool,
) -> io::Result<String> {
    // Never forward child output, command details or credentials in errors.
    run_for(command, prompt, secret, live, Duration::from_secs(120))
        .map_err(|error| error.kind().into())
}

fn run_for(
    mut command: Command,
    prompt: &str,
    secret: &str,
    live: &dyn Fn() -> bool,
    timeout: Duration,
) -> io::Result<String> {
    let start = Instant::now();
    let check = || -> io::Result<()> {
        if !live() {
            return Err(ErrorKind::Interrupted.into());
        }
        if start.elapsed() >= timeout {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    };
    if !Path::new(command.get_program()).is_absolute()
        || secret.is_empty()
        || prompt.contains(secret)
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    check()?;
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let mut group = Group {
        pid: Pid::from_child(&child),
        child,
        reaped: false,
    };
    drop(command);
    let result = pump(&mut group, prompt.as_bytes(), &check);
    group.stop()?;
    let output = result?;
    check()?;
    let raw = std::str::from_utf8(&output).map_err(|_| ErrorKind::InvalidData)?;
    if raw.trim().is_empty()
        || raw.contains(secret)
        || raw.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(raw.trim().to_owned())
}

fn pump(
    group: &mut Group,
    mut prompt: &[u8],
    check: &dyn Fn() -> io::Result<()>,
) -> io::Result<Zeroizing<Vec<u8>>> {
    let input = group.child.stdin.take().ok_or(ErrorKind::BrokenPipe)?;
    let mut output = group.child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;
    fcntl_setfl(&input, OFlags::NONBLOCK)?;
    fcntl_setfl(&output, OFlags::NONBLOCK)?;
    let mut input = Some(input);
    let mut bytes = Zeroizing::new(Vec::new());
    bytes
        .try_reserve_exact(OUTPUT_LIMIT)
        .map_err(|_| ErrorKind::OutOfMemory)?;
    let mut block = Zeroizing::new([0u8; 16384]);
    loop {
        check()?;
        // Drain output while sending the prompt. A client may fill its
        // stdout pipe before it starts reading stdin.
        let mut progress = false;
        if !prompt.is_empty() {
            match input.as_mut().ok_or(ErrorKind::BrokenPipe)?.write(prompt) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => {
                    prompt = prompt.get(n..).ok_or(ErrorKind::InvalidData)?;
                    progress = true;
                }
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
                Err(e) => return Err(e),
            }
        }
        if prompt.is_empty() {
            drop(input.take());
        }
        match output.read(block.as_mut_slice()) {
            Ok(0) => match group.exited()? {
                Some(true) if prompt.is_empty() => return Ok(bytes),
                Some(_) => return Err(ErrorKind::PermissionDenied.into()),
                None => {}
            },
            Ok(n) => {
                if n > OUTPUT_LIMIT - bytes.len() {
                    return Err(ErrorKind::InvalidData.into());
                }
                bytes.extend_from_slice(block.get(..n).ok_or(ErrorKind::InvalidData)?);
                progress = true;
            }
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(e) => return Err(e),
        }
        if !progress {
            std::thread::sleep(TICK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const SECRET: &str = "private-fixture-credential";
    const MODE: &str = "RLQ_TEST_CLIENT_PIPE";

    fn utility(program: &str) -> Command {
        let mut command = Command::new(program);
        command.env_clear();
        command
    }

    #[test]
    #[ignore = "private re-exec of the inert pipe fixture"]
    fn writer() -> io::Result<()> {
        let Ok(mode) = std::env::var(MODE) else {
            return Ok(());
        };
        let mut out = io::stdout().lock();
        writeln!(io::stderr(), "{SECRET}")?;
        match mode.as_str() {
            "duplex" => {
                out.write_all(&vec![b'x'; OUTPUT_LIMIT / 2])?;
                out.flush()?;
                let mut input = String::new();
                io::stdin().read_to_string(&mut input)?;
                assert!(input == "p".repeat(OUTPUT_LIMIT / 2));
                writeln!(out, "fixture-ok")?;
            }
            "leak" => {
                out.write_all(b"private-fixture-")?;
                out.flush()?;
                std::thread::sleep(Duration::from_millis(50));
                out.write_all(b"credential")?;
            }
            "invalid" => out.write_all(&[255])?,
            "failed" => {
                out.write_all(b"apparent success")?;
                out.flush()?;
                std::process::exit(1);
            }
            _ => return Err(ErrorKind::InvalidInput.into()),
        }
        Ok(())
    }

    fn fixture(mode: &str) -> io::Result<Command> {
        let mut command = Command::new(std::env::current_exe()?);
        command.env_clear().env(MODE, mode).args([
            "--ignored",
            "--exact",
            "client_process::tests::writer",
            "--nocapture",
        ]);
        Ok(command)
    }

    #[test]
    fn bounded_duplex_stdio() -> io::Result<()> {
        let input = "p".repeat(OUTPUT_LIMIT / 2);
        let result = run(fixture("duplex")?, &input, SECRET, &|| true)?;
        assert!(result.contains("fixture-ok") && !result.contains(SECRET));
        let cat = |text: &str| run(utility("/bin/cat"), text, SECRET, &|| true);
        assert_eq!(cat(" α\nβ\tγ\n")?, "α\nβ\tγ");
        assert_eq!(cat(&"z".repeat(OUTPUT_LIMIT))?.len(), OUTPUT_LIMIT);
        for text in [
            "",
            " \n\t ",
            "a\u{1b}b",
            "a\u{202e}b",
            &"x".repeat(OUTPUT_LIMIT + 1),
        ] {
            assert!(cat(text).is_err_and(|e| e.kind() == ErrorKind::InvalidData));
        }
        Ok(())
    }

    #[test]
    fn rejects_sensitive_or_unconfirmed_output() -> io::Result<()> {
        for mode in ["leak", "invalid", "failed"] {
            let error = run(fixture(mode)?, "", SECRET, &|| true)
                .err()
                .ok_or(ErrorKind::InvalidData)?;
            assert_eq!(
                error.kind(),
                if mode == "failed" {
                    ErrorKind::PermissionDenied
                } else {
                    ErrorKind::InvalidData
                }
            );
            assert!(!format!("{error:?}").contains(SECRET));
        }
        assert!(run(utility("/bin/cat"), SECRET, SECRET, &|| true).is_err());
        assert!(run(utility("cat"), "text", SECRET, &|| true).is_err());
        Ok(())
    }

    #[test]
    fn timeout_and_revocation_interrupt_a_full_pipe() {
        let sleep = || {
            let mut command = utility("/bin/sleep");
            command.arg("20");
            command
        };
        let blocked = "x".repeat(OUTPUT_LIMIT);
        let start = Instant::now();
        let deadline = Duration::from_millis(100);
        assert!(
            run_for(sleep(), &blocked, SECRET, &|| true, deadline)
                .is_err_and(|e| e.kind() == ErrorKind::TimedOut)
        );
        let calls = Cell::new(0);
        let alive = || {
            calls.set(calls.get() + 1);
            calls.get() < 4
        };
        assert!(
            run(sleep(), &blocked, SECRET, &alive)
                .is_err_and(|e| e.kind() == ErrorKind::Interrupted)
        );
        assert_eq!(calls.get(), 4);
        assert!(start.elapsed() < Duration::from_secs(8));
    }
}
