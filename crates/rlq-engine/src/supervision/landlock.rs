//! Apply irreversible filesystem and network restrictions on a dedicated spawning thread.
//! No pre-exec callback and no automatic downgrade from a namespace request.
use super::*;
use crate::isolation::Method;
use ::landlock::{
    ABI, AccessFs, AccessNet, CompatLevel, Compatible, LandlockStatus, PathBeneath, Ruleset,
    RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope,
};

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SocketPolicy {
    Unsupported,
    Abstract,
    AbstractAndPathname,
}

fn socket_policy(status: LandlockStatus) -> io::Result<SocketPolicy> {
    match status {
        LandlockStatus::Available {
            effective_abi: ABI::V9 | ABI::V10,
            ..
        } => Ok(SocketPolicy::AbstractAndPathname),
        LandlockStatus::Available {
            effective_abi: ABI::V6 | ABI::V7 | ABI::V8,
            kernel_abi: None,
        } => Ok(SocketPolicy::Abstract),
        LandlockStatus::Available {
            effective_abi: ABI::V3 | ABI::V4 | ABI::V5,
            kernel_abi: None,
        } => Ok(SocketPolicy::Unsupported),
        _ => Err(DENY.into()),
    }
}

#[cfg(test)]
fn expected_policy() -> io::Result<SocketPolicy> {
    // Probe the ABI independently, without restricting the watcher.
    std::thread::Builder::new()
        .spawn(|| socket_policy(file_rules()?.restrict_self().map_err(|_| DENY)?.landlock))?
        .join()
        .map_err(|_| DENY)?
}

#[cfg(test)]
pub(super) fn pathname_expected() -> io::Result<bool> {
    Ok(expected_policy()? == SocketPolicy::AbstractAndPathname)
}

pub(super) fn file_rules() -> io::Result<::landlock::RulesetCreated> {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(
            AccessFs::from_write(ABI::V3)
                | AccessFs::ReadDir
                | AccessFs::ReadFile
                | AccessFs::Execute,
        )
        .and_then(Ruleset::create)
        .map_err(|_| DENY.into())
}

