//! Validate and re-encode the two reviewed text-only client protocols.
use super::{Body, Denied, Reply};
use axum::body::Bytes;
use futures_util::{StreamExt, stream};
use serde_json::Value;
use std::io;

pub(super) const LIMIT: usize = 1024 * 1024;
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(super) trait Protocol {
    fn complete(&self) -> bool;
    fn accept(&mut self, doc: &Value) -> Option<()>;
    fn allow_heartbeat(&self) -> bool {
        false
    }
    fn frame(&mut self, raw: &[u8]) -> Option<Bytes> {
        if self.allow_heartbeat() && raw == crate::pool::EVENT_STREAM_HEARTBEAT {
            return Some(Bytes::from_static(crate::pool::EVENT_STREAM_HEARTBEAT));
        }
        let text = std::str::from_utf8(raw).ok()?;
        let mut lines = text.lines();
        let event = lines.next()?.strip_prefix("event: ")?;
        let data = lines.next()?.strip_prefix("data: ")?;
        if !lines.next()?.is_empty() || lines.next().is_some() {
            return None;
        }
        let doc = rlq_vault::records::parse(data.as_bytes()).ok()?;
        if doc.get("type")?.as_str()? != event {
            return None;
        }
        self.accept(&doc)?;
        Some(Bytes::from(format!("event: {event}\ndata: {doc}\n\n")))
    }
}

pub(super) fn filter(reply: Reply, turn: impl Protocol + Send + 'static) -> Result<Reply, Denied> {
    let Reply::Events(body) = reply else {
        return Err(Denied::Unavailable);
    };
    let state = (body.into_data_stream(), Bytes::new(), 0usize, turn);
    let result = stream::try_unfold(
        state,
        |(mut stream, mut chunk, mut size, mut turn)| async move {
            if turn.complete() {
                return Ok(None);
            }
            let mut frame = Vec::new();
            loop {
                if chunk.is_empty() {
                    let Some(part) = stream.next().await else {
                        return Err(invalid());
                    };
                    chunk = part.map_err(|_| invalid())?;
                    size = size
                        .checked_add(chunk.len())
                        .filter(|n| *n <= 16 * LIMIT)
                        .ok_or_else(invalid)?;
                    if chunk.is_empty() {
                        continue;
                    }
                }
                let count = chunk
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(chunk.len(), |pos| pos + 1);
                if count > LIMIT - frame.len() {
                    return Err(invalid());
                }
                frame.extend_from_slice(&chunk.split_to(count));
                if frame.ends_with(b"\n\n") || frame.ends_with(b"\r\n\r\n") {
                    let bytes = turn.frame(&frame).ok_or_else(invalid)?;
                    // The client may stop reading immediately after completion.
                    // Confirm EOF before emitting its final success event.
                    if turn.complete() {
                        if !chunk.is_empty() {
                            return Err(invalid());
                        }
                        while let Some(part) = stream.next().await {
                            if !part.map_err(|_| invalid())?.is_empty() {
                                return Err(invalid());
                            }
                        }
                    }
                    return Ok(Some((bytes, (stream, chunk, size, turn))));
                }
            }
        },
    );
    Ok(Reply::Events(Body::from_stream(result)))
}
