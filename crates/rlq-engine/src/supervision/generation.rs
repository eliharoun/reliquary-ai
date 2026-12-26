//! Fixed chat-v1 diagnostic for the private supervised server. Only completed
//! visible output can count. No arbitrary client request can issue a result.
use super::*;
use crate::gateway::Denied;
use axum::body::{Body, to_bytes};
use futures_util::future::{Either, select};
use serde_json::{Value, json};
use tokio::time::Instant as Clock;

#[cfg(test)]
pub(super) mod tests;
const ROUTE: &str = "/v1/chat/completions";
const LIMIT: usize = 64;
const QUESTION: &str = "Double each number from 1 through 10 in order. Reply only with the ten results separated by spaces.";
const ANSWER: &str = "2 4 6 8 10 12 14 16 18 20";

/// Volatile evidence. This is neither a signed run record nor an isolation claim.
pub struct ChatMeasurement {
    visible: u32,
    speed: u64,
    correct: bool,
}
impl ChatMeasurement {
    pub fn visible_tokens(&self) -> u32 {
        self.visible
    }
    pub fn millitokens_per_second(&self) -> u64 {
        self.speed
    }
    pub fn passed(&self) -> bool {
        self.correct
    }
}

fn assess(reply: &Value, model: &str, elapsed: Duration) -> Option<ChatMeasurement> {
    if reply.get("model")?.as_str()? != model
        || reply.get("object")? != "chat.completion"
        || reply.get("error").is_some_and(|v| !v.is_null())
    {
        return None;
    }
    let [choice] = reply.get("choices")?.as_array()?.as_slice() else {
        return None;
    };
    let message = choice.get("message")?;
    if choice.get("index")?.as_u64()? != 0
        || choice.get("finish_reason")? != "stop"
        || message.get("role")? != "assistant"
        || message
            .as_object()?
            .iter()
            .any(|(name, value)| !matches!(name.as_str(), "role" | "content") && !value.is_null())
    {
        return None;
    }
    let content = message.get("content")?.as_str()?;
    if content.len() > 1024 || !content.bytes().all(|b| b.is_ascii_digit() || b == b' ') {
        return None;
    }
    if let Some(details) = reply.pointer("/usage/completion_tokens_details")
        && details.as_object()?.values().any(|v| v.as_u64() != Some(0))
    {
        return None;
    }
    let tokens = choice.pointer("/logprobs/content")?.as_array()?;
    if tokens.len() > LIMIT
        || reply.pointer("/usage/completion_tokens")?.as_u64()? != tokens.len() as u64
    {
        return None;
    }
    let mut remaining = content;
    let mut visible = 0u32;
    for t in tokens {
        let token = t.get("token")?.as_str()?;
        let bytes = t.get("bytes")?.as_array()?;
        if token.is_empty()
            || t.get("logprob")?.as_f64()? > 0.0
            || !bytes
                .iter()
                .map(Value::as_u64)
                .eq(token.bytes().map(|b| Some(u64::from(b))))
        {
            return None;
        }
        remaining = remaining.strip_prefix(token)?;
        if token.bytes().any(|b| b.is_ascii_digit()) {
            visible += 1;
        }
    }
    if !remaining.is_empty() || visible < 8 {
        return None;
    }
    let speed =
        u64::try_from((u128::from(visible) * 1_000_000_000_000).checked_div(elapsed.as_nanos())?)
            .ok()?;
    (speed > 0).then_some(ChatMeasurement {
        visible,
        speed,
        correct: content.trim() == ANSWER,
    })
}

impl Job {
    /// Requires exclusive access to an authenticated ready job. The probe
    /// cannot run concurrently with public forwarding or accept a user prompt.
    pub async fn measure_chat(&mut self) -> Result<ChatMeasurement, Denied> {
        use Denied::{Unavailable, Unsupported};
        if !self.ready || !self.evidence.private_ipc {
            return Err(Unavailable);
        }
        if !self.scope.routes.iter().any(|route| route == ROUTE) {
            return Err(Unsupported);
        }
        let key = &self.credential.as_ref().ok_or(Unavailable)?.key;
        let data = json!({"model":self.scope.model,"messages":[{"role":"user","content":QUESTION}],
            "stream":false,"temperature":0,"max_tokens":LIMIT,"logprobs":true});
        let body = serde_json::to_vec(&data).map_err(|_| Unavailable)?;
        let request = hyper::Request::post(ROUTE)
            .header("content-type", "application/json")
            .header("content-length", body.len());
        let start = Clock::now();
        let exchange = async {
            let reply = self
                .exchange(request, Body::from(body))
                .await
                .map_err(|_| Unavailable)?
                .ok_or(Unavailable)?;
            forward::check_response(reply.status(), reply.headers(), false)?;
            let bytes = to_bytes(reply.into_body(), 128 * 1024)
                .await
                .map_err(|_| Unavailable)?;
            let elapsed = start.elapsed();
            let reply = forward::check_json(&bytes, key)?;
            let result = assess(&reply, &self.scope.model, elapsed).ok_or(Unavailable)?;
            self.check_mappings().await.map_err(|_| Unavailable)?;
            Ok(result)
        };
        let monitor = std::pin::pin!(self.monitor_mappings());
        let response = std::pin::pin!(exchange);
        match self
            .guarded(start + Duration::from_secs(300), select(monitor, response))
            .await?
        {
            Either::Left(_) => Err(Unavailable),
            Either::Right((outcome, _)) => outcome,
        }
    }
}

