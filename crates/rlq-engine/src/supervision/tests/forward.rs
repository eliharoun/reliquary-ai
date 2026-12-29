use super::*;
use crate::gateway::{Denied, Dispatch, http::Reply};
use axum::body::to_bytes;
use std::{io::Read, os::unix::net::UnixListener, sync::Arc};

// The peer waits for disconnect without sending another frame. End on
// punctuation so no random hex key can make this event wait for more text.
pub(in crate::supervision) const CANCEL_FRAME: &str = "data: {\"text\":\"one!\"}\n\n";

fn stream_mode(mode: &str) -> bool {
    matches!(
        mode,
        "events" | "split-echo" | "echo-stream" | "early-eof" | "extra" | "truncated" | "cancel"
    )
}

pub(super) fn serve(socket: UnixListener, key: &str) -> Test {
    if Path::new("../session").exists() {
        routes::upstream(&socket, key)?;
    } else {
        generation::serve(&socket, key)?;
    }
    for mode in [
        "plain",
        "echo",
        "malformed",
        "redirect",
        "events",
        "echo-stream",
        "early-eof",
        "split-echo",
        "extra",
        "truncated",
        "cancel",
    ] {
        let (mut stream, _) = socket.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.extend(byte);
        }
        let head = String::from_utf8(head)?;
        assert!(head.starts_with("POST /v1/completions HTTP/1.1\r\n"));
        assert!(
            head.lines()
                .any(|line| line == format!("authorization: Bearer {key}"))
        );
        assert!(!head.contains("x-api-key"));
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .ok_or("length")?
            .parse()?;
        assert!(length < 1024);
        let mut body = vec![0; length];
        stream.read_exact(&mut body)?;
        assert!(!body.windows(key.len()).any(|w| w == key.as_bytes()));
        let data = rlq_vault::records::parse(&body).map_err(|_| "request")?;
        assert!(data.get("prompt").and_then(|p| p.as_str()) == Some(mode));
        let status = if mode == "redirect" {
            "302 Found"
        } else {
            "200 OK"
        };
        let event = stream_mode(mode);
        let mime = if event {
            "text/event-stream"
        } else {
            "application/json"
        };
        let body = match mode {
            "plain" => r#"{"text":"ok"}"#.to_owned(),
            "echo" => serde_json::json!({"text":key}).to_string(),
            "malformed" => r#"{"text":1,"text":2}"#.to_owned(),
            "events" => "data: {\"text\":\"ok\"}\r\n\r\ndata: [DONE]\n\n".into(),
            "echo-stream" => format!("data: {{\"text\":\"{key}\"}}\n\n"),
            "split-echo" => {
                let (first, second) = key.split_at(36);
                format!(
                    "data: {{\"choices\":[{{\"text\":\"{first}\"}}]}}\n\n: ping\n\ndata: {{\"choices\":[{{\"text\":\"{second}\"}}]}}\n\ndata: [DONE]\n\n"
                )
            }
            "extra" => "data: [DONE]\n\ndata: {}\n\n".into(),
            "truncated" => "data: [DONE]\n\n".into(),
            "early-eof" => "data: {\"text\":\"one\"}\n\n".into(),
            "cancel" => CANCEL_FRAME.into(),
            _ => "{}".into(),
        };
        let n = body.len()
            + if matches!(mode, "cancel" | "truncated") {
                4096
            } else {
                0
            };
        stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").as_bytes())?;
        if mode == "redirect" {
            assert_eq!(stream.read(&mut [0; 1])?, 0);
            continue;
        }
        let split = if mode == "extra" {
            "data: [DONE]\n\n".len()
        } else {
            body.len() / 2
        };
        let (a, b) = body.split_at(split);
        stream.write_all(a.as_bytes())?;
        std::thread::sleep(Duration::from_millis(8));
        stream.write_all(b.as_bytes())?;
        if mode == "cancel" {
            assert_eq!(stream.read(&mut [0; 1])?, 0);
            Directory::trusted(fs::File::open(".")?)?.put_new("disconnected", b"ok")?;
        }
    }
    Ok(())
}
pub(super) async fn exercise(mut job: Job) -> Test {
    use futures_util::StreamExt;
    assert!(job.scope.recording.is_none());
    let routes = std::mem::take(&mut job.scope.routes);
    assert!(matches!(job.measure_chat().await, Err(Denied::Unsupported)));
    job.scope.routes = routes;
    assert!(matches!(job.measure_chat().await, Err(Denied::Unavailable)));
    let measurement = job.measure_chat().await.map_err(|_| "no generation")?;
    assert_eq!(measurement.visible_tokens(), 10);
    assert!(measurement.passed() && measurement.millitokens_per_second() > 0);
    // The disposable peer cannot grant execution approval. Exercise the wire
    // separately and ensure the public path refuses it before any prompt.
    assert!(
        job.comparison_turn("demo", "must not arrive", 0.25, 42, 8)
            .await
            .is_err()
    );
    crate::supervision::comparison::tests::exchange(&mut job)
        .await
        .map_err(|_| "comparison exchange")?;
    // Even a matching credential and permitted route cannot turn comparison
    // authority into client serving traffic.
    job.scope.comparison_only = true;
    let mut job = Arc::new(job);
    let call = Dispatch {
        route: "/v1/chat/completions",
        upstream_key: job.credential.as_ref().ok_or("credential")?.key.as_str(),
        body: Some(
            serde_json::json!({"model":"demo","messages":[{"role":"user","content":"never forward"}]}),
        ),
    };
    assert!(matches!(job.forward(call).await, Err(Denied::Forbidden)));
    Arc::get_mut(&mut job)
        .ok_or("active")?
        .scope
        .comparison_only = false;
    let key = &job.credential.as_ref().ok_or("credential")?.key;
    let call = |mode: &str| Dispatch {
        route: "/v1/completions",
        upstream_key: key.as_str(),
        body: Some(serde_json::json!({"model":"demo","prompt":mode,"stream":stream_mode(mode)})),
    };
    for invalid in [
        Dispatch {
            route: "/health",
            ..call("bad")
        },
        Dispatch {
            upstream_key: "wrong",
            ..call("bad")
        },
        Dispatch {
            body: Some(serde_json::json!({"model":"other","prompt":"bad"})),
            ..call("bad")
        },
    ] {
        assert!(job.forward(invalid).await.is_err())
    }
    let Ok(Reply::Json(body)) = job.forward(call("plain")).await else {
        return Err("plain".into());
    };
    assert_eq!(to_bytes(body, 100).await?, r#"{"text":"ok"}"#);
    for mode in ["echo", "malformed", "redirect"] {
        assert!(matches!(
            job.forward(call(mode)).await,
            Err(Denied::Unavailable)
        ));
    }
    let Ok(Reply::Events(body)) = job.forward(call("events")).await else {
        return Err("events".into());
    };
    assert_eq!(
        to_bytes(body, 1024).await?,
        "data: {\"text\":\"ok\"}\r\n\r\ndata: [DONE]\n\n"
    );
    for mode in ["echo-stream", "early-eof"] {
        let Ok(Reply::Events(body)) = job.forward(call(mode)).await else {
            return Err("echo".into());
        };
        assert!(to_bytes(body, 1024).await.is_err());
    }
    for mode in ["split-echo", "extra", "truncated"] {
        let Ok(Reply::Events(body)) = job.forward(call(mode)).await else {
            return Err("missing stream".into());
        };
        assert!(
            matches!(body.into_data_stream().next().await, Some(Err(_))),
            "{mode}"
        );
    }
    let Ok(Reply::Events(body)) = job.forward(call("cancel")).await else {
        return Err("cancel".into());
    };
    let mut stream = body.into_data_stream();
    assert!(stream.next().await.is_some_and(|v| v.is_ok()));
    drop(stream);
    until(|| Path::new("private/disconnected").exists())?;
    // Restoring the original workspace must not revive a rejected job.
    job.alive().map_err(|_| "unexpected rejection")?;
    fs::rename("private", "moved-workspace")?;
    let missing = job.alive();
    fs::rename("moved-workspace", "private")?;
    assert_eq!(missing, Err(crate::health::Reason::Identity));
    assert_eq!(job.alive(), Err(crate::health::Reason::Identity));
    assert!(matches!(
        job.forward(call("plain")).await,
        Err(Denied::Unavailable)
    ));
    let mut job = Arc::try_unwrap(job).map_err(|_| "active")?;
    assert!(job.tick().is_err());
    job.stop()?;
    Ok(())
}

pub(super) async fn session(mut job: Job) -> Test {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
    };
    let root = env::current_dir()?;
    let parent = Directory::absolute(&root)?;
    let profile = parent.child("profile")?;
    let identity = profile.identity_key(false)?;
    if root.join("foreign").exists() {
        let other =
            rlq_vault::layout::Vault::create(&parent, "other", "test", &identity, b"fixture")?;
        let before = profile.entries()?;
        let result = Session::bind(job, 0, &root.join("profile"), &root.join("other"), other).await;
        assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        assert_eq!(profile.entries()?, before);
        return Ok(());
    }
    let vault = rlq_vault::layout::Vault::open(parent.child("vault")?)?;
    let unmapped = root.join("unmapped").exists();
    let listed = !root.join("unlisted").exists();
    if listed {
        job.scope.routes.push("/v1/models".into());
    }
    let list_status = if listed { 200 } else { 501 };
    if unmapped {
        job.assets.require_unmapped_fixture();
    }
    let handoff = root.join("handoff").exists();
    if handoff {
        job.scope.routes = vec!["/v1/responses".into()];
    }
    let engine_key = job.credential.as_ref().ok_or("credential")?.key.clone();
    let (gateway, file) =
        Session::bind(job, 0, &root.join("profile"), &root.join("vault"), vault).await?;
    let address = gateway.address();
    let key = Zeroizing::new(fs::read_to_string(&file)?);
    assert!(key.as_str() != engine_key.as_str());
    if handoff {
        let gateway = gateway.for_client(crate::gateway::TextClient::Codex)?;
        let failed = gateway
            .announce_and_run(file.clone(), async |endpoint, path, fingerprint| {
                assert_eq!(
                    fingerprint,
                    rlq_vault::records::digest_bytes(key.as_bytes())
                );
                assert_eq!(endpoint, address);
                assert_eq!(path, file);
                assert!(file.try_exists()?);
                Err(io::ErrorKind::BrokenPipe.into())
            })
            .await;
        assert!(matches!(failed, Err(e) if e.kind() == io::ErrorKind::BrokenPipe));
        assert!(!file.try_exists()?);
        assert!(TcpStream::connect(address).await.is_err());
        return Ok(());
    }
    if unmapped {
        // No authenticated request triggers another preflight.
        let _stalled = TcpStream::connect(address).await?;
        assert!(
            matches!(gateway.run().await, Err(e) if e.kind() == io::ErrorKind::PermissionDenied)
        );
        assert!(!file.try_exists()?);
        assert!(TcpStream::connect(address).await.is_err());
        return Ok(());
    }
    let client = async {
        // An unauthenticated peer has connected but never sent headers.
        let _stalled = TcpStream::connect(address).await?;
        routes::client(address, &key, &engine_key).await?;
        for (mode, status) in [
            ("bad", 403),
            ("list", list_status),
            ("wrong", 403),
            ("plain", 200),
            ("echo", 503),
            ("malformed", 503),
            ("redirect", 503),
            ("events", 200),
            ("echo-stream", 200),
            ("early-eof", 200),
            ("split-echo", 200),
            ("extra", 200),
            ("truncated", 200),
            ("cancel", 200),
        ] {
            let mut conn = TcpStream::connect(address).await?;
            let secret = if mode == "bad" {
                "invalid"
            } else {
                key.as_str()
            };
            let model = if mode == "wrong" { "wrong" } else { "demo" };
            let stream = stream_mode(mode);
            let data = serde_json::json!({"model":model,"prompt":mode,"stream":stream}).to_string();
            let (method, data) = if mode == "list" {
                ("GET /v1/models", String::new())
            } else {
                ("POST /v1/completions", data)
            };
            let request = format!(
                "{method} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {secret}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
                data.len()
            );
            conn.write_all(request.as_bytes()).await?;
            let mut reply = String::new();
            if mode == "cancel" {
                let mut buf = [0; 1024];
                while !reply.contains("one!") && reply.len() < 4096 {
                    let n = conn.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    reply.push_str(std::str::from_utf8(buf.get(..n).ok_or("buffer")?)?);
                }
                assert!(reply.contains("one!"));
                let mut busy = TcpStream::connect(address).await?;
                busy.write_all(request.as_bytes()).await?;
                let mut refusal = String::new();
                tokio::time::timeout(Duration::from_secs(1), busy.read_to_string(&mut refusal))
                    .await??;
                assert!(refusal.starts_with("HTTP/1.1 503 "));
                assert!(refusal.contains("retry-after: 5"));
                assert!(!refusal.contains(key.as_str()) && !refusal.contains(engine_key.as_str()));
                let mut listing = TcpStream::connect(address).await?;
                let read = format!(
                    "GET /v1/models HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {secret}\r\n\r\n"
                );
                listing.write_all(read.as_bytes()).await?;
                let mut models = String::new();
                tokio::time::timeout(Duration::from_secs(1), listing.read_to_string(&mut models))
                    .await??;
                assert!(models.starts_with(&format!("HTTP/1.1 {list_status} ")));
                assert_eq!(models.contains("demo"), listed);
                assert!(!models.contains(key.as_str()) && !models.contains(engine_key.as_str()));
                fs::remove_file(&file)?;
                tokio::time::timeout(Duration::from_secs(1), conn.read_to_string(&mut reply))
                    .await??;
                assert!(!reply.ends_with("0\r\n\r\n"));
            } else {
                conn.read_to_string(&mut reply).await?;
            }
            if !matches!(
                mode,
                "split-echo" | "echo-stream" | "early-eof" | "extra" | "truncated"
            ) {
                assert!(reply.starts_with(&format!("HTTP/1.1 {status} ")), "{mode}");
            }
            assert!(!reply.contains(key.as_str()) && !reply.contains(engine_key.as_str()));
            match mode {
                "list" => assert_eq!(reply.contains("demo"), listed),
                "plain" => assert!(reply.contains(r#"{"text":"ok"}"#)),
                "events" => assert!(reply.contains("[DONE]")),
                "split-echo" => {
                    assert!(!reply.contains("choices") && !reply.contains("[DONE]"));
                    assert!(!reply.ends_with("0\r\n\r\n"));
                }
                "extra" | "truncated" => {
                    assert!(!reply.contains("[DONE]"), "{mode}");
                    assert!(!reply.ends_with("0\r\n\r\n"));
                }
                "early-eof" | "echo-stream" => assert!(!reply.ends_with("0\r\n\r\n")),
                _ => (),
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let announced = std::cell::Cell::new(false);
    let serving =
        gateway.announce_and_run(file.clone(), async |endpoint, location, fingerprint| {
            assert_eq!(
                fingerprint,
                rlq_vault::records::digest_bytes(key.as_bytes())
            );
            assert_eq!(endpoint, address);
            assert_eq!(location, file);
            assert!(!announced.replace(true));
            Ok(())
        });
    let (result, served) = futures_util::future::join(client, serving).await;
    assert!(announced.get());
    result?;
    assert_eq!(served?, SessionEnd::Revoked);
    assert!(TcpStream::connect(address).await.is_err());
    assert!(profile.identity_key(false)?.public_key() == identity.public_key());
    Ok(())
}

mod generation;
mod routes;
