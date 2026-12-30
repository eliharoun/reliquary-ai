use super::*;
use std::cell::{Cell, RefCell};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const PATH: &str = "/v1/completions";
#[derive(Default)]
struct Fake {
    trace: RefCell<Vec<String>>,
    stall_start: Cell<bool>,
    stall_stop: Cell<bool>,
    stalled_target: Cell<Option<&'static str>>,
    fail_stop: Cell<bool>,
    fail_start: Cell<bool>,
    retain: RefCell<Option<Lease>>,
    keys: RefCell<BTreeMap<String, String>>,
}
impl Supervisor for Fake {
    async fn start(&self, t: &Target, key: &str) -> Result<(), Denied> {
        self.trace.borrow_mut().push(format!("start {}", t.content));
        self.keys.borrow_mut().insert(t.content.clone(), key.into());
        if self.stall_start.get() {
            std::future::pending::<()>().await;
        }
        if self.fail_start.replace(false) {
            return Err(Denied::Unavailable);
        }
        Ok(())
    }
    async fn stop(&self, content: &str) -> Result<(), Denied> {
        self.trace.borrow_mut().push(format!("stop {content}"));
        if self.stall_stop.get() || self.stalled_target.get() == Some(content) {
            std::future::pending::<()>().await;
        }
        if self.fail_stop.replace(false) {
            return Err(Denied::Unavailable);
        }
        Ok(())
    }
    async fn dispatch(
        &self,
        t: &Target,
        call: Dispatch<'_>,
        lease: Lease,
    ) -> Result<Reply, Denied> {
        assert_eq!(
            self.keys.borrow().get(&t.content).map(String::as_str),
            Some(call.upstream_key)
        );
        let prompt = call.body.as_ref().and_then(|b| b.get("prompt")?.as_str());
        match prompt {
            Some("lost_runtime") => {
                self.trace.borrow_mut().push(format!("lost {}", t.content));
                return Err(Denied::Unavailable);
            }
            Some("bad_input") => {
                self.trace
                    .borrow_mut()
                    .push(format!("reject {}", t.content));
                return Err(Denied::BadRequest);
            }
            Some("hold") => {
                self.retain.replace(Some(lease));
            }
            _ => {}
        }
        self.trace.borrow_mut().push(format!("serve {}", t.content));
        if call
            .body
            .as_ref()
            .and_then(|b| b.get("stream"))
            .and_then(|s| s.as_bool())
            == Some(true)
        {
            return Ok(Reply::Events(Body::from("data: [DONE]\n\n")));
        }
        Ok(Reply::Json(Body::from("{}")))
    }
}
fn target(name: &str, bytes: u64) -> Target {
    Target {
        content: name.into(),
        runtime: "cpu".into(),
        context: 512,
        bytes,
        parallelism: 1,
        routes: vec![PATH.into()],
    }
}
fn ticket() -> Lease {
    Lease(Arc::new(Ticket {
        id: 1,
        state: Arc::new(Mutex::new(State {
            next: 1,
            pool: Pool::new(1, 1),
        })),
    }))
}
#[test]
fn heartbeat_never_splits_frames_or_json() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for events in [false, true] {
                let lease = ticket();
                let weak = Arc::downgrade(&lease.0);
                let bytes = axum::body::Bytes::from_static(b"data: frag");
                let first = stream::iter([Ok::<_, io::Error>(bytes)]);
                let body = Body::from_stream(first.chain(stream::pending()));
                let mut frames =
                    held(body, lease, events, Duration::from_millis(5)).into_data_stream();
                assert!(frames.next().await.is_some());
                assert!(
                    timeout(Duration::from_millis(30), frames.next())
                        .await
                        .is_err()
                );
                assert!(weak.upgrade().is_some());
                drop(frames);
                assert!(weak.upgrade().is_none());
            }
            let pending = Body::from_stream(stream::pending::<io::Result<axum::body::Bytes>>());
            let mut frames =
                held(pending, ticket(), true, Duration::from_millis(5)).into_data_stream();
            let frame = timeout(Duration::from_secs(1), frames.next())
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?
                .ok_or(io::ErrorKind::UnexpectedEof)?
                .map_err(io::Error::other)?;
            assert_eq!(frame.as_ref(), EVENT_STREAM_HEARTBEAT);
            Ok(())
        })
}

