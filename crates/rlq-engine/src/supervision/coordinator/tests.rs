//! Re-exec inert Rust watchers over unnamed socket pairs. Never grant a
//! fixture permission to run a model or use a personal profile.
use super::*;
use crate::{
    gateway::http::client_fixture::{EVENTS, RESPONSES},
    supervision::{DiagnosticKey, Watcher, relay},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{Command, Stdio},
    sync::Mutex,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

const NAME: &str = "RLQ_TEST_RELAY_TARGET";
const CLIENT: TextClient = TextClient::ClaudeCode;
fn binding(name: &str) -> String {
    rlq_vault::records::digest(name.as_bytes())
}

#[test]
#[ignore = "private inert relay subprocess"]
fn child() -> io::Result<()> {
    let name = std::env::var(NAME).map_err(|_| io::ErrorKind::InvalidInput)?;
    let pid = rustix::process::getppid()
        .ok_or(io::ErrorKind::BrokenPipe)?
        .as_raw_pid() as u32;
    let owner = Watcher::arm(pid)?;
    let mut socket = UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    socket.write_all(&[255])?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let hash = binding(&name);
        let (protocol, events) = match std::env::var("RLQ_TEST_PROTOCOL").as_deref() {
            Ok("/v1/responses") => (TextClient::Codex, RESPONSES),
            Ok("/v1/messages") => (CLIENT, EVENTS),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        let job = relay::serve_fixture(socket, &hash, protocol, async |v: Value| {
            assert_eq!(v.get("model").and_then(Value::as_str), Some(name.as_str()));
            assert!(v.get("metadata").is_none() && v.get("tools").is_none());
            Ok(Reply::Events(axum::body::Body::from(
                events
                    .replace("sample", &name)
                    .replace("synthetic-route-ok", &format!("synthetic-route-ok-{name}")),
            )))
        });
        let mut job = std::pin::pin!(job);
        let start = std::time::Instant::now();
        while owner.ensure_owner().is_ok() {
            assert!(start.elapsed() < Duration::from_secs(60));
            if let Ok(status) = timeout(Duration::from_millis(10), &mut job).await {
                return status;
            }
        }
        Ok(())
    })
}

struct Inert {
    protocol: TextClient,
    name: String,
    hash: String,
    log: Arc<Mutex<Vec<String>>>,
    stall: bool,
    failed_stop: bool,
}
impl Inert {
    fn record(&self, event: &str) -> io::Result<()> {
        self.log
            .lock()
            .map_err(|_| io::ErrorKind::Other)?
            .push(format!("{event} {}", self.name));
        Ok(())
    }
}
impl Source for Inert {
    fn target(&self) -> Target {
        Target {
            content: self.name.clone(),
            runtime: "fixture".into(),
            context: 512,
            parallelism: 1,
            bytes: 1,
            routes: vec![self.protocol.route().into()],
        }
    }
    fn binding(&self) -> &str {
        &self.hash
    }
    fn run(
        &self,
        live: &dyn Fn() -> bool,
        ready: impl FnOnce(UnixStream) -> io::Result<()>,
    ) -> io::Result<()> {
        self.record("start")?;
        if self.stall {
            while live() {
                thread::sleep(Duration::from_millis(5));
            }
            self.record("cancel")?;
            if self.failed_stop {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            return Ok(());
        }
        let (mut socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_secs(4)))?;
        let mut child = Command::new(std::env::current_exe()?)
            .env_clear()
            .env(NAME, &self.name)
            .env("RLQ_TEST_PROTOCOL", self.protocol.route())
            .args([
                "--ignored",
                "--exact",
                "supervision::coordinator::tests::child",
                "--nocapture",
            ])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(OwnedFd::from(peer)))
            .spawn()?;
        let attempt = (|| {
            DiagnosticKey::generate()?
                .provision(child.stdin.as_mut().ok_or(io::ErrorKind::BrokenPipe)?)?;
            let mut marker = [0];
            for _ in 0..1024 {
                socket.read_exact(&mut marker)?;
                if marker == [255] {
                    break;
                }
            }
            assert_eq!(marker, [255]);
            socket.set_read_timeout(None)?;
            ready(socket)?;
            while live() && child.try_wait()?.is_none() {
                thread::sleep(Duration::from_millis(5));
            }
            Ok::<_, io::Error>(())
        })();
        drop(child.stdin.take());
        let exit = child.wait()?;
        attempt?;
        assert!(exit.success());
        self.record("exit")
    }
}

