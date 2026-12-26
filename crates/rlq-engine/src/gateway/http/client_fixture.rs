//! Private handoff to tests/contracts/claude_route.py, with a synthetic backend.
use super::*;
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
};

#[test]
#[ignore = "requires disposable signed Claude Code client"]
fn claude() -> io::Result<()> {
    let path = std::env::var_os("RLQ_TEST_CHANNEL").ok_or(io::ErrorKind::InvalidInput)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let listener = Listener::bind(0, "sample").await?;
            let key = listener
                .gateway
                .private_key()
                .ok_or(io::ErrorKind::InvalidData)?;
            writeln!(
                UnixStream::connect(path)?,
                "{} {key}",
                listener.gateway.bind_address().port()
            )?;
            let called = std::cell::Cell::new(false);
            // The client can probe the origin without a credential first.
            // Keep the rejection intact and serve the subsequent authenticated call.
            timeout(Duration::from_secs(25), async {
                for _ in 0..4 {
                    listener
                        .serve_one(&["/v1/messages"], async |call| {
                            let doc = call.body.ok_or(Denied::BadRequest)?;
                            assert!(call.route == "/v1/messages" && call.upstream_key != key);
                            assert!(doc.get("metadata").is_none() && doc.get("tools").is_none());
                            assert!(doc.get("model").is_some_and(|v| v == "sample"));
                            assert!(doc.get("stream").is_some_and(|v| v == true));
                            assert!(doc.get("max_tokens").is_some_and(|v| v == 2048));
                            assert!(doc.get("system").is_some_and(|v| v.is_string()));
                            assert!(
                                doc.pointer("/messages/0/content")
                                    .and_then(|v| v.as_str())
                                    .is_some_and(|v| v.ends_with("Return the fixture marker."))
                            );
                            called.set(true);
                            Ok(Reply::Events(Body::from(EVENTS)))
                        })
                        .await?;
                    if called.get() {
                        break;
                    }
                }
                Ok::<_, io::Error>(())
            })
            .await
            .map_err(|_| io::ErrorKind::TimedOut)??;
            assert!(called.get());
            Ok(())
        })
}

const EVENTS: &str = r#"event: message_start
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
