//! One text-only Messages reply for the approved Claude Code adapter.
use super::{
    Denied,
    text_stream::{LIMIT, Protocol},
};
use serde_json::Value;

#[derive(PartialEq)]
enum Phase {
    Start,
    Block,
    Text,
    Usage,
    Stop,
    Complete,
}

pub(super) struct Turn {
    model: String,
    tokens: u64,
    phase: Phase,
    bytes: usize,
}
impl Turn {
    pub(super) fn new(request: &Value) -> Result<Self, Denied> {
        Ok(Self {
            model: request
                .get("model")
                .and_then(Value::as_str)
                .ok_or(Denied::BadRequest)?
                .into(),
            tokens: request
                .get("max_tokens")
                .and_then(Value::as_u64)
                .filter(|v| (1..=8192).contains(v))
                .ok_or(Denied::BadRequest)?,
            phase: Phase::Start,
            bytes: 0,
        })
    }
}
impl Protocol for Turn {
    fn complete(&self) -> bool {
        self.phase == Phase::Complete
    }
    fn allow_heartbeat(&self) -> bool {
        true
    }
    fn accept(&mut self, doc: &Value) -> Option<()> {
        let n = doc.as_object()?.len();
        self.phase = match (&self.phase, doc.get("type")?.as_str()?) {
            (Phase::Start, "message_start") if n == 2 => {
                let msg = doc.get("message")?;
                let id = msg.get("id")?.as_str()?;
                let usage = msg.get("usage")?;
                if msg.as_object()?.len() != 8
                    || !(1..=128).contains(&id.len())
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || msg.get("type")? != "message"
                    || msg.get("role")? != "assistant"
                    || msg.get("model")?.as_str()? != self.model
                    || !msg.get("content")?.as_array()?.is_empty()
                    || !msg.get("stop_reason")?.is_null()
                    || !msg.get("stop_sequence")?.is_null()
                    || usage.as_object()?.len() != 2
                    || usage.get("output_tokens")? != 0
                    || usage.get("input_tokens")?.as_u64()? > u32::MAX.into()
                {
                    return None;
                }
                Phase::Block
            }
            (Phase::Block, "content_block_start") if n == 3 && doc.get("index")? == 0 => {
                let block = doc.get("content_block")?;
                if block.as_object()?.len() != 2
                    || block.get("type")? != "text"
                    || block.get("text")? != ""
                {
                    return None;
                }
                Phase::Text
            }
            (Phase::Text, "content_block_delta") if n == 3 && doc.get("index")? == 0 => {
                let delta = doc.get("delta")?;
                let text = delta.get("text")?.as_str()?;
                if delta.as_object()?.len() != 2
                    || delta.get("type")? != "text_delta"
                    || text.is_empty()
                    || text.len() > LIMIT - self.bytes
                {
                    return None;
                }
                self.bytes += text.len();
                Phase::Text
            }
            (Phase::Text, "content_block_stop")
                if n == 2 && doc.get("index")? == 0 && self.bytes > 0 =>
            {
                Phase::Usage
            }
            (Phase::Usage, "message_delta") if n == 3 => {
                let delta = doc.get("delta")?;
                let usage = doc.get("usage")?;
                if delta.as_object()?.len() != 2
                    || delta.get("stop_reason")? != "end_turn"
                    || !delta.get("stop_sequence")?.is_null()
                    || usage.as_object()?.len() != 1
                    || !(1..=self.tokens).contains(&usage.get("output_tokens")?.as_u64()?)
                {
                    return None;
                }
                Phase::Stop
            }
            (Phase::Stop, "message_stop") if n == 1 => Phase::Complete,
            _ => return None,
        };
        Some(())
    }
}

#[cfg(all(test, unix))]
#[test]
fn messages_require_one_bounded_text_turn() -> std::io::Result<()> {
    use super::{Body, Reply, client_fixture::EVENTS, text_stream};
    use axum::body::Bytes;
    use futures_util::stream;
    use std::io;
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let turn = || {
                Turn::new(&serde_json::json!({"model":"sample","max_tokens":3}))
                    .map_err(|_| io::ErrorKind::InvalidData)
            };
            assert!(text_stream::filter(Reply::Json(Body::empty()), turn()?).is_err());
            let receive = async |text: String| {
                let parts = Bytes::from(text);
                let chunks = stream::unfold(parts, |mut parts| async {
                    if parts.is_empty() {
                        return None;
                    }
                    let part = parts.split_to(13.min(parts.len()));
                    Some((Ok::<_, io::Error>(part), parts))
                });
                let reply = text_stream::filter(Reply::Events(Body::from_stream(chunks)), turn()?)
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                let Reply::Events(body) = reply else {
                    return Err(io::ErrorKind::InvalidData.into());
                };
                super::to_bytes(body, 16 * LIMIT)
                    .await
                    .map_err(io::Error::other)
            };
            let valid = format!(
                ": keep-alive\n\n{}",
                EVENTS
                    .replace("synthetic-route-ok", "✓")
                    .replace('\n', "\r\n")
            );
            let output = receive(valid).await?;
            assert!(
                output.ends_with(b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n")
            );
            let start = EVENTS
                .find("event: content_block_delta")
                .ok_or(io::ErrorKind::InvalidData)?;
            let stop = EVENTS
                .find("event: content_block_stop")
                .ok_or(io::ErrorKind::InvalidData)?;
            let piece = EVENTS.get(start..stop).ok_or(io::ErrorKind::InvalidData)?;
            assert!(
                receive(EVENTS.replace(piece, &piece.repeat(2)))
                    .await
                    .is_ok()
            );
            let large = piece.replace("synthetic-route-ok", &"a".repeat(LIMIT / 2 + 1));
            for bad in [
                EVENTS.replace("assistant", "tool"),
                EVENTS.replace("msg_fixture", "bad id"),
                EVENTS.replace("sample", "foreign"),
                EVENTS.replace("\"text\":\"\"", "\"text\":\"extra\""),
                EVENTS.replace("\"text_delta\"", "\"input_json_delta\""),
                EVENTS.replace("\"text_delta\"", "\"text_delta\",\"tool\":{}"),
                EVENTS.replace("\"index\":0", "\"index\":1"),
                EVENTS.replace("end_turn", "tool_use"),
                EVENTS.replace("\"output_tokens\":3", "\"output_tokens\":4"),
                EVENTS.replace("event: message_delta", "event: error"),
                EVENTS.replace("data: ", "data: {}\ndata: "),
                EVENTS.replace("synthetic-route-ok", ""),
                EVENTS.replace(piece, ""),
                EVENTS.replace(piece, &large.repeat(2)),
                EVENTS.trim_end().to_owned(),
                EVENTS.repeat(2),
                format!("{EVENTS}: keep-alive\n\n"),
            ] {
                assert!(receive(bad).await.is_err());
            }
            Ok(())
        })
}
