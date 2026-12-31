//! Replay response bodies only. Nothing here can construct a job, access an
//! application profile or issue a generation receipt.
use super::{comparison, forward, generation, readiness};
use axum::body::{Body, Bytes};
use hyper::Response;
use rlq_vault::records;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

// Captures use a disposable fixed alias and never include real credentials.
// Elapsed time is synthetic and must not appear in any result.
const MODEL: &str = "demo";
const SENTINEL: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    status: u16,
    content_type: String,
    body: String,
}

impl Capture {
    fn response(&self) -> Option<Response<()>> {
        if self.content_type.len() > 256 {
            return None;
        }
        Response::builder()
            .status(self.status)
            .header("content-type", &self.content_type)
            .body(())
            .ok()
    }

    async fn health(&self, expected: u16) -> bool {
        let Some(response) = self.response() else {
            return false;
        };
        readiness::health_status(response.map(|()| Body::from(self.body.clone()))).await
            == Ok(expected)
    }

    fn accepted(&self, stream: bool) -> bool {
        self.response().is_some_and(|response| {
            forward::check_response(response.status(), response.headers(), stream).is_ok()
        })
    }

    fn diagnostic(&self) -> Option<bool> {
        if !self.accepted(false) || self.body.len() > generation::MAX_REPLY {
            return None;
        }
        let reply = forward::check_json(self.body.as_bytes(), SENTINEL).ok()?;
        Some(generation::assess(&reply, MODEL, Duration::from_secs(1))?.passed())
    }
}

/// Offline maintainer comparison of bounded captures. A true result means
/// only that four supplied responses matched the private protocol. There is
/// no peer authentication, framing or credential evidence, and no launch.
pub async fn review_server_contract(raw: &[u8]) -> Option<(bool, Vec<u8>)> {
    if raw.len() > 1 << 20 {
        return None;
    }
    let mut envelope = records::parse(raw).ok()?;
    let fields = envelope.as_object_mut()?;
    if fields.len() != 4 {
        return None;
    }
    let mut take = |name| -> Option<Capture> {
        let value = fields.remove(name)?;
        // Named structs can otherwise deserialize from positional arrays.
        value.as_object()?;
        serde_json::from_value(value).ok()
    };
    let loading = take("loading")?;
    let ready = take("ready")?;
    let diagnostic = take("diagnostic")?;
    let stream = take("stream")?;
    let hashes = json!({
        "loading": records::digest(loading.body.as_bytes()),
        "ready": records::digest(ready.body.as_bytes()),
        "diagnostic": records::digest(diagnostic.body.as_bytes()),
        "stream": records::digest(stream.body.as_bytes()),
    });
    let loading = loading.health(503).await;
    let ready = ready.health(200).await;
    let answer = diagnostic.diagnostic();
    let stream = stream.accepted(true)
        && comparison::captured_stream(Bytes::from(stream.body), MODEL, SENTINEL, 64);
    let report = json!({
        "captures_sha256": records::digest(raw), "body_sha256":hashes,
        "loading":loading, "ready":ready, "diagnostic":answer.is_some(),
        "answer_correct":answer, "stream":stream, "execution":false, "verified":false,
    });
    Some((
        loading && ready && answer.is_some() && stream,
        serde_json::to_vec(&report).ok()?,
    ))
}

#[cfg(test)]
mod tests;