fn file_policy(
    work: &std::fs::File,
    policy: &linux_files::Policy,
    helpers: bool,
) -> io::Result<()> {
    use AccessFs::{
        Execute, MakeReg, MakeSock, ReadDir, ReadFile, RemoveFile, Truncate, WriteFile,
    };
    use rustix::fs::{self, Mode, OFlags};
    // Before unshare, constrain reads and execution only. User namespace
    // mapping requires writes before setpriv installs the final layer.
    let mut rules = if helpers {
        Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(ReadDir | ReadFile | Execute)
            .and_then(Ruleset::create)
            .map_err(|_| DENY)?
            .add_rule(PathBeneath::new(work, ReadDir | ReadFile))
            .map_err(|_| DENY)?
    } else {
        file_rules()?
            .add_rule(PathBeneath::new(
                work,
                ReadDir | ReadFile | WriteFile | RemoveFile | MakeReg | MakeSock | Truncate,
            ))
            .map_err(|_| DENY)?
    };
    if policy.is_worker() {
        // Only the trusted descriptor inventory needs enumeration here.
        // The child has no procfs PID yet. In namespace mode setpriv
        // narrows this again to self/fd and the three fixed file reads.
        let proc = std::fs::File::open("/proc")?;
        if fs::fstatfs(&proc)?.f_type != fs::PROC_SUPER_MAGIC {
            return Err(DENY.into());
        }
        let rights = if helpers {
            ReadDir | ReadFile
        } else {
            ReadDir.into()
        };
        rules = rules
            .add_rule(PathBeneath::new(proc, rights))
            .map_err(|_| DENY)?;
    }
    for (path, grant) in policy.entries() {
        let held = std::fs::File::from(fs::open(
            path,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = held.metadata()?;
        if !meta.is_file() || linux_files::object(&meta) != grant.id {
            return Err(DENY.into());
        }
        let rights = if grant.execute {
            ReadFile | Execute
        } else {
            ReadFile.into()
        };
        rules = rules
            .add_rule(PathBeneath::new(held, rights))
            .map_err(|_| DENY)?;
    }
    let status = rules.restrict_self().map_err(|_| DENY)?;
    if status.ruleset != RulesetStatus::FullyEnforced || !status.no_new_privs || status.all_threads
    {
        return Err(DENY.into());
    }
    // Scope abstract socket connections to this domain from ABI 6.
    // From ABI 9 also deny pathname connections, including inside work.
    // The probe inherits its control channel. The server only binds and
    // accepts; it is the unrestricted watcher that connects to the server.
    // Older ABIs retain limited operation with measured IPC coverage.
    let policy = socket_policy(status.landlock)?;
    if policy != SocketPolicy::Unsupported {
        let mut rules = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .scope(Scope::AbstractUnixSocket)
            .map_err(|_| DENY)?;
        if policy == SocketPolicy::AbstractAndPathname {
            rules = rules
                .handle_access(AccessFs::ResolveUnix)
                .map_err(|_| DENY)?;
        }
        let sockets = rules
            .create()
            .and_then(|rules| rules.restrict_self())
            .map_err(|_| DENY)?;
        if sockets.landlock != status.landlock
            || sockets.ruleset != RulesetStatus::FullyEnforced
            || !sockets.no_new_privs
            || sockets.all_threads
            || !rustix::thread::no_new_privs()?
        {
            return Err(DENY.into());
        }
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
    // chdir happens in the child before exec closes this descriptor. Keep
    // the original handle alive until spawn returns, even across renames.
    use std::os::fd::AsRawFd;
    let fd = work.as_raw_fd();
    let via = PathBuf::from(format!("/proc/self/fd/{fd}"));
    let proc = std::fs::File::open("/proc/self/fd")?;
    if fd < 3
        || fs::fstatfs(&proc)?.f_type != fs::PROC_SUPER_MAGIC
        || linux_files::object(&via.metadata()?) != expected
        || !rustix::io::fcntl_getfd(&work)?.contains(rustix::io::FdFlags::CLOEXEC)
    {
        return Err(DENY.into());
    }
    cmd.current_dir(via);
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

pub(super) fn restrict() -> io::Result<Method> {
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

pub(super) fn spawn_namespace(
    mut cmd: Command,
    directory: Object,
    policy: &linux_files::Policy,
) -> io::Result<Child> {
    let work = workplace(&mut cmd, directory)?;
    let policy = namespace::native::helper_policy(policy)?;
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                file_policy(&work, &policy, true)?;
                cmd.spawn()
            })?
            .join()
            .map_err(|_| DENY)?
    })
}

pub(super) enum Target<'a> {
    Probe(&'a std::os::unix::net::UnixStream),
    Server(&'a Method),
}

pub(super) fn spawn(
    mut cmd: Command,
    directory: Object,
    policy: &linux_files::Policy,
    target: Target<'_>,
) -> io::Result<(Child, Method)> {
    namespace::native::require_user()?;
    let work = workplace(&mut cmd, directory)?;
    if matches!(target, Target::Server(_)) {
        let source = std::fs::File::open("/dev/null")?;
        use std::os::unix::fs::MetadataExt;
        let m = source.metadata()?;
        if !m.file_type().is_char_device()
            || rustix::fs::major(m.rdev()) != 1
            || rustix::fs::minor(m.rdev()) != 3
        {
            return Err(DENY.into());
        }
        cmd.stdin(source);
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                #[cfg(test)]
                super::tests::landlock_phase("file-rules");
                file_policy(&work, policy, false)?;
                #[cfg(test)]
                super::tests::landlock_phase("network-rules");
                let method = restrict()?;
                if matches!(target, Target::Server(m) if m != &method) {
                    return Err(DENY.into());
                }
                #[cfg(test)]
                super::tests::landlock_phase("child-exec");
                let mut child = cmd.spawn()?;
                drop(cmd);
                if let Target::Probe(stream) = target {
                    #[cfg(test)]
                    super::tests::landlock_phase("worker-peer");
                    if let Err(error) = probe::identify_spawner(stream, rustix::thread::gettid()) {
                        let _ = child.kill();
                        child.wait()?;
                        return Err(error);
                    }
                }
                Ok((child, method))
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
    for abi in [ABI::V3, ABI::V4, ABI::V5] {
        assert_eq!(socket_policy(status(abi))?, SocketPolicy::Unsupported);
    }
    for abi in [ABI::V6, ABI::V7, ABI::V8] {
        assert_eq!(socket_policy(status(abi))?, SocketPolicy::Abstract);
    }
    for abi in [ABI::V9, ABI::V10] {
        assert_eq!(
            socket_policy(status(abi))?,
            SocketPolicy::AbstractAndPathname
        );
    }
    assert_eq!(
        socket_policy(LandlockStatus::Available {
            effective_abi: ABI::V10,
            kernel_abi: Some(11),
        })?,
        SocketPolicy::AbstractAndPathname
    );
    assert!(socket_policy(status(ABI::V2)).is_err());
    assert!(socket_policy(LandlockStatus::NotEnabled).is_err());
    assert!(socket_policy(LandlockStatus::NotImplemented).is_err());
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

#[test]
fn workspace_handoff_follows_the_held_directory() -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-work-{}", std::process::id()));
    let private = |p: &std::path::Path| std::fs::DirBuilder::new().mode(0o700).create(p);
    private(&base)?;
    let path = base.join("work");
    private(&path)?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.current_dir(&path);
    let id = linux_files::object(&path.metadata()?);
    let held = workplace(&mut cmd, id)?;
    std::fs::rename(&path, base.join("original"))?;
    private(&path)?;
    assert_eq!(
        linux_files::object(&cmd.get_current_dir().ok_or(DENY)?.metadata()?),
        id
    );
    assert!(workplace(cmd.current_dir(&path), id).is_err());
    drop(held);
    std::fs::remove_dir_all(base)?;
    Ok(())
}

#[test]
#[ignore = "requires native Linux Landlock with filesystem ABI 3"]
fn namespace_layers_refuse_replacement_after_first_grant() -> Result<(), Box<dyn std::error::Error>>
{
    use std::io::{Read, Write};
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
    let base = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-layer-{}", std::process::id()));
    let private = |p: &std::path::Path| std::fs::DirBuilder::new().mode(0o700).create(p);
    private(&base)?;
    private(&base.join("work"))?;
    let work = std::fs::File::open(base.join("work"))?;
    let dir = Directory::absolute(&base)?;
    dir.put_new("input", b"original")?;
    dir.put_new("stable", b"stable")?;
    dir.put_new("replacement", b"different")?;
    let input = base.join("input");
    let stable = base.join("stable");
    let grant = || -> io::Result<_> {
        let mut policy = linux_files::Policy::default();
        for path in [&input, &stable] {
            policy.add(path, linux_files::object(&path.metadata()?), false)?;
        }
        Ok(policy)
    };
    let outer = grant()?;
    std::fs::rename(&input, base.join("old"))?;
    std::fs::rename(base.join("replacement"), &input)?;
    let inner = grant()?;
    std::fs::rename(&input, base.join("replacement"))?;
    std::fs::rename(base.join("old"), &input)?;
    let policy = expected_policy()?;
    // Unlike the pathname control this name has no filesystem component.
    // Keep the listener outside both domains and verify it before and after.
    let mut name = [0; 16];
    getrandom::fill(&mut name).map_err(|_| io::Error::from(DENY))?;
    let address = SocketAddr::from_abstract_name(name)?;
    let outside = UnixListener::bind_addr(&address)?;
    outside.set_nonblocking(true)?;
    let mut controller = UnixStream::connect_addr(&address)?;
    let (mut established, _) = outside.accept()?;
    controller.set_read_timeout(Some(Duration::from_secs(2)))?;
    let sibling = base.join("work/sibling.sock");
    let server = base.join("work/engine.sock");
    let listener = UnixListener::bind(&sibling)?;
    let mut owner = UnixStream::connect(&sibling)?;
    let (mut inherited, _) = listener.accept()?;
    owner.set_read_timeout(Some(Duration::from_secs(2)))?;
    let check_socket = || -> io::Result<()> {
        let stream = UnixStream::connect(&sibling);
        if policy == SocketPolicy::AbstractAndPathname {
            assert!(matches!(stream, Err(e) if e.kind() == DENY));
        } else {
            drop(stream?);
        }
        let stream = UnixStream::connect_addr(&address);
        if policy == SocketPolicy::Unsupported {
            drop(stream?);
            outside.accept()?;
        } else {
            assert!(matches!(stream, Err(e) if e.kind() == DENY));
            assert!(matches!(outside.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
        }
        Ok(())
    };
    let runtime = std::thread::scope(|scope| {
        scope
            .spawn(|| -> io::Result<UnixListener> {
                file_policy(&work, &outer, true)?;
                check_socket()?;
                assert_eq!(std::fs::read(&input)?, b"original");
                std::fs::rename(base.join("replacement"), &input)?;
                file_policy(&work, &inner, false)?;
                check_socket()?;
                assert_eq!(std::fs::read(&stable)?, b"stable");
                assert!(matches!(std::fs::File::open(&input),Err(e) if e.kind()==DENY));
                inherited.write_all(b"ok")?;
                established.write_all(b"hi")?;
                UnixListener::bind(&server)
            })
            .join()
            .map_err(|_| io::Error::from(DENY))?
    })?;
    let mut reply = [0; 2];
    owner.read_exact(&mut reply)?;
    assert_eq!(&reply, b"ok");
    controller.read_exact(&mut reply)?;
    assert_eq!(&reply, b"hi");
    let _control = UnixStream::connect_addr(&address)?;
    outside.accept()?;
    let _client = UnixStream::connect(&server)?;
    runtime.set_nonblocking(true)?;
    runtime.accept()?;
    assert_eq!(std::fs::read(input)?, b"different");
    std::fs::remove_dir_all(base)?;
    Ok(())
}
