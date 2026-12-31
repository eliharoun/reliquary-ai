//! Only this test executable is ever started. Children time out even if a test fails.
use super::*;
use rlq_vault::fsx::Directory;
use std::{env, fs, io::Write, path::Path, process::Stdio};

type Test = Result<(), Box<dyn std::error::Error>>;

// Each launch runs in its own watcher process. Keep the last fixed label
// across its spawning thread without opening a channel to the child.
#[cfg(target_os = "linux")]
static PHASE: std::sync::Mutex<&'static str> = std::sync::Mutex::new("preflight");
#[cfg(target_os = "linux")]
pub(super) fn landlock_phase(label: &'static str) {
    if let Ok(mut phase) = PHASE.lock() {
        *phase = label;
    }
}

// Only an actual helper exit 1 before the watcher sent ports counts.
// The CI harness independently checks the precise uid_map refusal.
#[cfg(target_os = "linux")]
pub(super) fn namespace_helper_refused() {
    if let Ok(mut phase) = PHASE.lock()
        && matches!(*phase, "worker-spawn" | "worker-identity")
    {
        *phase = "namespace-refused";
    }
}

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
    #[cfg(target_os = "macos")]
    check_restrictions();
    #[cfg(target_os = "linux")]
    if Path::new("../landlock").exists() || Path::new("../namespace").exists() {
        verify_file_access()?;
    }
    #[cfg(target_os = "linux")]
    if Path::new("../landlock").exists() {
        assert!(rustix::thread::no_new_privs()?);
        for host in [
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        ] {
            assert!(
                matches!(std::net::TcpListener::bind((host,0)),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
            );
        }
    }
    let cwd = Directory::trusted(fs::File::open(".")?)?;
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
    let cwd = env::current_dir()?;
    let tail = args
        .splitn(2, |s| s == "--")
        .nth(1)
        .ok_or("missing harness separator")?;
    assert_eq!(
        tail,
        [
            OsString::from("--model"),
            cwd.with_file_name("watch-fixture").into_os_string(),
            "--host".into(),
            cwd.join("engine.sock").into_os_string(),
            "--cors-origins".into(),
            "localhost".into(),
            "--offline".into(),
            "--no-ui".into(),
            "--fit".into(),
            "on".into(),
            "--ctx-size".into(),
            "2048".into(),
            "--alias".into(),
            "demo".into(),
            "--api-key-file".into(),
            key_path.clone(),
        ]
    );
    let file = Path::new(key_path);
    assert_eq!(
        file.parent(),
        Some(env::current_dir()?.with_file_name("keys").as_path())
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
    #[cfg(target_os = "macos")]
    assert!(
        matches!(fs::OpenOptions::new().write(true).open(file),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    #[cfg(target_os = "linux")]
    if Path::new("../landlock").exists() || Path::new("../namespace").exists() {
        verify_file_access()?;
        assert!(
            matches!(fs::OpenOptions::new().write(true).open(file),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
    }
    let key = zeroize::Zeroizing::new(fs::read_to_string(file)?);
    assert!(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(
        args.iter()
            .all(|arg| !arg.to_string_lossy().contains(key.as_str()))
    );
    assert!(env::vars_os().all(|(_, v)| !v.to_string_lossy().contains(key.as_str())));
    let cwd = Directory::trusted(fs::File::open(".")?)?;
    assert!(cwd.entries()?.is_empty());
    #[cfg(target_os = "macos")]
    check_restrictions();
    cwd.put_new("leader", std::process::id().to_string().as_bytes())?;
    let mut child = fixture("descendant")?.spawn()?;
    until(|| Path::new("descendant").exists())?;
    #[cfg(feature = "gateway-http")]
    if Path::new("../session").exists()
        || Path::new("../health").exists()
        || Path::new("../vault_chat").exists()
        || Path::new("../vault_reject").exists()
        || Path::new("../bad200").exists()
        || Path::new("../bad503").exists()
        || Path::new("../redirect").exists()
        || Path::new("../rekey").exists()
        || Path::new("../rebind").exists()
        || Path::new("../stalled").exists()
        || Path::new("../partial_body").exists()
    {
        serve_fixture(&key)?;
    }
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
    // Only the disposable fixture derives the program expectation locally.
    let asset = |path, data: &[u8]| crate::archive::stored::Asset {
        path,
        size: data.len() as u64,
        digest: rlq_vault::records::digest(data),
    };
    let mut server = asset(env::current_exe()?, &fs::read(env::current_exe()?)?);
    if Path::new("digest").exists() {
        server.digest = "0".repeat(64);
    }
    if Path::new("missing").exists() {
        server.path = env::current_dir()?.join("nonexistent");
    }
    let input = asset(env::current_dir()?.join("watch-fixture"), b"fixture");
    let mut library = if Path::new("duplicate").exists() {
        input.clone()
    } else {
        asset(
            env::current_dir()?.join("approved (fixture).dylib"),
            b"inert library",
        )
    };
    let payload = PathBuf::from("/");
    for asset in [&mut server, &mut library] {
        asset.path = asset.path.strip_prefix(&payload)?.to_owned();
    }
    let vault_path = env::current_dir()?.join("vault");
    let generation = rlq_vault::layout::Vault::open(Directory::absolute(&vault_path)?)?
        .generation(&vault_path)?;
    let mut spec = Launch {
        release: owner_release::Approved::fixture(),
        #[cfg(feature = "gateway-http")]
        prepared: None,
        #[cfg(target_os = "linux")]
        lifecycle_only: !Path::new("namespace").exists() && !Path::new("landlock").exists(),
        #[cfg(target_os = "linux")]
        accepted_landlock: Path::new("landlock").exists(),
        application_offline: true,
        #[cfg(feature = "gateway-http")]
        routes: [
            "/v1/completions",
            "/v1/chat/completions",
            "/v1/messages",
            "/v1/messages/count_tokens",
            "/v1/responses",
            "/v1/embeddings",
        ]
        .map(String::from)
        .into(),
        inputs: SelectedInputs::fixture(vec![input], generation.clone()),
        payload,
        code: SelectedCode::fixture(server, vec![library]),
        keys: Directory::absolute(&cwd.with_file_name("keys"))?.identity(),
        cwd,
        expected,
    };
    assert!(Watcher::arm(0).is_err());
    if Path::new("partial").exists() {
        assert!(matches!(Watcher::arm(parent),Err(e) if e.kind()==io::ErrorKind::TimedOut));
        return Ok(());
    }
    if ["short", "invalid", "early"]
        .iter()
        .any(|flag| Path::new(flag).exists())
    {
        assert!(Watcher::arm(parent).is_err());
        return Ok(());
    }
    let watcher = Watcher::arm(parent).map_err(|e| format!("arming watcher: {e}"))?;
    if Path::new("empty").exists() {
        spec.inputs = SelectedInputs::fixture(vec![], generation);
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("digest").exists() {
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("library").exists() || Path::new("model").exists() {
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("duplicate").exists() {
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("extra").exists() {
        let _unrelated = fs::File::open("extra")?;
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        return Ok(());
    }
    if Path::new("missing").exists() {
        assert!(matches!(watcher.spawn(spec),Err(e) if e.kind()==io::ErrorKind::NotFound));
        return Ok(());
    }
    standard_descriptors().map_err(|e| format!("inherited descriptors: {e}"))?;
    #[cfg(target_os = "linux")]
    linux_files::Policy::system().map_err(|e| format!("system file grants: {e}"))?;
    #[cfg(target_os = "linux")]
    if Path::new("namespace-refusal").exists() {
        assert!(!spec.lifecycle_only && !spec.accepted_landlock);
        assert!(
            matches!(watcher.spawn(spec), Err(e) if e.kind() == io::ErrorKind::PermissionDenied)
        );
        assert_eq!(
            *PHASE.lock().map_err(|_| "missing watcher phase")?,
            "namespace-refused"
        );
        Directory::absolute(&env::current_dir()?)?.put_new("refusal-observed", b"1")?;
        return Ok(());
    }
    let mut job = watcher.spawn(spec).map_err(|e| {
        #[cfg(target_os = "linux")]
        if Path::new("landlock").exists()
            && let Ok(phase) = PHASE.lock()
        {
            return format!("RLQ_LANDLOCK {phase}");
        }
        format!("watcher launch: {e}")
    })?;
    #[cfg(target_os = "linux")]
    if Path::new("landlock").exists() || Path::new("namespace").exists() {
        use crate::isolation::{Coverage, Protection};
        let observed = job.isolation();
        if super::landlock::pathname_expected()? {
            assert_eq!(observed.unrelated_ipc, Coverage::Blocked);
            // Resolver controls may be absent on the host.
            assert_ne!(observed.resolver_socket, Coverage::Reachable);
        } else {
            assert_eq!(observed.unrelated_ipc, Coverage::Reachable);
            assert_ne!(observed.resolver_socket, Coverage::Blocked);
        }
        assert_eq!(observed.dns, Coverage::Untested);
        assert_eq!(observed.protection(), Protection::Missing);
        #[cfg(feature = "gateway-http")]
        assert!(!observed.offline_boundary());
    }
    #[cfg(target_os = "linux")]
    if Path::new("landlock").exists() {
        use crate::isolation::{Coverage, Method};
        let observed = job.isolation();
        let udp = match observed.method {
            Method::LandlockTcp => Coverage::Reachable,
            Method::LandlockTcpUdp => Coverage::Blocked,
            _ => return Err("unexpected network restriction".into()),
        };
        assert_eq!(
            (observed.tcp4, observed.tcp6),
            (Coverage::Blocked, Coverage::Blocked)
        );
        assert_eq!((observed.udp4, observed.udp6), (udp, udp));
        assert_eq!(observed.inherited, Coverage::Blocked);
        assert!(job.boundary.is_none());
    }
    #[cfg(target_os = "linux")]
    if Path::new("namespace").exists() {
        use crate::isolation::{Coverage, Method};
        let observed = job.isolation();
        assert_eq!(observed.method, Method::Namespace);
        for path in [
            observed.tcp4,
            observed.tcp6,
            observed.udp4,
            observed.udp6,
            observed.inherited,
        ] {
            assert_eq!(path, Coverage::Blocked);
        }
        assert!(job.boundary.is_some());
    }
    #[cfg(target_os = "macos")]
    {
        use crate::isolation::{Coverage, Method, Protection};
        let observed = job.isolation();
        assert_eq!(observed.method, Method::MacSandbox);
        assert!(observed.application_offline);
        for path in [observed.tcp4, observed.tcp6, observed.udp4, observed.udp6] {
            assert_eq!(path, Coverage::Blocked);
        }
        assert_eq!(observed.unrelated_ipc, Coverage::Blocked);
        assert_eq!(observed.inherited, Coverage::Blocked);
        assert_eq!(observed.resolver_socket, Coverage::Blocked);
        assert_eq!(observed.dns, Coverage::Untested);
        assert_eq!(observed.protection(), Protection::Missing);
    }
    // Preservation-only Intel hosts may lack a distinct dyld mapping.
    // Require that exact observation and prove real refusal before any
    // credential handoff. Hosts with complete evidence run the normal cases.
    #[cfg(all(feature = "gateway-http", target_os = "macos", target_arch = "x86_64"))]
    if [
        "mapping",
        "health",
        "vault_chat",
        "vault_reject",
        "bad200",
        "bad503",
        "redirect",
        "stalled",
        "partial_body",
        "session",
        "rebind",
        "rekey",
    ]
    .iter()
    .any(|mode| Path::new(mode).exists())
    {
        until(|| Path::new("private/descendant").exists())?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        if rt.block_on(job.missing_loader()) {
            use crate::health::Reason;
            if Path::new("mapping").exists() {
                assert_eq!(rt.block_on(job.check_mappings()), Err(Reason::Identity));
            } else {
                until(|| Path::new("private/engine.sock").exists())?;
                let response = rt.block_on(job.exchange(
                    axum::http::Request::get("/health"),
                    axum::body::Body::empty(),
                ));
                assert!(matches!(response, Err(Reason::Identity)));
                assert!(job.socket.get().is_some());
            }
            assert_eq!(job.alive(), Err(Reason::Identity));
            if Path::new("rekey").exists() {
                check_rekey(job)?;
            } else {
                assert!(job.tick().is_err() && job.child.is_none());
                job.stop()?;
            }
            Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"LoaderRefused")?;
            return Ok(());
        }
    }
    #[cfg(feature = "gateway-http")]
    for mode in [
        "health",
        "vault_chat",
        "vault_reject",
        "bad200",
        "bad503",
        "redirect",
        "impostor",
        "stalled",
        "partial_body",
        "session",
        "rebind",
        "rekey",
    ] {
        if Path::new(mode).exists() {
            until(|| Path::new("private/descendant").exists())?;
            check_health(job, mode)?;
            Directory::absolute(&env::current_dir()?)?.put_new("stopped", mode.as_bytes())?;
            return Ok(());
        }
    }
    #[cfg(feature = "gateway-http")]
    if Path::new("mapping").exists() {
        until(|| Path::new("private/descendant").exists())?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(job.reject_wrong_program());
        assert!(job.tick().is_err());
        job.stop()?;
        Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"Refused")?;
        return Ok(());
    }
    if Path::new("workspace").exists() {
        until(|| Path::new("private/descendant").exists())?;
        fs::rename("private", "held-workspace")?;
        let result = job.tick();
        fs::rename("held-workspace", "private")?;
        assert!(result.is_err() && job.child.is_none());
        job.stop()?;
        Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"Refused")?;
        return Ok(());
    }
    if Path::new("swap").exists() || Path::new("writer").exists() || Path::new("ongoing").exists() {
        until(|| Path::new("swapped").exists())?;
        #[cfg(feature = "gateway-http")]
        assert_eq!(job.alive(), Err(crate::health::Reason::Identity));
        assert!(job.tick().is_err());
        job.stop()?;
        Directory::absolute(&env::current_dir()?)?.put_new("stopped", b"Refused")?;
        return Ok(());
    }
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
    let mut child = fixture("watcher")?
        .current_dir(path)
        .env("OWNER", std::process::id().to_string())
        .env("HF_TOKEN", "fixture-only")
        .env("HTTPS_PROXY", "fixture-only")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let input = child.stdin.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
    if path.join("short").exists() {
        input.write_all(b"abc")?;
        drop(child.stdin.take());
    } else if path.join("partial").exists() {
        input.write_all(b"abc")?;
    } else if path.join("invalid").exists() {
        input.write_all(&[b'z'; 64])?;
    } else if path.join("early").exists() {
        input.write_all(&[b'b'; 65])?;
    } else {
        use crate::gateway::Gateway;
        let gateway = Gateway::new(8642, "demo").map_err(|_| io::ErrorKind::InvalidData)?;
        let client = gateway.private_key().ok_or(io::ErrorKind::InvalidData)?;
        let route = "/v1/completions";
        let call = gateway
            .validate(
                "POST",
                route,
                &[
                    ("host", "localhost:8642"),
                    ("x-api-key", client),
                    ("content-type", "application/json"),
                ],
                br#"{"model":"demo","prompt":"fixture"}"#,
                &[route],
            )
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        assert!(provision(input, "bad").is_err());
        provision(input, call.upstream_key)?;
        if path.ends_with("cancel") {
            await_marker(&mut child, &path.join("private/descendant"))?;
            let keys =
                Directory::absolute(&path.join("keys")).map_err(|_| io::ErrorKind::InvalidData)?;
            let entries = keys.entries().map_err(|_| io::ErrorKind::InvalidData)?;
            let [(name, _)] = entries.as_slice() else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            let contents = Zeroizing::new(fs::read_to_string(path.join("keys").join(name))?);
            assert!(contents.as_str() == call.upstream_key && contents.as_str() != client);
        }
    }
    Ok(child)
}
fn await_marker(child: &mut Child, marker: &Path) -> io::Result<()> {
    let mut stopped = None;
    until(|| {
        stopped = child.try_wait().transpose();
        stopped.is_some() || marker.exists()
    })?;
    if let Some(status) = stopped {
        return Err(io::Error::other(format!(
            "watcher exited before handshake: {}",
            status?
        )));
    }
    Ok(())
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
#[cfg(target_os = "linux")]
#[ignore = "requires a non-root Linux host with user and network namespaces"]
fn linux_namespace_launch() -> Test {
    run_cases(&[("namespace", "Cancelled")])
}
#[test]
#[cfg(target_os = "linux")]
#[ignore = "only for Linux CI after independently confirming a current-user mapping denial"]
fn linux_namespace_refusal() -> Test {
    run_cases(&[("namespace-refusal", "")])
}
#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires a non-root Linux host with Landlock ABI 4 or later"]
fn linux_landlock_launch() -> Test {
    run_cases(&[("landlock", "Cancelled")])
}
#[test]
fn f25_orphan_prevention() -> Test {
    run_cases(&[
        ("cancel", "Cancelled"),
        ("replace", "Refused"),
        ("exit", "Exited"),
        ("drop", "Dropped"),
        ("duplicate", "Refused"),
        ("empty", "Refused"),
        ("digest", "Refused"),
        ("library", "Refused"),
        ("model", "Refused"),
        ("workspace", "Refused"),
        ("swap", "Refused"),
        ("writer", "Refused"),
        ("ongoing", "Refused"),
        #[cfg(feature = "gateway-http")]
        ("mapping", "Refused"),
        ("extra", "Refused"),
        ("missing", "Refused"),
        ("short", "Refused"),
        ("partial", "Refused"),
        ("invalid", "Refused"),
        ("early", "Refused"),
        ("crash", "OwnerLost"),
        #[cfg(feature = "gateway-http")]
        ("health", "health"),
        #[cfg(feature = "gateway-http")]
        ("bad200", "bad200"),
        #[cfg(feature = "gateway-http")]
        ("bad503", "bad503"),
        #[cfg(feature = "gateway-http")]
        ("redirect", "redirect"),
        #[cfg(feature = "gateway-http")]
        ("impostor", "impostor"),
        #[cfg(feature = "gateway-http")]
        ("stalled", "stalled"),
        #[cfg(feature = "gateway-http")]
        ("partial_body", "partial_body"),
        #[cfg(feature = "gateway-http")]
        ("rebind", "rebind"),
    ])
}
#[cfg(feature = "gateway-http")]
#[test]
#[ignore = "requires disposable loopback sockets and child processes"]
fn socket_policy_supervised_gateway() -> Test {
    run_cases(&[
        ("rekey", "rekey"),
        ("foreign", "session"),
        ("handoff", "session"),
        ("session", "session"),
        ("unlisted", "session"),
        ("unmapped", "session"),
    ])
}
fn run_cases(cases: &[(&str, &str)]) -> Test {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::from(io::ErrorKind::Other))?;
    // Keep Unix socket paths within sockaddr_un even on macOS.
    let tmp = Path::new("/tmp").canonicalize()?;
    let name = format!("rlq-{:032x}", u128::from_le_bytes(nonce));
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    for &(mode, expected) in cases {
        let dir = root.mkdir(mode)?;
        dir.put_new(
            "watch-fixture",
            if mode == "model" {
                b"fixturE"
            } else {
                b"fixture"
            },
        )?;
        let path = tmp.join(&name).join(mode);
        dir.mkdir("private")?;
        let keys = dir.mkdir("keys")?;
        let profile = dir.mkdir("profile")?;
        let vault = rlq_vault::layout::Vault::create(
            &dir,
            "vault",
            "test",
            &profile.identity_key(true)?,
            b"fixture",
        )?;
        dir.put_new("unrelated", b"unrelated")?;
        dir.put_new(
            "approved (fixture).dylib",
            if mode == "library" {
                b"inert librarY"
            } else {
                b"inert library"
            },
        )?;
        if !matches!(mode, "cancel" | "crash") {
            dir.put_new(mode, b"flag")?;
        }
        if mode == "namespace-refusal" {
            dir.put_new("namespace", b"flag")?;
        }
        if matches!(mode, "foreign" | "unmapped" | "unlisted" | "handoff") {
            dir.put_new("session", b"flag")?;
        }
        if mode == "crash" {
            let mut owner = fixture("owner")?
                .current_dir(&path)
                .stdout(Stdio::null())
                .spawn()?;
            assert_eq!(owner.wait()?.code(), Some(37));
        } else {
            let ongoing = if mode == "ongoing" {
                let tx = vault.writer(profile.local_id(true)?)?;
                tx.record(vault.id, rlq_vault::fsx::Phase::Intent, "engines_repair")?;
                Some(tx)
            } else {
                None
            };
            let mut job = start(&path)?;
            if let Some(tx) = &ongoing {
                await_marker(&mut job, &path.join("private/descendant"))?;
                tx.record(vault.id, rlq_vault::fsx::Phase::Completed, "engines_repair")?;
                dir.put_new("swapped", b"flag")?;
            }
            if mode == "writer" {
                await_marker(&mut job, &path.join("private/descendant"))?;
                let tx = vault.writer(profile.local_id(true)?)?;
                tx.record(vault.id, rlq_vault::fsx::Phase::Intent, "engines_repair")?;
                dir.put_new("swapped", b"flag")?;
            }
            if mode == "swap" {
                await_marker(&mut job, &path.join("private/descendant"))?;
                fs::remove_file(path.join("approved (fixture).dylib"))?;
                dir.put_new("approved (fixture).dylib", b"inert library")?;
                dir.put_new("swapped", b"flag")?;
            }
            if mode == "replace" {
                await_marker(&mut job, &path.join("private/descendant"))?;
                let entries = keys.entries()?;
                let [(name, _)] = entries.as_slice() else {
                    return Err("missing key".into());
                };
                fs::remove_file(path.join("keys").join(name))?;
                keys.put_new(name, b"preserve")?;
                dir.put_new("swapped", b"flag")?;
            }
            let waiting = matches!(mode, "stalled" | "partial_body");
            if waiting || matches!(mode, "cancel" | "namespace" | "landlock") {
                let ready = if waiting {
                    "private/loading"
                } else {
                    "private/descendant"
                };
                let intel_stall = waiting && cfg!(all(target_os = "macos", target_arch = "x86_64"));
                if intel_stall {
                    until(|| path.join(ready).exists() || path.join("stopped").exists())?;
                }
                if !intel_stall || path.join(ready).exists() {
                    await_marker(&mut job, &path.join(ready))?;
                    job.stdin
                        .as_mut()
                        .ok_or(io::Error::from(io::ErrorKind::BrokenPipe))?
                        .write_all(b"x")?;
                }
            }
            until(|| job.try_wait().ok().flatten().is_some())?;
            assert!(job.wait()?.success(), "watcher failed for {mode}");
        }
        if mode == "crash" {
            until(|| path.join("stopped").exists())?;
        }
        if matches!(mode, "replace" | "rekey") {
            let entries = keys.entries()?;
            let [(name, _)] = entries.as_slice() else {
                return Err("missing replacement".into());
            };
            assert_eq!(fs::read(path.join("keys").join(name))?, b"preserve");
        } else {
            assert!(keys.entries()?.is_empty());
        }
        if mode == "namespace-refusal" {
            // A renamed or skipped nested watcher test also exits zero.
            assert_eq!(fs::read(path.join("refusal-observed"))?, b"1");
            assert!(!path.join("stopped").try_exists()?);
        }
        if matches!(
            mode,
            "duplicate"
                | "namespace-refusal"
                | "empty"
                | "digest"
                | "library"
                | "model"
                | "extra"
                | "missing"
                | "partial"
                | "short"
                | "invalid"
                | "early"
        ) {
            assert!(dir.child("private")?.entries()?.is_empty());
            continue;
        }
        until(|| path.join("stopped").exists())?;
        let stopped = fs::read_to_string(path.join("stopped"))?;
        let socket = path.join("private/engine.sock");
        if cfg!(all(
            feature = "gateway-http",
            target_os = "macos",
            target_arch = "x86_64"
        )) && stopped == "LoaderRefused"
        {
            assert!(matches!(
                mode,
                "mapping"
                    | "health"
                    | "vault_chat"
                    | "vault_reject"
                    | "bad200"
                    | "bad503"
                    | "redirect"
                    | "stalled"
                    | "partial_body"
                    | "rebind"
                    | "rekey"
                    | "foreign"
                    | "handoff"
                    | "session"
                    | "unlisted"
                    | "unmapped"
            ));
            assert!(!socket.try_exists()?);
            io::stderr().write_all(b"INTEL_PRESERVATION_LOADER_REFUSED\n")?;
            for marker in ["loading", "ready", "redirected", "rejected"] {
                assert!(!path.join("private").join(marker).try_exists()?);
            }
        } else {
            assert_eq!(stopped, expected);
            match mode {
                "vault_chat" | "vault_reject" | "health" | "session" | "foreign" | "handoff"
                | "unmapped" | "unlisted" | "stalled" | "partial_body" | "redirect" | "bad200"
                | "bad503" => {
                    assert!(!socket.try_exists()?, "left socket for {mode}")
                }
                "impostor" | "rebind" => {
                    assert!(socket.symlink_metadata()?.file_type().is_socket())
                }
                _ => (),
            }
        }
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

#[cfg(feature = "gateway-http")]
fn serve_fixture(key: &str) -> Test {
    use std::{io::Read, os::unix::net::UnixListener};
    let socket = UnixListener::bind("engine.sock")?;
    const READY: (&str, &str, &str) = ("200 OK", "ready", r#"{"status":"ok"}"#);
    const LOADING: &str =
        r#"{"error":{"code":503,"message":"Loading model","type":"unavailable_error"}}"#;
    let replies: &[(&str, &str, &str)] = if Path::new("../redirect").exists() {
        &[("302 Found", "redirected", "{}")]
    } else if Path::new("../bad200").exists() {
        &[("200 OK", "rejected", LOADING)]
    } else if Path::new("../bad503").exists() {
        // A retry would reach a valid response. Refusal must be due to the
        // wrong reason, not a later timeout or a disconnected socket.
        &[
            (
                "503 Loading",
                "rejected",
                r#"{"error":{"code":503,"message":"Model unavailable","type":"unavailable_error"}}"#,
            ),
            READY,
        ]
    } else {
        &[("503 Loading", "loading", LOADING), READY]
    };
    for &(code, marker, body) in replies {
        let (mut client, _) = socket.accept()?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 4096 {
            let mut one = [0];
            client.read_exact(&mut one)?;
            bytes.extend(one);
        }
        let req = String::from_utf8(bytes)?;
        assert!(req.starts_with("GET /health HTTP/1.1\r\n"));
        assert!(
            req.lines()
                .any(|v| v == format!("authorization: Bearer {key}"))
        );
        let partial = Path::new("../partial_body").exists();
        if partial {
            write!(
                client,
                "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{{",
                body.len()
            )?;
        }
        Directory::trusted(fs::File::open(".")?)?.put_new(marker, b"seen")?;
        if partial || Path::new("../stalled").exists() {
            std::thread::sleep(Duration::from_secs(6));
            return Ok(());
        }
        client.write_all(
            format!(
                "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )?;
    }
    if Path::new("../vault_chat").exists() {
        vault_chat::serve(socket, key)?;
    } else if Path::new("../session").exists() || Path::new("../health").exists() {
        forward::serve(socket, key)?;
    }
    Ok(())
}
#[cfg(feature = "gateway-http")]
pub(super) mod forward;
#[cfg(feature = "gateway-http")]
mod vault_chat;
#[cfg(feature = "gateway-http")]
fn check_rekey(mut job: Job) -> Test {
    let name = job
        .credential
        .as_ref()
        .ok_or("missing credential")?
        .file
        .name();
    let path = Path::new("keys").join(name);
    fs::remove_file(&path)?;
    Directory::absolute(&env::current_dir()?.join("keys"))?.put_new(name, b"preserve")?;
    assert!(job.stop().is_err());
    assert!(!Path::new("private/engine.sock").try_exists()?);
    assert!(job.stop().is_err());
    assert_eq!(fs::read(path)?, b"preserve");
    Ok(())
}

#[cfg(feature = "gateway-http")]
fn check_health(job: Job, mode: &str) -> Test {
    use crate::health::Reason;
    use std::{io::Read, os::unix::net::UnixListener};
    let other = if mode == "impostor" {
        let listener = UnixListener::bind("private/engine.sock")?;
        Some(std::thread::spawn(move || -> io::Result<usize> {
            let (mut client, _) = listener
                .accept()
                .map_err(|e| io::Error::other(format!("accept: {e}")))?;
            // On macOS a rejected peer may already be gone before accept
            // returns. SO_RCVTIMEO then fails with EINVAL even at clean EOF.
            let mut fds = [PollFd::new(&client, PollFlags::IN)];
            if poll(
                &mut fds,
                Some(&Timespec {
                    tv_sec: 1,
                    tv_nsec: 0,
                }),
            )? == 0
            {
                return Err(io::ErrorKind::TimedOut.into());
            }
            client.read(&mut [0; 1])
        }))
    } else {
        None
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = rt
        .block_on(async { tokio::time::timeout(Duration::from_secs(3), job.wait_ready()).await })?;
    match (mode, result) {
        ("vault_chat" | "vault_reject", Ok(job)) => rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), vault_chat::exercise(job, mode)).await
        })??,
        ("session", Ok(job)) => rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), forward::session(job)).await
        })??,
        ("health", Ok(job)) => {
            #[cfg(target_os = "macos")]
            assert_eq!(
                job.isolation().protection(),
                crate::isolation::Protection::Partial
            );
            assert!(Path::new("private/loading").exists() && Path::new("private/ready").exists());
            rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(3), forward::exercise(job)).await
            })??;
        }
        ("rekey", Ok(job)) => check_rekey(job)?,
        ("rebind", Ok(mut job)) => {
            fs::rename("private/engine.sock", "private/original.sock")?;
            let _replacement = UnixListener::bind("private/engine.sock")?;
            assert_eq!(job.alive(), Err(Reason::Identity));
            assert!(job.stop().is_err());
            assert!(job.stop().is_err());
        }
        ("stalled" | "partial_body", Err(Reason::Cancelled)) => (),
        ("bad200" | "bad503", Err(Reason::Protocol)) => {
            assert!(Path::new("private/rejected").exists());
            assert!(!Path::new("private/ready").try_exists()?);
            assert!(!Path::new("private/engine.sock").try_exists()?);
        }
        ("redirect", Err(Reason::Protocol)) => assert!(Path::new("private/redirected").exists()),
        ("impostor", Err(Reason::Identity)) => {
            let reader = other.ok_or("missing listener")?;
            until(|| reader.is_finished())?;
            assert_eq!(reader.join().map_err(|_| "reader failed")??, 0);
        }
        (_, Err(reason)) => return Err(format!("unexpected {reason:?}").into()),
        _ => return Err("unexpected readiness".into()),
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn transient_group_denial_is_never_exit_evidence() -> Test {
    assert!(!group_gone(Err(Errno::PERM), Duration::ZERO)?);
    assert!(!group_gone(Ok(()), Duration::ZERO)?);
    assert!(group_gone(Err(Errno::SRCH), Duration::from_millis(10))?);
    assert!(
        matches!(group_gone(Err(Errno::PERM),Duration::from_secs(2)),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(group_gone(Ok(()),Duration::from_secs(2)),Err(e) if e.kind()==io::ErrorKind::TimedOut)
    );
    assert!(group_gone(Err(Errno::INVAL), Duration::ZERO).is_err());
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_restrictions() {
    // The owner must still be able to inspect and clean the key directory.
    // Neither the engine nor descendants may change it or model data.
    let denied = |path: &str| {
        matches!(fs::OpenOptions::new().write(true).open(path),
        Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    };
    assert_eq!(
        fs::read("../watch-fixture").ok().as_deref(),
        Some(b"fixture".as_slice())
    );
    assert!(denied("../watch-fixture"));
    assert_eq!(
        fs::read("../approved (fixture).dylib").ok().as_deref(),
        Some(b"inert library".as_slice())
    );
    assert!(denied("../approved (fixture).dylib"));
    for unapproved in ["../unrelated", "../private/../unrelated"] {
        assert!(matches!(fs::read(unapproved),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    }
    assert!(matches!(fs::read_dir("../keys"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    assert!(
        matches!(fs::OpenOptions::new().create_new(true).write(true).open("../keys/side-effect"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    use std::net::{TcpListener, UdpSocket};
    use std::os::unix::net::UnixListener;
    for address in ["127.0.0.1:0", "[::1]:0"] {
        assert!(
            matches!(TcpListener::bind(address),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
        assert!(
            matches!(UdpSocket::bind(address),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
    }
    assert!(
        matches!(UnixListener::bind("sibling.sock"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
}

#[test]
#[ignore = "private subprocess for sandbox comparisons"]
fn network_probe() {
    if Path::new("../watch-fixture").is_file() {
        std::process::exit(i32::from(network_probe_exit()));
    }
}

#[test]
fn only_a_single_positive_no_new_privs_field_qualifies() {
    assert!(no_new_privs(b"Name:\tbad\xff\nNoNewPrivs:\t1\nOther: 0\n"));
    for invalid in [
        "",
        "NoNewPrivs: 0",
        "NoNewPrivs: 10",
        "NotNoNewPrivs: 1",
        "NoNewPrivs: 1\nNoNewPrivs: 1",
        "NoNewPrivs: 0\nNoNewPrivs: 1",
    ] {
        assert!(!no_new_privs(invalid.as_bytes()));
    }
    assert!(!no_new_privs(
        format!("NoNewPrivs: 1\n{}", "x".repeat(65536)).as_bytes()
    ));
}

#[cfg(target_os = "linux")]
fn verify_file_access() -> Test {
    fs::read_dir(".")?.collect::<Result<Vec<_>, _>>()?;
    for outside in ["..", "../keys", "../private/../keys", "/proc/self/fd", "/"] {
        assert!(
            matches!(fs::read_dir(outside), Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
    }
    assert!(rustix::thread::no_new_privs()?);
    for relative in [
        "../watch-fixture",
        "../approved (fixture).dylib",
        "../unrelated",
    ] {
        assert!(fs::metadata(relative)?.is_file());
        assert!(
            matches!(fs::OpenOptions::new().write(true).open(relative),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
    }
    assert!(
        matches!(fs::OpenOptions::new().create_new(true).write(true).open("../escape"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(std::os::unix::fs::symlink("../watch-fixture","link"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read("../watch-fixture")?, b"fixture");
    assert_eq!(fs::read("../approved (fixture).dylib")?, b"inert library");
    assert!(
        matches!(fs::File::open("../unrelated"),Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn executable_mapping_does_not_authorize_launch() -> Test {
    // Use two harmless system tools. Grant both the same read and executable
    // mapping permissions that a server and one of its libraries receive.
    let profile = format!(
        "{}\n(allow file-read-data file-map-executable (literal (param \"RLQ_LIB_0\")))\n",
        include_str!("macos.sb")
    );
    let run = |program: &str| {
        Command::new("/usr/bin/sandbox-exec")
            .env_clear()
            .current_dir("/")
            .args([
                "-D",
                "RLQ_SOCKET=/private/tmp/unused.sock",
                "-D",
                "RLQ_WORK=/private/tmp/unused-work",
                "-D",
                "RLQ_KEY=/private/tmp/unused-key",
                "-D",
                "RLQ_PROGRAM=/usr/bin/true",
                "-D",
                "RLQ_LIB_0=/bin/echo",
                "-p",
                &profile,
                program,
            ])
            .output()
    };
    assert!(run("/usr/bin/true")?.status.success());
    let denied = run("/bin/echo")?;
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty() && !denied.stderr.is_empty());
    Ok(())
}
