//! Fail closed on unexpected Responses events, including tool requests.
//! Re-encode only accepted JSON, never forwarding unchecked SSE lines.
use super::{Body, Denied, Reply};
use axum::body::Bytes;
use futures_util::{StreamExt, stream};
use serde_json::Value;
use std::io;

const LIMIT: usize = 1024 * 1024;
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[derive(Default)]
struct Turn {
    response: Option<String>,
    item: Option<String>,
    text: String,
    finished: bool,
    complete: bool,
}
fn id(v: &Value) -> Option<&str> {
    v.get("id")?.as_str().filter(|s| {
        (1..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}
fn message(v: &Value) -> Option<&Vec<Value>> {
    (v.as_object()?.len() == 4 && v.get("type")? == "message" && v.get("role")? == "assistant")
        .then_some(())?;
    id(v)?;
    v.get("content")?.as_array()
}
impl Turn {
    fn accept(&mut self, v: &Value) -> Option<()> {
        if self.complete {
            return None;
        }
        let n = v.as_object()?.len();
        match v.get("type")?.as_str()? {
            "response.created" if n == 2 && self.response.is_none() => {
                let r = v.get("response")?;
                if r.as_object()?.len() != 3
                    || r.get("status")? != "in_progress"
                    || !r.get("output")?.as_array()?.is_empty()
                {
                    return None;
                }
                self.response = Some(id(r)?.into());
            }
            "response.output_item.added"
                if n == 3 && self.response.is_some() && self.item.is_none() =>
            {
                let item = v.get("item")?;
                if v.get("output_index")? != 0 || !message(item)?.is_empty() {
                    return None;
                }
                self.item = Some(id(item)?.into());
            }
            "response.output_text.delta" if n == 5 && !self.finished => {
                let delta = v.get("delta")?.as_str()?;
                if v.get("output_index")? != 0
                    || v.get("content_index")? != 0
                    || v.get("item_id")?.as_str()? != self.item.as_deref()?
                    || delta.len() > LIMIT - self.text.len()
                {
                    return None;
                }
                self.text.push_str(delta);
            }
            "response.output_item.done" if n == 3 && !self.finished => {
                if v.get("output_index")? != 0 {
                    return None;
                }
                self.check_message(v.get("item")?)?;
                self.finished = true;
            }
            "response.completed" if n == 2 && self.finished => {
                let r = v.get("response")?;
                if r.as_object()?.len() != 3
                    || r.get("status")? != "completed"
                    || id(r)? != self.response.as_deref()?
                {
                    return None;
                }
                let [item] = r.get("output")?.as_array()?.as_slice() else {
                    return None;
                };
                self.check_message(item)?;
                self.complete = true;
            }
            _ => return None,
        }
        Some(())
    }

    fn check_message(&self, item: &Value) -> Option<()> {
        let [part] = message(item)?.as_slice() else {
            return None;
        };
        (id(item)? == self.item.as_deref()?
            && part.as_object()?.len() == 2
            && part.get("type")? == "output_text"
            && !self.text.is_empty()
            && part.get("text")?.as_str()? == self.text)
            .then_some(())
    }

    fn frame(&mut self, raw: &[u8]) -> Option<Bytes> {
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

pub(super) fn filter(reply: Reply) -> Result<Reply, Denied> {
    let Reply::Events(body) = reply else {
        return Err(Denied::Unavailable);
    };
    let state = (
        body.into_data_stream(),
        Bytes::new(),
        0usize,
        Turn::default(),
    );
    let result = stream::try_unfold(
        state,
        |(mut stream, mut chunk, mut size, mut turn)| async move {
            if turn.complete {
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
                    if turn.complete {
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

#[cfg(all(test, unix))]
#[test]
fn only_one_complete_assistant_message() -> io::Result<()> {
    use super::client_fixture::RESPONSES;
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let receive = async |text: String| {
                let chunks = text
                    .as_bytes()
                    .chunks(13)
                    .map(|part| Ok::<_, io::Error>(Bytes::copy_from_slice(part)))
                    .collect::<Vec<_>>();
                let Ok(Reply::Events(reply)) =
                    filter(Reply::Events(Body::from_stream(stream::iter(chunks))))
                else {
                    return false;
                };
                super::to_bytes(reply, LIMIT).await.is_ok()
            };
            assert!(receive(RESPONSES.replace('\n', "\r\n")).await);
            for text in [
                RESPONSES.replace("message", "function_call"),
                RESPONSES.replace("output_text", "function_call_arguments"),
                RESPONSES.replace("assistant", "tool"),
                RESPONSES.replace("\"role\"", "\"name\":\"view_image\",\"role\""),
                RESPONSES.replacen("synthetic-route-ok", "inconsistent", 1),
                RESPONSES.replace("data: ", "data: {}\ndata: "),
                RESPONSES.trim_end().to_owned(),
                RESPONSES.repeat(2),
                "x".repeat(LIMIT + 1),
            ] {
                assert!(!receive(text).await);
            }
            Ok(())
        })
}