async fn post(
    address: SocketAddrV4,
    key: &str,
    model: &str,
    prompt: &str,
) -> io::Result<tokio::net::TcpStream> {
    let body = serde_json::json!({"model":model,"prompt":prompt}).to_string();
    let request = format!(
        "POST {PATH} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    stream.write_all(request.as_bytes()).await?;
    Ok(stream)
}
async fn client(
    address: SocketAddrV4,
    key: String,
    model: &str,
    prompt: &str,
) -> io::Result<String> {
    let mut stream = post(address, &key, model, prompt).await?;
    let mut out = String::new();
    stream.read_to_string(&mut out).await?;
    Ok(out)
}
async fn send(r: &Router<Fake>, model: &str, prompt: &str, status: u16) -> io::Result<()> {
    let key = r
        .private_key()
        .ok_or(io::ErrorKind::InvalidData)?
        .to_owned();
    let pair = futures_util::future::join(
        r.serve_one(),
        client(r.address(), key.clone(), model, prompt),
    );
    let (result, reply) = timeout(Duration::from_secs(3), pair)
        .await
        .map_err(|_| io::ErrorKind::TimedOut)?;
    result?;
    let reply = reply?;
    assert!(reply.starts_with(&format!("HTTP/1.1 {status} ")));
    assert_eq!(reply.contains("retry-after: 5"), status == 503);
    assert!(!reply.contains(&key));
    Ok(())
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_saturated_listener_authenticates_overflow_and_recovers() -> io::Result<()> {
    use futures_util::future::{Either, select};
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(
                0,
                vec![target("a", 1), target("b", 1), target("c", 1)],
                1,
                // Leave room in the model queue so only the connection
                // admission bound can reject the authorized overflow.
                crate::pool::MAX_PARALLELISM + 1,
                None,
                Fake::default(),
            )
            .await?;
            let address = router.address();
            let key = router
                .private_key()
                .ok_or(io::ErrorKind::InvalidData)?
                .to_owned();
            let exercise = async {
                // The response has finished, but the supervisor still owns A.
                // Hold every ordinary connection in B's admission queue.
                let first = client(address, key.clone(), "a", "hold").await?;
                assert!(first.starts_with("HTTP/1.1 200 "));
                let mut waiting = std::collections::VecDeque::new();
                for _ in 0..crate::pool::MAX_PARALLELISM {
                    let before = lock(&router.state).map_err(|_| io::ErrorKind::Other)?.next;
                    waiting.push_back(post(address, &key, "b", "queued").await?);
                    while lock(&router.state).is_ok_and(|state| state.next == before) {
                        sleep(Duration::from_millis(2)).await;
                    }
                }
                let head = || {
                    lock(&router.state)
                        .ok()
                        .and_then(|s| s.pool.front().cloned())
                };
                let queued = head().ok_or(io::ErrorKind::InvalidData)?;
                assert_eq!(queued.content, "b");
                assert_eq!(router.admissions.available_permits(), 0);
                for (credential, model, status) in [
                    ("invalid", "b", 403),
                    (key.as_str(), "unknown", 403),
                    (key.as_str(), "c", 503),
                ] {
                    let reply = timeout(
                        Duration::from_secs(2),
                        client(address, credential.into(), model, "private-overflow"),
                    )
                    .await
                    .map_err(|_| io::ErrorKind::TimedOut)??;
                    assert!(reply.starts_with(&format!("HTTP/1.1 {status} ")));
                    assert_eq!(reply.contains("retry-after: 5"), status == 503);
                    assert!(!reply.contains(&key) && !reply.contains("private-overflow"));
                    assert_eq!(head().as_ref(), Some(&queued));
                }
                assert_eq!(*router.supervisor.trace.borrow(), ["start a", "serve a"]);
                drop(waiting.pop_front());
                while head().as_ref() == Some(&queued) {
                    sleep(Duration::from_millis(2)).await;
                }
                assert!(head().is_some_and(|r| r.content == "b"));
                drop(waiting);
                while head().is_some() {
                    sleep(Duration::from_millis(2)).await;
                }
                assert_eq!(
                    router.admissions.available_permits(),
                    crate::pool::MAX_PARALLELISM
                );
                drop(router.supervisor.retain.take());
                let recovered = client(address, key, "c", "fresh").await?;
                assert!(recovered.starts_with("HTTP/1.1 200 "));
                assert_eq!(
                    *router.supervisor.trace.borrow(),
                    ["start a", "serve a", "stop a", "start c", "serve c"]
                );
                Ok::<_, io::Error>(())
            };
            // Exercise the real accept loop, never an extra serve_one future.
            let run = select(Box::pin(exercise), Box::pin(router.serve()));
            match timeout(Duration::from_secs(12), run)
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?
            {
                Either::Left((result, _)) => result?,
                Either::Right(_) => return Err(io::ErrorKind::UnexpectedEof.into()),
            }
            router.shutdown(Duration::from_secs(1)).await
        })
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_dispatch_failure_restarts_without_replay() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut r = Router::bind(0, vec![target("a", 1)], 1, 1, None, Fake::default()).await?;
            send(&r, "a", "bad_input", 400).await?;
            send(&r, "a", "valid", 200).await?;
            assert_eq!(
                *r.supervisor.trace.borrow(),
                ["start a", "reject a", "serve a"]
            );

            // A failed dispatch may already have reached the runtime. Only
            // the next client request can be served on a fresh instance.
            r.supervisor.trace.borrow_mut().clear();
            send(&r, "a", "lost_runtime", 503).await?;
            send(&r, "a", "next", 200).await?;
            assert_eq!(
                *r.supervisor.trace.borrow(),
                ["lost a", "stop a", "start a", "serve a"]
            );

            // An unconfirmed stop cannot free the slot for another start.
            r.supervisor.trace.borrow_mut().clear();
            send(&r, "a", "lost_runtime", 503).await?;
            r.supervisor.fail_stop.set(true);
            send(&r, "a", "blocked", 503).await?;
            assert_eq!(*r.supervisor.trace.borrow(), ["lost a", "stop a"]);
            send(&r, "a", "retry", 200).await?;
            assert_eq!(
                *r.supervisor.trace.borrow(),
                ["lost a", "stop a", "stop a", "start a", "serve a"]
            );
            r.shutdown(Duration::from_secs(1)).await
        })
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_switching() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let r = Router::bind(
                0,
                vec![target("a", 10), target("b", 10), target("big", 11)],
                10,
                1,
                Some(Duration::ZERO),
                Fake::default(),
            )
            .await?;
            let s = &r.supervisor;
            send(&r, "unknown", "", 403).await?;
            send(&r, "big", "", 503).await?;
            assert!(s.trace.borrow().is_empty());
            send(&r, "a", "hold", 200).await?;
            assert!(matches!(r.expire_one().await, Ok(false)));
            let key = r
                .private_key()
                .ok_or(io::ErrorKind::InvalidData)?
                .to_owned();
            let waiting = tokio::spawn(client(r.address(), key, "b", ""));
            let mut pending = Box::pin(r.serve_one());
            assert!(
                timeout(Duration::from_millis(150), &mut pending)
                    .await
                    .is_err()
            );
            assert!(lock(&r.state).is_ok_and(|s| s.pool.front().is_some_and(|q| q.content == "b")));
            send(&r, "b", "", 503).await?;
            waiting.abort();
            let _ = waiting.await;
            assert!(timeout(Duration::from_secs(2), &mut pending).await.is_ok());
            assert!(lock(&r.state).is_ok_and(|s| s.pool.front().is_none()));
            drop(pending);
            assert_eq!(*s.trace.borrow(), ["start a", "serve a"]);
            let (result, ()) = futures_util::future::join(send(&r, "b", "hold", 200), async {
                sleep(Duration::from_millis(150)).await;
                assert!(
                    lock(&r.state).is_ok_and(|s| s.pool.front().is_some_and(|q| q.content == "b"))
                );
                assert_eq!(*s.trace.borrow(), ["start a", "serve a"]);
                drop(s.retain.take());
            })
            .await;
            result?;
            assert_ne!(s.keys.borrow().get("a"), s.keys.borrow().get("b"));
            assert_eq!(
                *s.trace.borrow(),
                ["start a", "serve a", "stop a", "start b", "serve b"]
            );
            drop(s.retain.take());
            s.fail_stop.set(true);
            send(&r, "a", "", 503).await?;
            s.fail_start.set(true);
            send(&r, "a", "", 503).await?;
            send(&r, "a", "", 200).await?;
            send(&r, "a", "", 200).await?;
            assert_ne!(s.keys.borrow().get("a"), s.keys.borrow().get("b"));
            assert!(matches!(r.expire_one().await, Ok(true)));
            assert_eq!(
                *s.trace.borrow(),
                [
                    "start a", "serve a", "stop a", "start b", "serve b", "stop b", "stop b",
                    "start a", "stop a", "start a", "serve a", "serve a", "stop a"
                ]
            );
            Ok(())
        })
}

