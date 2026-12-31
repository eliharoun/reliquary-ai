//! Test-only observations. Never use display metadata or stderr for launch.
use super::*;
use std::io::Read;

#[test]
fn reports_only_fixed_categories() {
    assert_eq!(
        category(b"Authority=(unavailable)\nTeamIdentifier=private\n"),
        "authority-unavailable"
    );
    assert_eq!(
        category(b"/private/file: invalid signature (code or signature have been modified)\n"),
        "invalid-signature"
    );
    assert_eq!(
        category(b"/private/file: code failed to satisfy specified code requirement(s)\n"),
        "requirement-failed"
    );
    assert_eq!(category(b"secret\xff"), "other");
    assert_eq!(category(b"unexpected Authority=(unavailable)"), "other");
}

fn category(data: &[u8]) -> &'static str {
    for line in data.split(|b| *b == b'\n') {
        if line == b"Authority=(unavailable)" {
            return "authority-unavailable";
        }
        if line.ends_with(b": invalid signature (code or signature have been modified)") {
            return "invalid-signature";
        }
        if line.ends_with(b": code failed to satisfy specified code requirement(s)") {
            return "requirement-failed";
        }
    }
    "other"
}

// Pinned test data only. After a bounded wait read at most 4 KiB from
// stderr. Excess output filling the pipe causes a timeout, never a retry.
type Observation = (&'static str, Option<i32>, &'static str);

fn observe(path: &Path, phase: &'static str, args: &[&str]) -> io::Result<Observation> {
    probe::bounded_descriptors()?;
    let mut image = OsString::from("RLQ_IMAGE=");
    image.push(path);
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-D")
        .arg(image)
        .args(["-p", include_str!("../signature.sb"), "/usr/bin/codesign"])
        .args(args)
        .arg(path)
        .env_clear()
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            result => {
                let _ = child.kill();
                child.wait()?;
                result?;
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    };
    let mut bytes = Vec::new();
    child
        .stderr
        .take()
        .ok_or(DENY)?
        .take(4096)
        .read_to_end(&mut bytes)?;
    Ok((phase, status.code(), category(&bytes)))
}

const VERIFY: [&str; 3] = ["--verify", "--strict", "--all-architectures"];

// Display otherwise defaults to the host slice while verification checks
// all slices. Observe each independently on the same unmodified image.
pub(super) fn slices(
    path: &Path,
    stable: impl Fn() -> io::Result<()>,
) -> io::Result<[Observation; 4]> {
    let check = |phase, arch, mode, option| {
        stable()?;
        let result = observe(path, phase, &[mode, option, "--architecture", arch]);
        stable()?;
        result
    };
    Ok([
        check("arm64-display", "arm64", "--display", "--verbose=4")?,
        check("arm64-verify", "arm64", "--verify", "--strict")?,
        check("x86_64-display", "x86_64", "--display", "--verbose=4")?,
        check("x86_64-verify", "x86_64", "--verify", "--strict")?,
    ])
}

// These observations must run independently of the designated check. The
// production verifier deliberately stops at the first failed requirement.
pub(super) fn controls(
    path: &Path,
    stable: impl Fn() -> io::Result<()>,
) -> io::Result<[Observation; 2]> {
    let check = |phase, rule| {
        let mut args = VERIFY.to_vec();
        args.push(rule);
        stable()?;
        let result = observe(path, phase, &args);
        stable()?;
        result
    };
    Ok([check("always", "-R=always")?, check("never", "-R=never")?])
}

pub(super) fn teams(
    path: &Path,
    team: &str,
    other: &str,
    stable: impl Fn() -> io::Result<()>,
) -> io::Result<[Observation; 2]> {
    if team == other {
        return Err(DENY.into());
    }
    let check = |phase, id| {
        let rule = format!("-R={}", developer_requirement(id)?);
        let mut args = VERIFY.to_vec();
        args.push(&rule);
        stable()?;
        let result = observe(path, phase, &args);
        stable()?;
        result
    };
    Ok([check("expected-team", team)?, check("other-team", other)?])
}

// A general integrity failure does not demonstrate a publisher mismatch.
pub(super) fn distinguishes_teams(result: &io::Result<[Observation; 2]>) -> bool {
    matches!(
        result,
        Ok([
            ("expected-team", Some(0), "other"),
            ("other-team", Some(3), "requirement-failed")
        ])
    )
}

#[test]
fn requires_distinct_publisher_evidence() {
    let good = ("expected-team", Some(0), "other");
    let wrong = ("other-team", Some(3), "requirement-failed");
    assert!(distinguishes_teams(&Ok([good, wrong])));
    for rejected in [
        ("other-team", Some(1), "invalid-signature"),
        ("other-team", Some(1), "requirement-failed"),
        ("other-team", Some(3), "other"),
        ("other-team", Some(0), "other"),
        ("other-team", None, "requirement-failed"),
        ("never", Some(3), "requirement-failed"),
    ] {
        assert!(!distinguishes_teams(&Ok([good, rejected])));
    }
    assert!(!distinguishes_teams(&Ok([
        ("expected-team", Some(1), "invalid-signature"),
        wrong
    ])));
    assert!(!distinguishes_teams(&Err(io::ErrorKind::TimedOut.into())));
}

pub(super) fn inspect(
    path: &Path,
    team: &str,
    other: &str,
    stable: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<Observation>> {
    let mut phases = Vec::new();
    stable()?;
    phases.push(observe(path, "display", &["--display", "--verbose=4"])?);
    stable()?;
    phases.push(observe(path, "designated", &VERIFY)?);
    phases.extend(controls(path, &stable)?);
    phases.extend(teams(path, team, other, &stable)?);
    phases.extend(slices(path, stable)?);
    Ok(phases)
}
