//! Process-wide and irreversible. Only the disposable macOS worker may call
//! this after re-exec, never the supervising process or a shared application.
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::io;

fn checked(bytes: u64, inherited: Rlimit) -> io::Result<Rlimit> {
    // Darwin reserves the largest signed offset as RLIM_INFINITY.
    if !(1..i64::MAX as u64).contains(&bytes) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if inherited.current.is_some_and(|soft| bytes > soft)
        || inherited.maximum.is_some_and(|hard| bytes > hard)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(Rlimit {
        current: Some(bytes),
        maximum: Some(bytes),
    })
}

pub(super) fn restrict(bytes: u64) -> io::Result<()> {
    let limit = checked(bytes, getrlimit(Resource::Fsize))?;
    setrlimit(Resource::Fsize, limit)?;
    verify(bytes)
}

pub(super) fn verify(bytes: u64) -> io::Result<()> {
    let actual = getrlimit(Resource::Fsize);
    if actual != checked(bytes, actual)? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[test]
fn finite_exact_file_limits_only() -> io::Result<()> {
    let unlimited = Rlimit {
        current: None,
        maximum: None,
    };
    for n in [0, i64::MAX as u64, 1 << 63, u64::MAX] {
        assert!(matches!(checked(n, unlimited), Err(e) if e.kind() == io::ErrorKind::InvalidInput));
    }
    for n in [1, i64::MAX as u64 - 1] {
        let limit = checked(n, unlimited)?;
        assert_eq!(limit.current, Some(n));
        assert_eq!(limit.maximum, Some(n));
    }
    Ok(())
}

#[test]
#[ignore = "private file limit re-exec only"]
fn limit_worker() -> io::Result<()> {
    let Some(parent) = std::env::var_os("RLQ_LIMIT_TEST_PARENT") else {
        return Ok(());
    };
    let pid = rustix::process::getppid().ok_or(io::ErrorKind::PermissionDenied)?;
    assert_eq!(
        parent,
        std::ffi::OsString::from(pid.as_raw_nonzero().to_string())
    );
    let inherited = getrlimit(Resource::Fsize);
    for n in [0, i64::MAX as u64, u64::MAX] {
        assert!(restrict(n).is_err());
        assert_eq!(getrlimit(Resource::Fsize), inherited);
    }
    // Lower the soft limit alone. A larger request must fail even when the
    // inherited hard limit would permit raising the soft limit.
    let soft = Rlimit {
        current: Some(4096),
        maximum: inherited.maximum,
    };
    checked(4097, inherited)?;
    setrlimit(Resource::Fsize, soft)?;
    assert!(restrict(4097).is_err());
    assert_eq!(getrlimit(Resource::Fsize), soft);
    assert!(verify(4096).is_err());
    restrict(4096)?;
    verify(4096)?;
    assert!(verify(4095).is_err());
    restrict(4096)?;
    restrict(1)?;
    assert!(restrict(2).is_err());
    assert_eq!(
        getrlimit(Resource::Fsize),
        Rlimit {
            current: Some(1),
            maximum: Some(1)
        }
    );
    // Distinct status prevents a mistyped --exact filter from passing.
    std::process::exit(73)
}

#[test]
#[ignore = "disposable process for irreversible kernel limits"]
fn socket_policy_quantizer_file_limit() -> Result<(), Box<dyn std::error::Error>> {
    let inherited = getrlimit(Resource::Fsize);
    let status = std::process::Command::new(rlq_vault::fsx::trusted_worker_path()?)
        .env_clear()
        .env("RLQ_LIMIT_TEST_PARENT", std::process::id().to_string())
        .args([
            "--ignored",
            "--exact",
            "supervision::probe::quantizer::limit::limit_worker",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()?;
    assert_eq!(getrlimit(Resource::Fsize), inherited);
    assert_eq!(status.code(), Some(73));
    Ok(())
}
