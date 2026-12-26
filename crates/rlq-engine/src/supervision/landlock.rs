//! Apply irreversible write and network restrictions on a dedicated spawning thread.
//! No pre-exec callback and no automatic downgrade from a namespace request.
use super::*;
use crate::isolation::Method;
use ::landlock::{
    ABI, AccessFs, AccessNet, CompatLevel, Compatible, LandlockStatus, PathBeneath, Ruleset,
    RulesetAttr, RulesetCreatedAttr, RulesetStatus,
};

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

pub(super) fn write_rules() -> io::Result<::landlock::RulesetCreated> {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_write(ABI::V3))
        .and_then(Ruleset::create)
        .map_err(|_| DENY.into())
}

fn write_policy(work: &std::fs::File) -> io::Result<()> {
    use AccessFs::{MakeReg, MakeSock, RemoveFile, Truncate, WriteFile};
    let status = write_rules()?
        .add_rule(PathBeneath::new(
            work,
            WriteFile | RemoveFile | MakeReg | MakeSock | Truncate,
        ))
        .and_then(|rules| rules.restrict_self())
        .map_err(|_| DENY)?;
    if status.ruleset != RulesetStatus::FullyEnforced || !status.no_new_privs || status.all_threads
    {
        return Err(DENY.into());
    }
    Ok(())
}

fn workplace(cmd: &mut Command, expected: Object) -> io::Result<std::fs::File> {
    use rustix::fs::{self, Mode, OFlags};
    use std::os::unix::fs::MetadataExt;
    let path = cmd.get_current_dir().ok_or(DENY)?;
    let flags = OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let work = std::fs::File::from(fs::open(
        path,
        flags | OFlags::DIRECTORY | OFlags::RDONLY,
        Mode::empty(),
    )?);
    let meta = work.metadata()?;
    if meta.uid() != process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.dev() != expected.device
        || meta.ino() != expected.inode
        || path.canonicalize()? != path
    {
        return Err(DENY.into());
    }
    // Prepare the output sink before restricting the spawning thread.
    // Never grant general write access to /dev or inherit watcher output.
    let sink = std::fs::File::from(fs::open(
        "/dev/null",
        flags | OFlags::WRONLY,
        Mode::empty(),
    )?);
    let m = sink.metadata()?;
    if !m.file_type().is_char_device() || fs::major(m.rdev()) != 1 || fs::minor(m.rdev()) != 3 {
        return Err(DENY.into());
    }
    cmd.stdout(sink.try_clone()?).stderr(sink);
    Ok(work)
}

fn restrict() -> io::Result<Method> {
    // An empty allow list denies every handled port. First require all
    // TCP rights. A kernel missing even one must never launch a server.
    let tcp = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::BindTcp | AccessNet::ConnectTcp)
        .and_then(Ruleset::create)
        .and_then(|rules| rules.restrict_self())
        .map_err(|_| DENY)?;
    if tcp.ruleset != RulesetStatus::FullyEnforced || !tcp.no_new_privs || tcp.all_threads {
        return Err(DENY.into());
    }
    // Keep the optional UDP layer separate. SoftRequirement discards the
    // entire layer on older ABIs. Reject actual errors and partial rules.
    let udp = Ruleset::default()
        .set_compatibility(CompatLevel::SoftRequirement)
        .handle_access(AccessNet::BindUdp | AccessNet::ConnectSendUdp)
        .and_then(Ruleset::create)
        .and_then(|rules| rules.restrict_self())
        .map_err(|_| DENY)?;
    if !udp.no_new_privs
        || udp.all_threads
        || udp.landlock != tcp.landlock
        || !rustix::thread::no_new_privs()?
    {
        return Err(DENY.into());
    }
    classify(udp.ruleset, udp.landlock)
}

fn classify(udp: RulesetStatus, status: LandlockStatus) -> io::Result<Method> {
    match (udp, status) {
        (
            RulesetStatus::FullyEnforced,
            LandlockStatus::Available {
                effective_abi: ABI::V10,
                ..
            },
        ) => Ok(Method::LandlockTcpUdp),
        (
            RulesetStatus::NotEnforced,
            LandlockStatus::Available {
                effective_abi: ABI::V4 | ABI::V5 | ABI::V6 | ABI::V7 | ABI::V8 | ABI::V9,
                kernel_abi: None,
            },
        ) => Ok(Method::LandlockTcp),
        _ => Err(DENY.into()),
    }
}

pub(super) fn spawn(
    mut cmd: Command,
    directory: Object,
    expected: Option<&Method>,
) -> io::Result<(Child, Method)> {
    namespace::native::require_user()?;
    let work = workplace(&mut cmd, directory)?;
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                write_policy(&work)?;
                let method = restrict()?;
                if expected.is_some_and(|m| m != &method) {
                    return Err(DENY.into());
                }
                Ok((cmd.spawn()?, method))
            })?
            .join()
            .map_err(|_| DENY)?
    })
}

#[test]
fn require_known_complete_network_layer() -> io::Result<()> {
    let status = |effective_abi| LandlockStatus::Available {
        effective_abi,
        kernel_abi: None,
    };
    assert_eq!(
        classify(RulesetStatus::NotEnforced, status(ABI::V4))?,
        Method::LandlockTcp
    );
    assert_eq!(
        classify(RulesetStatus::FullyEnforced, status(ABI::V10))?,
        Method::LandlockTcpUdp
    );
    assert!(classify(RulesetStatus::PartiallyEnforced, status(ABI::V10)).is_err());
    assert!(classify(RulesetStatus::NotEnforced, status(ABI::V10)).is_err());
    assert!(classify(RulesetStatus::NotEnforced, status(ABI::V3)).is_err());
    assert!(classify(RulesetStatus::NotEnforced, LandlockStatus::NotEnabled).is_err());
    Ok(())
}

// Check an independent inherited property. NoNewPrivs alone is never
// evidence of Landlock. The restriction status and network trials are required.
pub(super) fn check_child(pid: u32) -> io::Result<()> {
    use std::io::Read;
    let file = std::fs::File::open(format!("/proc/{pid}/status"))?;
    if rustix::fs::fstatfs(&file)?.f_type != rustix::fs::PROC_SUPER_MAGIC {
        return Err(DENY.into());
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    if !no_new_privs(&bytes) {
        return Err(DENY.into());
    }
    Ok(())
}