#[test]
fn cold_start_refusal_releases_only_after_confirmed_stop() -> io::Result<()> {
    struct Admission {
        hash: String,
        available: AtomicBool,
        uncertain: bool,
    }
    impl Source for Admission {
        fn target(&self) -> Target {
            Target {
                content: "sample".into(),
                runtime: "fixture".into(),
                context: 512,
                parallelism: 1,
                bytes: 1,
                routes: vec![CLIENT.route().into()],
            }
        }
        fn binding(&self) -> &str {
            &self.hash
        }
        fn run(
            &self,
            live: &dyn Fn() -> bool,
            ready: impl FnOnce(UnixStream) -> io::Result<()>,
        ) -> io::Result<()> {
            if !self.available.load(Ordering::Acquire) {
                // No child, no relay and no readiness on a clean preflight refusal.
                if self.uncertain {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                return Ok(());
            }
            let (socket, peer) = UnixStream::pair()?;
            ready(socket)?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async {
                    let relay = relay::serve_fixture(peer, &self.hash, CLIENT, async |_| {
                        Err(Denied::Unavailable)
                    });
                    let mut relay = std::pin::pin!(relay);
                    while live() {
                        if let Ok(exit) = timeout(Duration::from_millis(5), &mut relay).await {
                            return exit;
                        }
                    }
                    Ok(())
                })
        }
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for uncertain in [false, true] {
                let source = Arc::new(Admission {
                    hash: binding("sample"),
                    available: AtomicBool::new(false),
                    uncertain,
                });
                let target = source.target();
                let name = &target.content;
                let coordinator = Coordinator {
                    client: CLIENT,
                    sources: BTreeMap::from([(name.clone(), source.clone())]),
                    running: RefCell::default(),
                };
                let key = binding("turn");
                let unavailable = Err(Denied::Unavailable);
                assert_eq!(coordinator.start(&target, &key).await, unavailable);
                source.available.store(true, Ordering::Release);
                // Restored capacity cannot override a pending or uncertain stop.
                assert_eq!(coordinator.start(&target, &key).await, unavailable);
                if uncertain {
                    for _ in 0..2 {
                        assert_eq!(coordinator.stop(name).await, unavailable);
                        assert_eq!(coordinator.start(&target, &key).await, unavailable);
                    }
                    continue;
                }
                assert_eq!(coordinator.stop(name).await, Ok(()));
                assert!(coordinator.running.borrow().is_empty());
                assert_eq!(coordinator.start(&target, &key).await, Ok(()));
                assert_eq!(coordinator.stop(name).await, Ok(()));
                assert!(coordinator.running.borrow().is_empty());
            }
        });
    Ok(())
}

async fn turn(router: &Router<Coordinator<Inert>>, name: &str) -> io::Result<()> {
    let address = router.address();
    let key = router
        .private_key()
        .ok_or(io::ErrorKind::PermissionDenied)?;
    let request = json!({"model":name,"tools":[],"metadata":{"user_id":"private-marker"},
        "max_tokens":16,"stream":true,"system":[{"type":"text","text":"sys"}],
        "messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]})
    .to_string();
    let client = async {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        stream.write_all(format!("POST /v1/messages?beta=true HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{request}",request.len()).as_bytes()).await?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).await?;
        assert!(reply.starts_with("HTTP/1.1 200 "));
        assert!(
            reply.contains(&format!("\"model\":\"{name}\""))
                && reply.contains("synthetic-route-ok")
        );
        assert!(!reply.contains(key) && !reply.contains("private-marker"));
        Ok::<_, io::Error>(())
    };
    timeout(
        Duration::from_secs(10),
        futures_util::future::try_join(router.serve_one(), client),
    )
    .await??;
    Ok(())
}

#[test]
#[ignore = "loopback and isolated subprocesses"]
fn socket_policy_watchers_switch_and_reuse() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for capacity in [1, 2] {
                let log = Arc::new(Mutex::new(Vec::new()));
                let sources = ["alpha", "beta"].map(|name| {
                    Arc::new(Inert {
                        protocol: CLIENT,
                        name: name.into(),
                        hash: binding(name),
                        log: log.clone(),
                        stall: false,
                        failed_stop: false,
                    })
                });
                let mut router =
                    Coordinator::bind(0, CLIENT, sources.into(), capacity, 2, None).await?;
                assert!(matches!(router.warm("other").await, Err(Denied::Forbidden)));
                router
                    .warm("alpha")
                    .await
                    .map_err(|_| io::ErrorKind::Other)?;
                for name in ["alpha", "alpha", "beta", "alpha"] {
                    turn(&router, name).await?;
                }
                router.shutdown(Duration::from_secs(3)).await?;
                assert!(router.private_key().is_none());
                let trace = log.lock().map_err(|_| io::ErrorKind::Other)?;
                if capacity == 1 {
                    assert_eq!(
                        *trace,
                        [
                            "start alpha",
                            "exit alpha",
                            "start beta",
                            "exit beta",
                            "start alpha",
                            "exit alpha"
                        ]
                    );
                } else {
                    assert_eq!(
                        trace.get(..2),
                        Some(["start alpha".into(), "start beta".into()].as_slice())
                    );
                    assert_eq!(trace.len(), 4);
                    for name in ["alpha", "beta"] {
                        assert!(trace.contains(&format!("exit {name}")))
                    }
                }
            }
            Ok(())
        })
}