#[cfg(unix)]
#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_file_revocation() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::{fsx::Directory, layout::Vault};
    let base = std::env::temp_dir().canonicalize()?;
    let nonce = crate::gateway::secret().map_err(|_| io::Error::other("entropy"))?;
    let tmp = base.join(&nonce);
    let root = Directory::absolute(&base)?.mkdir(&nonce)?;
    let home = root.mkdir("home")?;
    let identity = home.identity_key(true)?;
    let vault = Vault::create(&root, "vault", "test", &identity, b"fixture")?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(
                0,
                vec![target("a", 1), target("b", 1)],
                1,
                2,
                None,
                Fake::default(),
            )
            .await?;
            let file = router
                .issue_file(&tmp.join("home"), &tmp.join("vault"), vault)
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            let key = std::fs::read_to_string(&file)?;
            send(&router, "a", "hold", 200).await?;
            let mut pending = Box::pin(router.serve_one());
            let waiting = tokio::spawn(client(router.address(), key.clone(), "b", ""));
            assert!(
                timeout(Duration::from_millis(150), &mut pending)
                    .await
                    .is_err()
            );
            assert!(lock(&router.state).is_ok_and(|s| s.pool.front().is_some()));
            std::fs::remove_file(file)?;
            timeout(Duration::from_secs(2), &mut pending)
                .await
                .map_err(|_| io::ErrorKind::TimedOut)??;
            drop(pending);
            let reply = waiting.await??;
            assert!(reply.is_empty() || reply.starts_with("HTTP/1.1 403 "));
            assert!(!reply.contains(&key));
            assert!(router.private_key().is_none());
            assert!(lock(&router.state).is_ok_and(|s| s.pool.front().is_none()));
            assert_eq!(*router.supervisor.trace.borrow(), ["start a", "serve a"]);
            drop(router.supervisor.retain.take());
            let (server, replay) = futures_util::future::join(
                router.serve_one(),
                client(router.address(), key, "a", ""),
            )
            .await;
            server?;
            assert!(replay?.starts_with("HTTP/1.1 403 "));
            Ok::<_, io::Error>(())
        })?;
    std::fs::remove_dir_all(tmp)?;
    Ok(())
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_idle_maintenance() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let r = Router::bind(
                0,
                vec![target("a", 10), target("b", 10)],
                20,
                1,
                Some(Duration::from_millis(50)),
                Fake::default(),
            )
            .await?;
            let key = r
                .private_key()
                .ok_or(io::ErrorKind::InvalidData)?
                .to_owned();
            let run = async {
                let stalled = tokio::net::TcpStream::connect(r.address()).await?;
                let (a, b) = futures_util::future::join(
                    client(r.address(), key.clone(), "a", "hold"),
                    client(r.address(), key, "b", ""),
                )
                .await;
                assert!(a?.starts_with("HTTP/1.1 200"));
                assert!(b?.starts_with("HTTP/1.1 200"));
                let s = &r.supervisor;
                while !s.trace.borrow().iter().any(|v| v == "stop b") {
                    sleep(Duration::from_millis(20)).await;
                }
                assert!(!s.trace.borrow().iter().any(|v| v == "stop a"));
                s.fail_stop.set(true);
                drop(s.retain.take());
                drop(stalled);
                while s.trace.borrow().iter().filter(|v| *v == "stop a").count() < 2 {
                    sleep(Duration::from_millis(20)).await;
                }
                Ok::<(), io::Error>(())
            };
            match timeout(
                Duration::from_secs(4),
                futures_util::future::select(Box::pin(run), Box::pin(r.serve())),
            )
            .await
            {
                Ok(futures_util::future::Either::Left((result, _))) => result,
                _ => Err(io::ErrorKind::TimedOut.into()),
            }
        })
}

