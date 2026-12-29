//! Private handoff to tests/contracts/claude_route.py, with a synthetic backend.
use super::*;
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
};

#[test]
#[ignore = "requires disposable signed Claude Code client"]
fn claude() -> io::Result<()> {
    exercise("/v1/messages")
}

#[test]
#[ignore = "requires disposable signed Codex client"]
fn codex() -> io::Result<()> {
    exercise("/v1/responses")
}

fn exercise(route: &'static str) -> io::Result<()> {
    use scheduled::{Lease, Router, Supervisor, Target};
    use std::cell::{Cell, OnceCell};
    use zeroize::Zeroizing;

    struct Synthetic {
        route: &'static str,
        started: OnceCell<Zeroizing<String>>,
        called: Cell<bool>,
        stopped: Cell<bool>,
    }
    impl Supervisor for &Synthetic {
        async fn start(&self, target: &Target, key: &str) -> Result<(), Denied> {
            assert_eq!(target.content, "sample");
            assert_eq!(target.routes, [self.route]);
            assert!(!self.stopped.get() && !key.is_empty());
            assert!(self.started.set(Zeroizing::new(key.to_owned())).is_ok());
            Ok(())
        }
        async fn stop(&self, content: &str) -> Result<(), Denied> {
            assert_eq!(content, "sample");
            assert!(self.called.get() && !self.stopped.replace(true));
            Ok(())
        }
        async fn dispatch(
            &self,
            target: &Target,
            call: Dispatch<'_>,
            _lease: Lease,
        ) -> Result<Reply, Denied> {
            assert_eq!(target.content, "sample");
            assert_eq!(call.route, self.route);
            assert!(
                self.started
                    .get()
                    .is_some_and(|key| key.as_str() == call.upstream_key)
            );
            let doc = call.body.ok_or(Denied::BadRequest)?;
            assert!(!self.stopped.get() && !self.called.replace(true));
            assert!(doc.get("metadata").is_none() && doc.get("tools").is_none());
            assert!(doc.get("model").is_some_and(|v| v == "sample"));
            assert!(doc.get("stream").is_some_and(|v| v == true));
            if self.route == "/v1/responses" {
                assert!(doc.get("client_metadata").is_none());
                assert!(doc.get("prompt_cache_key").is_none());
                assert!(
                    doc.pointer("/input/2/content/0/text")
                        .and_then(|v| v.as_str())
                        .is_some_and(|v| v.ends_with("Return the fixture marker."))
                );
                return Ok(Reply::Events(Body::from(RESPONSES)));
            }
            assert!(doc.get("max_tokens").is_some_and(|v| v == 2048));
            assert!(doc.get("system").is_some_and(|v| v.is_string()));
            assert!(
                doc.get("messages")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|rows| rows.len() == 1)
            );
            assert!(
                doc.pointer("/messages/0/content")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| v.ends_with("Return the fixture marker."))
            );
            Ok(Reply::Events(Body::from(EVENTS)))
        }
    }

    let path = std::env::var_os("RLQ_TEST_CHANNEL").ok_or(io::ErrorKind::InvalidInput)?;
    let protocol = match route {
        "/v1/responses" => TextClient::Codex,
        "/v1/messages" => TextClient::ClaudeCode,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let target = Target {
        content: "sample".into(),
        runtime: "synthetic".into(),
        context: 4096,
        bytes: 1,
        parallelism: 1,
        routes: vec![route.into()],
    };
    let backend = Synthetic {
        route,
        started: OnceCell::new(),
        called: Cell::new(false),
        stopped: Cell::new(false),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut router = Router::bind(0, vec![target], 1, 1, None, &backend)
                .await?
                .for_client(protocol)?;
            let key = router.private_key().ok_or(io::ErrorKind::InvalidData)?;
            writeln!(
                UnixStream::connect(path)?,
                "{} {key}",
                router.address().port()
            )?;
            // The client can probe the origin without a credential first.
            // Keep the rejection intact and serve the subsequent authenticated call.
            timeout(Duration::from_secs(25), async {
                for _ in 0..4 {
                    router.serve_one().await?;
                    if backend.called.get() {
                        break;
                    }
                }
                Ok::<_, io::Error>(())
            })
            .await
            .map_err(|_| io::ErrorKind::TimedOut)??;
            assert!(backend.called.get());
            assert!(
                backend
                    .started
                    .get()
                    .is_some_and(|upstream| upstream.as_str() != key)
            );
            router.shutdown(Duration::from_secs(2)).await?;
            assert!(backend.stopped.get() && router.private_key().is_none());
            Ok(())
        })
}

pub(super) const EVENTS: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_fixture","type":"message","role":"assistant","model":"sample","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":2,"output_tokens":0}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"synthetic-route-ok"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":3}}

event: message_stop
data: {"type":"message_stop"}

"#;

pub(super) const RESPONSES: &str = r#"event: response.created
data: {"type":"response.created","response":{"id":"resp_fixture","status":"in_progress","output":[]}}

event: response.output_item.added
data: {"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_fixture","role":"assistant","content":[]}}

event: response.output_text.delta
data: {"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_fixture","delta":"synthetic-route-ok"}

event: response.output_item.done
data: {"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"msg_fixture","role":"assistant","content":[{"type":"output_text","text":"synthetic-route-ok"}]}}

event: response.completed
data: {"type":"response.completed","response":{"id":"resp_fixture","status":"completed","output":[{"type":"message","id":"msg_fixture","role":"assistant","content":[{"type":"output_text","text":"synthetic-route-ok"}]}]}}

"#;

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_claude_text() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(check_claude_reply())
}
async fn check_claude_reply() -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = Listener::bind(0, "sample").await?;
    let address = server.gateway.bind_address();
    let key = server
        .gateway
        .private_key()
        .ok_or(io::ErrorKind::InvalidData)?;
    let body=serde_json::json!({"model":"sample","tools":[],"metadata":{"user_id":"private"},"max_tokens":16,
            "stream":true,"system":[{"type":"text","text":"sys"}],
            "messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]}).to_string();
    for (valid, events) in [
        (true, EVENTS.to_owned()),
        (false, EVENTS.replace("text_delta", "input_json_delta")),
        (false, EVENTS.replace("sample", "other")),
    ] {
        let input = format!(
            "POST /v1/messages?beta=true HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = tokio::spawn(async move {
            let mut stream = tokio::net::TcpStream::connect(address).await?;
            stream.write_all(input.as_bytes()).await?;
            let mut out = String::new();
            stream.read_to_string(&mut out).await?;
            Ok::<_, io::Error>(out)
        });
        let result = server
            .serve_one(&["/v1/messages"], async |call| {
                assert_eq!(call.route, "/v1/messages");
                Ok(Reply::Events(Body::from(events.clone())))
            })
            .await;
        let out = client.await??;
        assert!(!out.contains("input_json_delta") && !out.contains("other"));
        assert_eq!(out.contains("event: message_stop"), valid);
        if valid {
            result?;
            assert!(out.contains("synthetic-route-ok"));
        }
    }
    Ok(())
}