pub(super) struct Recording {
    binding: rlq_vault::disk::GenerationBinding,
    model: PathBuf,
    runtime: crate::release::Candidate,
    code: SelectedCode,
    payload: PathBuf,
    key: String,
    os: String,
    context: u32,
}
impl Recording {
    pub(super) fn take(
        mut inputs: SelectedInputs,
        mut code: SelectedCode,
        payload: PathBuf,
    ) -> Option<Self> {
        let (binding, model) = inputs.binding.take()?;
        let (runtime, key, os) = code.review.take()?;
        if !runtime.cache_verified || runtime.server_sha256 != code.program().digest {
            return None;
        }
        Some(Self {
            binding,
            model,
            runtime,
            key,
            os,
            context: inputs.context(),
            code,
            payload,
        })
    }
}

/// One-shot proof handoff, issued only after stopping the measured child.
/// No prompt, generated text, credential or caller-supplied reply is retained.
pub struct PendingChat {
    recording: Recording,
    generation: rlq_vault::layout::Generation,
    measured: ChatMeasurement,
}

impl Job {
    pub async fn finish_chat(mut self) -> Result<PendingChat, Denied> {
        let recording = self.scope.recording.take().ok_or(Denied::Unavailable)?;
        recording
            .code
            .verify_cache(&recording.payload)
            .map_err(|_| Denied::Unavailable)?;
        let measured = self.measure_chat().await?;
        recording
            .code
            .verify_cache(&recording.payload)
            .map_err(|_| Denied::Unavailable)?;
        self.alive().map_err(|_| Denied::Unavailable)?;
        self.stop().map_err(|_| Denied::Unavailable)?;
        self.watch.check().map_err(|_| Denied::Unavailable)?;
        let generation = self.assets.generation.clone();
        generation.verify().map_err(|_| Denied::Unavailable)?;
        Ok(PendingChat {
            recording,
            generation,
            measured,
        })
    }
}

impl PendingChat {
    /// Blocking finalization for a previously approved run. Repeat the
    /// signed runtime and private cache review under the vault writer.
    pub fn save(
        self,
        v: &rlq_vault::layout::Vault,
        path: &std::path::Path,
        local: &Directory,
        total_memory: u64,
    ) -> io::Result<ChatMeasurement> {
        use io::ErrorKind::PermissionDenied as Deny;
        let r = self.recording;
        let relative = r
            .model
            .strip_prefix(path.join("models"))
            .map_err(|_| Deny)?
            .to_str()
            .ok_or(Deny)?;
        let (group, leaf) = relative.split_once('/').ok_or(Deny)?;
        let model = v
            .models
            .child(group)
            .and_then(|d| d.child(leaf))
            .map_err(|_| Deny)?;
        let tx = self
            .generation
            .claim(v, path, local.local_id(false).map_err(|_| Deny)?)
            .map_err(|_| Deny)?;
        let versions = v
            .root
            .child("engines")
            .and_then(|d| d.child("llama.cpp"))
            .map_err(|_| Deny)?;
        r.code.verify_cache(&r.payload)?;
        let old = r.runtime;
        let current = crate::archive::stored::select(
            &versions,
            local,
            &old.target,
            &r.os,
            &r.key,
            Some(&old.version),
        )
        .map_err(|_| Deny)?
        .ok_or(Deny)?;
        if !current.cache_verified
            || current.version != old.version
            || current.target != old.target
            || current.signer != old.signer
            || current.server_sha256 != old.server_sha256
            || current.manifest_sha256 != old.manifest_sha256
            || current.source_manifest_sha256 != old.source_manifest_sha256
        {
            return Err(Deny.into());
        }
        r.code.verify_cache(&r.payload)?;
        r.binding
            .record(
                &tx,
                local,
                &model,
                rlq_vault::disk::MeasuredRun {
                    version: &current.version,
                    target: &current.target,
                    signer: &current.signer,
                    server: &current.server_sha256,
                    manifest: &current.manifest_sha256,
                    source: &current.source_manifest_sha256,
                    context: r.context,
                    total_memory,
                    visible: self.measured.visible,
                    speed: self.measured.speed,
                    correct: self.measured.correct,
                },
            )
            .map_err(|e| e.0)?;
        Ok(self.measured)
    }
}