#[cfg(unix)]
#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_revoke_during_shutdown() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::{fsx::Directory, layout::Vault};
    let base = std::env::temp_dir().canonicalize()?;
    let nonce = crate::gateway::secret().map_err(|_| io::Error::other("entropy"))?;
    let tmp = base.join(&nonce);
    let root = Directory::absolute(&base)?.mkdir(&nonce)?;
    let home = root.mkdir("home")?;
    let identity = home.identity_key(true)?;
    let vault = Vault::create(&root, "vault", "test", &identity, b"fixture")?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(
                0,
                vec![target("a", 1)],
                1,
                1,
                Some(Duration::ZERO),
                Fake::default(),
            )
            .await?;
            let file = router
                .issue_file(&tmp.join("home"), &tmp.join("vault"), vault)
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            send(&router, "a", "", 200).await?;
            router.supervisor.stall_stop.set(true);
            let mut serving = Box::pin(router.serve());
            timeout(Duration::from_secs(2), async {
                while router.supervisor.trace.borrow().len() < 3 {
                    if timeout(Duration::from_millis(20), &mut serving)
                        .await
                        .is_ok()
                    {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                }
                Ok::<_, io::Error>(())
            })
            .await
            .map_err(|_| io::ErrorKind::TimedOut)??;
            std::fs::remove_file(file)?;
            let end = timeout(Duration::from_secs(1), &mut serving)
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?;
            assert!(matches!(end, Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
            drop(serving);
            router.supervisor.stall_stop.set(false);
            assert!(matches!(router.expire_one().await, Ok(true)));
            assert_eq!(
                *router.supervisor.trace.borrow(),
                ["start a", "serve a", "stop a", "stop a"]
            );
            Ok::<_, io::Error>(())
        });
    std::fs::remove_dir_all(tmp)?;
    Ok(result?)
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_warm_models_resume_independently() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut r = Router::bind(
                0,
                vec![target("a", 10), target("b", 10)],
                20,
                2,
                None,
                Fake::default(),
            )
            .await?;
            send(&r, "a", "hold", 200).await?;
            let held_a = r
                .supervisor
                .retain
                .take()
                .ok_or(io::ErrorKind::InvalidData)?;
            send(&r, "b", "hold", 200).await?;
            let mut next_a = Box::pin(send(&r, "a", "next", 200));
            assert!(
                timeout(Duration::from_millis(150), &mut next_a)
                    .await
                    .is_err()
            );
            let mut next_b = Box::pin(send(&r, "b", "next", 200));
            assert!(
                timeout(Duration::from_millis(150), &mut next_b)
                    .await
                    .is_err()
            );
            send(&r, "b", "overflow", 503).await?;
            drop(r.supervisor.retain.take());
            next_b.await?;
            assert!(lock(&r.state).is_ok_and(|s| s.pool.front().is_some_and(|q| q.content == "a")));
            assert_eq!(
                *r.supervisor.trace.borrow(),
                ["start a", "serve a", "start b", "serve b", "serve b"]
            );
            drop(held_a);
            next_a.await?;
            r.shutdown(Duration::from_secs(1)).await?;
            Ok(())
        })
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_same_model_capacity() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let r = Router::bind(
                0,
                vec![target("a", 10)],
                10,
                1,
                Some(Duration::ZERO),
                Fake::default(),
            )
            .await?;
            send(&r, "a", "hold", 200).await?;
            let mut next = Box::pin(send(&r, "a", "next", 200));
            assert!(
                timeout(Duration::from_millis(150), &mut next)
                    .await
                    .is_err()
            );
            assert!(lock(&r.state).is_ok_and(|s| s.pool.front().is_some_and(|q| q.content == "a")));
            assert!(matches!(r.expire_one().await, Ok(false)));
            send(&r, "a", "overflow", 503).await?;
            assert_eq!(*r.supervisor.trace.borrow(), ["start a", "serve a"]);
            drop(r.supervisor.retain.take());
            next.await?;
            assert_eq!(
                *r.supervisor.trace.borrow(),
                ["start a", "serve a", "serve a"]
            );
            assert!(matches!(r.expire_one().await, Ok(true)));
            Ok(())
        })
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_shutdown_waits_for_leases_and_retries_uncertain_stops() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(
                0,
                vec![target("a", 1), target("b", 1)],
                2,
                2,
                None,
                Fake::default(),
            )
            .await?;
            let address = router.address();
            send(&router, "a", "hold", 200).await?;
            send(&router, "b", "", 200).await?;
            router.supervisor.stall_stop.set(true);
            assert_eq!(
                router
                    .shutdown(Duration::from_millis(150))
                    .await
                    .err()
                    .map(|e| e.kind()),
                Some(io::ErrorKind::TimedOut)
            );
            assert!(router.private_key().is_none());
            assert!(tokio::net::TcpStream::connect(address).await.is_err());
            assert_eq!(
                *router.supervisor.trace.borrow(),
                ["start a", "serve a", "start b", "serve b", "stop b"]
            );
            router.supervisor.stall_stop.set(false);
            router.supervisor.fail_stop.set(true);
            assert!(router.shutdown(Duration::from_millis(300)).await.is_err());
            assert_eq!(
                router
                    .supervisor
                    .trace
                    .borrow()
                    .iter()
                    .filter(|s| *s == "stop b")
                    .count(),
                3
            );
            drop(router.supervisor.retain.take());
            router.shutdown(Duration::from_secs(1)).await?;
            router.shutdown(Duration::from_secs(1)).await?;
            assert_eq!(
                router.supervisor.trace.borrow().last().map(String::as_str),
                Some("stop a")
            );
            assert!(lock(&router.state).is_ok_and(|s| s.pool.drained()));
            Ok(())
        })
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod live;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod processes;

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_shutdown_on_cancelled_start() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router =
                Router::bind(0, vec![target("a", 1)], 1, 2, None, Fake::default()).await?;
            router.supervisor.stall_start.set(true);
            let key = router
                .private_key()
                .ok_or(io::ErrorKind::PermissionDenied)?
                .to_owned();
            let state = router.state.clone();
            let address = router.address();
            let caller = tokio::spawn(client(address, key, "a", "test"));
            {
                let mut service =
                    Box::pin(router.run_until(std::future::pending(), Duration::from_secs(1)));
                timeout(Duration::from_secs(2), async {
                    while lock(&state).is_ok_and(|s| s.pool.drained()) {
                        if timeout(Duration::from_millis(10), &mut service)
                            .await
                            .is_ok()
                        {
                            return Err(io::ErrorKind::UnexpectedEof);
                        }
                    }
                    Ok(())
                })
                .await
                .map_err(|_| io::ErrorKind::TimedOut)??;
            }
            assert!(router.private_key().is_none());
            assert!(tokio::net::TcpStream::connect(address).await.is_err());
            let reply = caller.await?;
            assert!(reply.is_err() || reply.is_ok_and(|s| s.is_empty()));
            assert!(lock(&state).is_ok_and(|s| !s.pool.drained()));
            router.shutdown(Duration::from_secs(1)).await?;
            assert_eq!(*router.supervisor.trace.borrow(), ["start a", "stop a"]);
            Ok(())
        })
}

