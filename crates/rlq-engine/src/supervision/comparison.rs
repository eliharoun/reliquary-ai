//! One exclusive, timed comparison request. Only a reviewed offline job can
//! consume a prompt. This path cannot issue a diagnostic or a history receipt.
use super::*;
use crate::gateway::Denied::{self, Unavailable as Bad};
use axum::body::{Body, Bytes};
use futures_util::{
    StreamExt,
    future::{Either, select},
};
use serde_json::{Value, json};
use tokio::time::Instant as Clock;

#[cfg(test)]
pub(super) mod tests;
pub(super) const ROUTE: &str = "/v1/chat/completions";
const MAX_TEXT: usize = 65536;

pub struct Turn {
    pub text: String,
    pub first_visible_ms: u64,
    pub tokens_per_second: f64,
    /// Kernel-reported lifetime peak resident bytes through this turn for
    /// the supervised runtime alone. Unavailable on hosts offering only RSS.
    pub peak_bytes: Option<u64>,
}

#[derive(Default)]
struct Transcript {
    wire: usize,
    pending: Vec<u8>,
    text: String,
    tokens: u64,
    visible: u64,
    first: Option<Duration>,
    stopped: bool,
    usage: bool,
    done: bool,
}
impl Transcript {
    fn push(
        &mut self,
        mut bytes: Bytes,
        model: &str,
        key: &str,
        limit: u32,
        elapsed: Duration,
    ) -> Result<(), Denied> {
        self.wire = self
            .wire
            .checked_add(bytes.len())
            .filter(|&n| n <= 16 << 20)
            .ok_or(Bad)?;
        while !bytes.is_empty() {
            if self.done {
                return Err(Bad);
            }
            let n = bytes
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |n| n + 1);
            if n > (1 << 20) - self.pending.len() {
                return Err(Bad);
            }
            self.pending.extend_from_slice(&bytes.split_to(n));
            if self.pending.ends_with(b"\n\n") || self.pending.ends_with(b"\r\n\r\n") {
                let frame = std::str::from_utf8(&self.pending).map_err(|_| Bad)?;
                if frame.contains(key) {
                    return Err(Bad);
                }
                let mut data = None;
                for line in frame.lines() {
                    if line.contains(['\r', '\0']) {
                        return Err(Bad);
                    }
                    if line.is_empty() || line.starts_with(':') {
                        continue;
                    }
                    let value = line.strip_prefix("data:").ok_or(Bad)?;
                    if data
                        .replace(value.strip_prefix(' ').unwrap_or(value))
                        .is_some()
                    {
                        return Err(Bad);
                    }
                }
                match data {
                    None => (),
                    Some("[DONE]") if self.usage => self.done = true,
                    Some(raw) => self.event(
                        forward::check_json(raw.as_bytes(), key)?,
                        model,
                        limit,
                        elapsed,
                    )?,
                }
                self.pending.clear();
            }
        }
        Ok(())
    }

    fn event(
        &mut self,
        event: Value,
        model: &str,
        limit: u32,
        elapsed: Duration,
    ) -> Result<(), Denied> {
        if self.usage
            || event.get("model").and_then(Value::as_str) != Some(model)
            || event.get("object").and_then(Value::as_str) != Some("chat.completion.chunk")
            || event.get("error").is_some()
        {
            return Err(Bad);
        }
        let choices = event.get("choices").and_then(Value::as_array).ok_or(Bad)?;
        if self.stopped {
            if !choices.is_empty()
                || event
                    .pointer("/usage/completion_tokens")
                    .and_then(Value::as_u64)
                    != Some(self.tokens)
                || event
                    .pointer("/usage/completion_tokens_details")
                    .is_some_and(|v| {
                        !v.is_null()
                            && v.as_object()
                                .is_none_or(|d| d.values().any(|n| n.as_u64() != Some(0)))
                    })
            {
                return Err(Bad);
            }
            self.usage = true;
            return Ok(());
        }
        let [choice] = choices.as_slice() else {
            return Err(Bad);
        };
        let delta = choice.get("delta").and_then(Value::as_object).ok_or(Bad)?;
        if choice.get("index").and_then(Value::as_u64) != Some(0)
            || event.get("usage").is_some_and(|v| !v.is_null())
            || delta.get("role").is_some_and(|v| v != "assistant")
            || delta
                .iter()
                .any(|(k, v)| !matches!(k.as_str(), "content" | "role") && !v.is_null())
            || choice.get("text").is_some()
        {
            return Err(Bad);
        }
        if let Some(reason) = choice.get("finish_reason").filter(|v| !v.is_null()) {
            if reason != "stop" {
                return Err(Bad);
            }
            self.stopped = true;
        }
        let text = match delta.get("content") {
            None | Some(Value::Null) => "",
            Some(v) => v.as_str().ok_or(Bad)?,
        };
        if text.len() > MAX_TEXT - self.text.len() {
            return Err(Bad);
        }
        let mut rest = text;
        if let Some(probs) = choice.get("logprobs").filter(|v| !v.is_null()) {
            let tokens = probs.get("content").and_then(Value::as_array).ok_or(Bad)?;
            for entry in tokens {
                let token = entry.get("token").and_then(Value::as_str).ok_or(Bad)?;
                if token.is_empty()
                    || entry.get("logprob").and_then(Value::as_f64).ok_or(Bad)? > 0.0
                    || !entry
                        .get("bytes")
                        .and_then(Value::as_array)
                        .ok_or(Bad)?
                        .iter()
                        .map(Value::as_u64)
                        .eq(token.bytes().map(|b| Some(b.into())))
                {
                    return Err(Bad);
                }
                rest = rest.strip_prefix(token).ok_or(Bad)?;
                self.tokens += 1;
                if self.tokens > u64::from(limit) {
                    return Err(Bad);
                }
                if !token.trim().is_empty() {
                    self.first.get_or_insert(elapsed);
                    self.visible += 1;
                }
            }
        }
        if !rest.is_empty() {
            return Err(Bad);
        }
        self.text.push_str(text);
        Ok(())
    }
    fn finish(self, elapsed: Duration, key: &str) -> Result<Turn, Denied> {
        if !self.done
            || !self.pending.is_empty()
            || self.text.contains(key)
            || crate::chat::has_reasoning_marker(&self.text)
            || elapsed.is_zero()
        {
            return Err(Bad);
        }
        Ok(Turn {
            text: self.text,
            peak_bytes: None,
            first_visible_ms: self
                .first
                .ok_or(Bad)?
                .as_millis()
                .try_into()
                .map_err(|_| Bad)?,
            tokens_per_second: self.visible as f64 / elapsed.as_secs_f64(),
        })
    }
}