#[test]
#[ignore = "disposable loopback sockets"]
fn socket_policy_watchers_keep_uncertain_stops_charged() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for failed_stop in [false, true] {
                let log = Arc::new(Mutex::new(Vec::new()));
                let source = Arc::new(Inert {
                    protocol: CLIENT,
                    name: "a".into(),
                    hash: binding("a"),
                    log: log.clone(),
                    stall: true,
                    failed_stop,
                });
                let mut router = Coordinator::bind(0, CLIENT, vec![source], 1, 1, None).await?;
                assert!(
                    timeout(Duration::from_millis(50), router.warm("a"))
                        .await
                        .is_err()
                );
                for _ in 0..2 {
                    assert_eq!(
                        router.shutdown(Duration::from_millis(250)).await.is_err(),
                        failed_stop
                    );
                    assert!(router.private_key().is_none());
                }
                assert_eq!(
                    *log.lock().map_err(|_| io::ErrorKind::Other)?,
                    ["start a", "cancel a"]
                );
            }
            Ok(())
        })
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "tests/contracts/serving.py qualifies both installed clients first"]
fn signed_comparison() -> io::Result<()> {
    use crate::{gateway::TurnKey, supervision::ClientTurn};
    let denied = io::ErrorKind::PermissionDenied;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for (protocol, path) in [
                (
                    TextClient::ClaudeCode,
                    std::env::home_dir()
                        .ok_or(denied)?
                        .join(".local/bin/claude"),
                ),
                (
                    TextClient::Codex,
                    std::path::PathBuf::from("/opt/homebrew/bin/codex"),
                ),
            ] {
                let log = Arc::new(Mutex::new(Vec::new()));
                let sources = ["alpha", "beta"].map(|name| {
                    Arc::new(Inert {
                        protocol,
                        name: name.into(),
                        hash: binding(name),
                        log: log.clone(),
                        stall: false,
                        failed_stop: false,
                    })
                });
                let mut router = Coordinator::bind(0, protocol, sources.into(), 1, 2, None).await?;
                let port = router.address().port();
                let a = TurnKey::generate().map_err(|_| denied)?;
                let b = TurnKey::generate().map_err(|_| denied)?;
                router
                    .limit_pair([
                        ("alpha".into(), a.fingerprint()),
                        ("beta".into(), b.fingerprint()),
                    ])
                    .map_err(|_| denied)?;
                router.warm("alpha").await.map_err(|_| denied)?;
                let clients = tokio::task::spawn_blocking(move || {
                    for (model, key) in [("alpha", a), ("beta", b)] {
                        let turn = ClientTurn {
                            model,
                            port,
                            context: 4096,
                            prompt: "Return the fixture marker.",
                        };
                        let reply = protocol.ask_local(&path, turn, key.as_str(), &|| true)?;
                        assert!(reply == format!("synthetic-route-ok-{model}"));
                    }
                    Ok::<_, io::Error>(())
                });
                let mut result = None;
                router
                    .run_until(
                        async {
                            result = Some(clients.await);
                        },
                        Duration::from_secs(5),
                    )
                    .await?;
                result.ok_or(denied)???;
                assert!(router.private_key().is_none());
                assert_eq!(
                    *log.lock().map_err(|_| denied)?,
                    ["start alpha", "exit alpha", "start beta", "exit beta"]
                );
            }
            Ok(())
        })
}