#[cfg(unix)]
#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_shutdown_on_credential_loss() -> Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::{fsx::Directory, layout::Vault};
    let base = std::env::temp_dir().canonicalize()?;
    let nonce = crate::gateway::secret().map_err(|_| io::Error::other("entropy"))?;
    let tmp = base.join(&nonce);
    let root = Directory::absolute(&base)?.mkdir(&nonce)?;
    let home = root.mkdir("home")?;
    let vault = Vault::create(
        &root,
        "vault",
        "test",
        &home.identity_key(true)?,
        b"fixture",
    )?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router =
                Router::bind(0, vec![target("a", 1)], 1, 1, None, Fake::default()).await?;
            let file = router
                .issue_file(&tmp.join("home"), &tmp.join("vault"), vault)
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            send(&router, "a", "test", 200).await?;
            let cancel = async {
                sleep(Duration::from_millis(50)).await;
                assert!(std::fs::remove_file(file).is_ok());
                std::future::pending().await
            };
            let result = timeout(
                Duration::from_secs(2),
                router.run_until(cancel, Duration::from_secs(1)),
            )
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?;
            assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
            assert_eq!(
                *router.supervisor.trace.borrow(),
                ["start a", "serve a", "stop a"]
            );
            assert!(router.private_key().is_none());
            Ok::<_, io::Error>(())
        });
    std::fs::remove_dir_all(tmp)?;
    Ok(result?)
}

