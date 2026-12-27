//! Forward only approved text requests to the authenticated private child.
use super::*;
use crate::gateway::{Denied, Dispatch, http::Reply, validate_text};
use axum::body::{Body, Bytes, to_bytes};
use futures_util::{StreamExt, stream};
use std::sync::Arc;
use tokio::time::{Instant as Clock, timeout_at};

const RESPONSE: usize = 16 * 1024 * 1024;
const EVENT: usize = 1024 * 1024;

impl Job {
    pub async fn forward(self: &Arc<Self>, call: Dispatch<'_>) -> Result<Reply, Denied> {
        use Denied::*;
        let key = &self.credential.as_ref().ok_or(Unavailable)?.key;
        if !self.ready || !bool::from(key.as_bytes().ct_eq(call.upstream_key.as_bytes())) {
            return Err(Forbidden);
        }
        if !self.scope.routes.iter().any(|r| r == call.route) {
            return Err(Unsupported);
        }
        let data = call.body.ok_or(BadRequest)?;
        if data.get("model").and_then(|m| m.as_str()) != Some(self.scope.model.as_str()) {
            return Err(Forbidden);
        }
        validate_text(call.route, &data)?;
        let events = data
            .get("stream")
            .and_then(|s| s.as_bool())
            .unwrap_or(false);
        let bytes = serde_json::to_vec(&data).map_err(|_| BadRequest)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(Limit);
        }
        let request = hyper::Request::post(call.route)
            .header("content-type", "application/json")
            .header("content-length", bytes.len());
        let end = Clock::now() + Duration::from_secs(300);
        let reply = self
            .guarded(end, self.exchange(request, Body::from(bytes)))
            .await?
            .map_err(|_| Unavailable)?
            .ok_or(Unavailable)?;
        check_response(reply.status(), reply.headers(), events)?;
        if !events {
            let body = self
                .guarded(end, to_bytes(reply.into_body(), RESPONSE))
                .await?
                .map_err(|_| Unavailable)?;
            check_json(&body, key)?;
            return Ok(Reply::Json(Body::from(body)));
        }
        let route = call.route;
        let state = (
            self.clone(),
            reply.into_body().into_data_stream(),
            Bytes::new(),
            0usize,
            false,
        );
        let events = stream::try_unfold(
            state,
            move |(job, mut stream, mut chunk, mut total, done)| async move {
                if done {
                    return Ok(None);
                }
                let mut event = Vec::new();
                let mut terminal = false;
                loop {
                    if Clock::now() >= end {
                        return Err(invalid());
                    }
                    if chunk.is_empty() {
                        let Some(next) = job
                            .guarded(end, stream.next())
                            .await
                            .map_err(|_| invalid())?
                        else {
                            if !terminal {
                                return Err(invalid());
                            }
                            return Ok(Some((
                                Bytes::from(event),
                                (job, stream, chunk, total, true),
                            )));
                        };
                        chunk = next.map_err(|_| invalid())?;
                        total = total
                            .checked_add(chunk.len())
                            .filter(|&n| n <= RESPONSE)
                            .ok_or_else(invalid)?;
                        if chunk.is_empty() {
                            continue;
                        }
                    }
                    if terminal {
                        return Err(invalid());
                    }
                    let count = chunk
                        .iter()
                        .position(|&c| c == b'\n')
                        .map_or(chunk.len(), |i| i + 1);
                    if count > EVENT - event.len() {
                        return Err(invalid());
                    }
                    event.extend_from_slice(&chunk.split_to(count));
                    if event.ends_with(b"\n\n") || event.ends_with(b"\r\n\r\n") {
                        job.alive().map_err(|_| invalid())?;
                        let key = &job.credential.as_ref().ok_or_else(invalid)?.key;
                        // A client can stop reading as soon as it sees a terminal
                        // marker. Keep it private until the guarded body ends cleanly.
                        terminal = check_event(&event, key, route)?;
                        if !terminal {
                            return Ok(Some((
                                Bytes::from(event),
                                (job, stream, chunk, total, false),
                            )));
                        }
                    }
                }
            },
        );
        Ok(Reply::Events(Body::from_stream(events)))
    }
    pub(super) async fn guarded<F: Future>(
        &self,
        end: Clock,
        operation: F,
    ) -> Result<F::Output, Denied> {
        let mut operation = std::pin::pin!(operation);
        loop {
            self.alive().map_err(|_| Denied::Unavailable)?;
            let now = Clock::now();
            if now >= end {
                return Err(Denied::Unavailable);
            }
            if let Ok(value) =
                timeout_at(end.min(now + Duration::from_millis(100)), &mut operation).await
            {
                self.alive().map_err(|_| Denied::Unavailable)?;
                return Ok(value);
            }
        }
    }
}
pub(super) fn check_response(
    status: hyper::StatusCode,
    headers: &hyper::HeaderMap,
    events: bool,
) -> Result<(), Denied> {
    use Denied::Unavailable;
    let mut types = headers.get_all("content-type").iter();
    let expected = if events {
        "text/event-stream"
    } else {
        "application/json"
    };
    let mime = types
        .next()
        .and_then(|v| v.to_str().ok())
        .ok_or(Unavailable)?;
    if status != 200
        || types.next().is_some()
        || headers.contains_key("content-encoding")
        || !(mime.eq_ignore_ascii_case(expected)
            || mime.eq_ignore_ascii_case(&format!("{expected}; charset=utf-8")))
    {
        return Err(Unavailable);
    }

    Ok(())
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
pub(super) fn check_json(bytes: &[u8], key: &str) -> Result<serde_json::Value, Denied> {
    let data = rlq_vault::records::parse(bytes).map_err(|_| Denied::Unavailable)?;
    if data.to_string().contains(key) {
        return Err(Denied::Unavailable);
    }
    Ok(data)
}
fn check_event(bytes: &[u8], key: &str, route: &str) -> io::Result<bool> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.contains(key) {
        return Err(invalid());
    }
    let mut event = None;
    let mut data = None;
    for line in text.lines() {
        if line.contains(['\r', '\0']) {
            return Err(invalid());
        }
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        if let Some(name) = line.strip_prefix("event:") {
            let name = name.strip_prefix(' ').unwrap_or(name);
            if name.is_empty() || event.replace(name).is_some() {
                return Err(invalid());
            }
        } else {
            let value = line.strip_prefix("data:").ok_or_else(invalid)?;
            if data
                .replace(value.strip_prefix(' ').unwrap_or(value))
                .is_some()
            {
                return Err(invalid());
            }
        }
    }
    let Some(value) = data else {
        return if event.is_none() {
            Ok(false)
        } else {
            Err(invalid())
        };
    };
    let completions = matches!(route, "/v1/chat/completions" | "/v1/completions");
    if value == "[DONE]" {
        return if completions && event.is_none() {
            Ok(true)
        } else {
            Err(invalid())
        };
    }
    let json = check_json(value.as_bytes(), key).map_err(|_| invalid())?;
    if completions {
        return Ok(false);
    }
    let kind = json
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or_else(invalid)?;
    if kind.is_empty() || event.is_some_and(|name| name != kind) {
        return Err(invalid());
    }
    // A terminal error ends the wire stream but remains an error for the
    // caller. Forward its original bytes without appending a success marker.
    match route {
        "/v1/messages" if event.is_some() => Ok(matches!(kind, "message_stop" | "error")),
        "/v1/responses" => Ok(matches!(
            kind,
            "response.completed" | "response.failed" | "response.incomplete" | "error"
        )),
        _ => Err(invalid()),
    }
}