// Offline contract review returns no generated text or timing evidence.
pub(super) fn captured_stream(bytes: Bytes, model: &str, key: &str, limit: u32) -> bool {
    let mut transcript = Transcript::default();
    let elapsed = Duration::from_secs(1);
    transcript
        .push(bytes, model, key, limit, elapsed)
        .and_then(|()| transcript.finish(elapsed, key))
        .is_ok()
}

impl Job {
    pub fn comparison_identity(&self, content: &str) -> Result<&str, Denied> {
        self.private_identity(content)
    }

    pub(super) fn private_identity(&self, content: &str) -> Result<&str, Denied> {
        if !self.scope.private_turns
            || !self.ready
            || !self.evidence.private_ipc
            || !self.evidence.application_offline
            || self.evidence.protection() != crate::isolation::Protection::Enforced
            || self.scope.routes.as_slice() != [ROUTE]
        {
            return Err(Denied::Forbidden);
        }
        self.alive().map_err(|_| Bad)?;
        self.scope
            .recording
            .as_ref()
            .ok_or(Bad)?
            .comparison_identity(content)
    }

    pub async fn comparison_turn(
        &mut self,
        content: &str,
        prompt: &str,
        temperature: f64,
        seed: u64,
        limit: u32,
    ) -> Result<Turn, Denied> {
        self.comparison_identity(content)?;
        let result = self
            .timed_exchange(prompt, temperature, seed, limit)
            .await?;
        self.comparison_identity(content)?;
        Ok(result)
    }

    async fn timed_exchange(
        &mut self,
        prompt: &str,
        temperature: f64,
        seed: u64,
        limit: u32,
    ) -> Result<Turn, Denied> {
        if !self.ready
            || !self.evidence.private_ipc
            || !self.scope.routes.iter().any(|r| r == ROUTE)
        {
            return Err(Denied::Forbidden);
        }
        let key = &self.credential.as_ref().ok_or(Bad)?.key;
        if prompt.len() > 8192
            || prompt.trim().is_empty()
            || prompt.contains(key.as_str())
            || !(0.0..=2.0).contains(&temperature)
            || !(1..=8192).contains(&limit)
        {
            return Err(Denied::BadRequest);
        }
        let request = json!({"model":self.scope.model,"messages":[{"role":"user","content":prompt}],
            "temperature":temperature,"seed":seed,"max_tokens":limit,"stream":true,
            "stream_options":{"include_usage":true},"logprobs":true});
        let turn = self
            .private_exchange(request, limit, || false, |_| Ok(()))
            .await?;
        #[cfg(target_os = "linux")]
        let turn = Turn {
            peak_bytes: self.comparison_peak(),
            ..turn
        };
        Ok(turn)
    }

    /// Both private protocols require authenticated SSE, per-token byte
    /// agreement, a clean stop and final accounting. Only chat emits deltas.
    pub(super) async fn private_exchange(
        &self,
        request: Value,
        limit: u32,
        cancelled: impl Fn() -> bool,
        mut output: impl FnMut(&str) -> Result<(), Denied>,
    ) -> Result<Turn, Denied> {
        let key = &self.credential.as_ref().ok_or(Bad)?.key;
        let bytes = serde_json::to_vec(&request).map_err(|_| Bad)?;
        let head = hyper::Request::post(ROUTE)
            .header("content-type", "application/json")
            .header("content-length", bytes.len());
        self.check_mappings().await.map_err(|_| Bad)?;
        if cancelled() {
            return Err(Bad);
        }
        let start = Clock::now();
        let exchange = async {
            let reply = self
                .exchange(head, Body::from(bytes))
                .await
                .map_err(|_| Bad)?
                .ok_or(Bad)?;
            forward::check_response(reply.status(), reply.headers(), true)?;
            let mut stream = reply.into_body().into_data_stream();
            let mut transcript = Transcript::default();
            while let Some(chunk) = stream.next().await {
                self.alive().map_err(|_| Bad)?;
                let before = transcript.text.len();
                transcript.push(
                    chunk.map_err(|_| Bad)?,
                    &self.scope.model,
                    key,
                    limit,
                    start.elapsed(),
                )?;
                if before < transcript.text.len() {
                    output(transcript.text.get(before..).ok_or(Bad)?)?;
                }
                tokio::task::yield_now().await;
            }
            let turn = transcript.finish(start.elapsed(), key)?;
            self.check_mappings().await.map_err(|_| Bad)?;
            Ok(turn)
        };
        let monitor = std::pin::pin!(self.monitor_mappings());
        let response = std::pin::pin!(exchange);
        match self
            .guarded(start + Duration::from_secs(300), select(monitor, response))
            .await?
        {
            Either::Left(_) => Err(Bad),
            Either::Right((result, _)) => result,
        }
    }
}