#[test]
fn heartbeat_survives_split_event_boundaries() -> io::Result<()> {
    use axum::body::Bytes;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for ending in ["\n\n", "\r\n\r\n", "\n\r\n", "\r\n\n"] {
                let frame = Bytes::from(format!("data: café{ending}"));
                for split in 1..frame.len() {
                    let chunks = [
                        frame.slice(..split),
                        Bytes::new(),
                        frame.slice(split..),
                        Bytes::new(),
                    ];
                    let upstream = stream::iter(chunks.clone().map(Ok::<_, io::Error>))
                        .chain(stream::pending());
                    let mut output = held(
                        Body::from_stream(upstream),
                        ticket(),
                        true,
                        Duration::from_millis(5),
                    )
                    .into_data_stream();
                    for part in chunks {
                        assert_eq!(
                            output.next().await.transpose().map_err(io::Error::other)?,
                            Some(part)
                        );
                    }
                    for _ in 0..2 {
                        let next = timeout(Duration::from_secs(1), output.next())
                            .await
                            .map_err(|_| io::ErrorKind::TimedOut)?
                            .transpose()
                            .map_err(io::Error::other)?;
                        assert_eq!(next.as_deref(), Some(EVENT_STREAM_HEARTBEAT));
                    }
                }
            }
            Ok(())
        })
}