#[test]
fn reject_invalid_or_reflected_event_data() {
    let key = "private";
    for frame in [
        br#"data: {"text":"pri\u0076ate"}"#.as_slice(),
        b":private",
        b"data: {}\ninvalid",
        b"data: {}\ndata: {}",
        b"data: {\r}",
        b"data: \xff",
    ] {
        assert!(check_event(frame, key, "/v1/completions").is_err());
    }
    assert!(matches!(
        check_event(b": heartbeat\n\n", key, "/v1/completions"),
        Ok(false)
    ));
    assert!(matches!(
        check_event(b"data: [DONE]\n\n", key, "/v1/completions"),
        Ok(true)
    ));
}

#[test]
fn typed_stream_endings_are_route_specific() {
    let check = |frame: &str, route| check_event(frame.as_bytes(), "private", route);
    for kind in [
        "response.completed",
        "response.failed",
        "response.incomplete",
        "error",
    ] {
        let frame = format!("data: {{\"type\":\"{kind}\"}}\n\n");
        assert!(matches!(check(&frame, "/v1/responses"), Ok(true)));
    }
    let stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    assert!(matches!(check(stop, "/v1/messages"), Ok(true)));
    assert!(matches!(check(stop, "/v1/responses"), Ok(false)));
    for frame in [
        "data: [DONE]\n\n",
        "event: message_stop\n\n",
        "event: message_stop\ndata: {\"type\":\"message_delta\"}\n\n",
        "event: message_stop\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    ] {
        assert!(check(frame, "/v1/messages").is_err());
        assert!(check(frame, "/v1/responses").is_err());
    }
}