#[test]
fn only_complete_blank_lines_reopen_the_heartbeat_window() {
    let mut pos = EventPosition::Boundary;
    for chunk in [
        b"data: first\r\n".as_slice(),
        b"",
        b"data: \xc3",
        b"\xa9\n",
        b"\r",
        b"",
    ] {
        pos.accept(chunk);
        assert!(!matches!(pos, EventPosition::Boundary));
    }
    pos.accept(b"\n");
    assert!(matches!(pos, EventPosition::Boundary));
    pos.accept(b"data: second\n\ndata: next");
    assert!(!matches!(pos, EventPosition::Boundary));
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_stalled_stop_does_not_block_other_idle_targets() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(
                0,
                vec![target("a", 10), target("b", 10)],
                20,
                1,
                Some(Duration::from_millis(20)),
                Fake::default(),
            )
            .await?;
            send(&router, "a", "", 200).await?;
            send(&router, "b", "", 200).await?;
            router.supervisor.stalled_target.set(Some("a"));
            assert!(
                timeout(Duration::from_secs(1), router.maintain())
                    .await
                    .is_err()
            );
            let stops = |name: &str| {
                router
                    .supervisor
                    .trace
                    .borrow()
                    .iter()
                    .filter(|s| s.as_str() == name)
                    .count()
            };
            assert_eq!(stops("stop a"), 1);
            assert_eq!(stops("stop b"), 1);
            assert!(
                !router
                    .state
                    .lock()
                    .map_err(|_| io::ErrorKind::Other)?
                    .pool
                    .drained()
            );
            router.supervisor.stalled_target.set(None);
            router.shutdown(Duration::from_secs(1)).await?;
            assert_eq!(
                router
                    .supervisor
                    .trace
                    .borrow()
                    .iter()
                    .filter(|s| s.as_str() == "stop a")
                    .count(),
                2
            );
            Ok(())
        })
}
#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_model_list_requires_each_target_grant() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for enabled in [false,true] {
                let mut visible = target("visible", 1);
                if enabled {
                    visible.routes.push("/v1/models".into());
                }
                let r = Router::bind(0, vec![visible, target("hidden", 1)], 2, 1, None, Fake::default()).await?;
                let address = r.address();
                let key = r.private_key().ok_or(io::ErrorKind::InvalidData)?;
                let request = format!("GET /v1/models HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\n\r\n");
                let client = async {
                    let mut stream = tokio::net::TcpStream::connect(address).await?;
                    stream.write_all(request.as_bytes()).await?;
                    let mut reply = String::new();
                    stream.read_to_string(&mut reply).await?;
                    io::Result::Ok(reply)
                };
                let (served, reply) = timeout(Duration::from_secs(3), futures_util::future::join(r.serve_one(),client)).await.map_err(|_|io::ErrorKind::TimedOut)?;
                served?;
                let reply = reply?;
                assert!(!reply.contains("hidden") && !reply.contains(key));
                if enabled {
                    assert!(reply.starts_with("HTTP/1.1 200 "));
                    let (_, body)=reply.split_once("\r\n\r\n").ok_or(io::ErrorKind::InvalidData)?;
                    assert_eq!(serde_json::from_str::<serde_json::Value>(body)?, serde_json::json!({"object":"list","data":[{"id":"visible","object":"model"}]}));
                } else {
                    assert!(reply.starts_with("HTTP/1.1 501 ") && !reply.contains("visible"));
                }
                assert!(r.supervisor.trace.borrow().is_empty());
                send(&r, "hidden", "", 200).await?;
            }
            Ok(())
        })
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_final_write_keeps_the_model_reserved() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for events in [false, true] {
                let router = Router::bind(
                    0,
                    vec![target("a", 1), target("b", 1)],
                    1,
                    1,
                    Some(Duration::ZERO),
                    Fake::default(),
                )
                .await?;
                let gateway = &router
                    .listener
                    .as_ref()
                    .ok_or(io::ErrorKind::NotConnected)?
                    .gateway;
                let key = gateway
                    .upstream
                    .get("a")
                    .ok_or(io::ErrorKind::InvalidInput)?;
                let call = Dispatch {
                    route: PATH,
                    body: Some(serde_json::json!({"model":"a","prompt":"test","stream":events})),
                    upstream_key: key,
                };
                let delivery = std::sync::OnceLock::new();
                let response = router
                    .route(call, &delivery)
                    .await
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                let body = match response {
                    Reply::Json(body) if !events => body,
                    Reply::Events(body) if events => body,
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                };
                // The HTTP encoder can consume the entire body before the last
                // socket write completes. Drop even the exhausted body here.
                let bytes = axum::body::to_bytes(body, 1024)
                    .await
                    .map_err(io::Error::other)?;
                assert!(!bytes.is_empty());
                assert!(matches!(router.expire_one().await, Ok(false)));
                let next = router.targets.get("b").ok_or(io::ErrorKind::InvalidInput)?;
                let other = gateway
                    .upstream
                    .get("b")
                    .ok_or(io::ErrorKind::InvalidInput)?;
                let mut pending = std::pin::pin!(router.acquire(next, other));
                assert!(
                    timeout(Duration::from_millis(50), &mut pending)
                        .await
                        .is_err()
                );
                assert_eq!(*router.supervisor.trace.borrow(), ["start a", "serve a"]);
                drop(delivery);
                let lease = timeout(Duration::from_secs(1), pending)
                    .await
                    .map_err(|_| io::ErrorKind::TimedOut)?
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                assert_eq!(
                    *router.supervisor.trace.borrow(),
                    ["start a", "serve a", "stop a", "start b"]
                );
                drop(lease);
                assert!(matches!(router.expire_one().await, Ok(true)));
            }
            Ok(())
        })
}
