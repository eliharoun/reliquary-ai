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
pub(super) const ROUTE: &str = "/v1/chat/completions";
const LIMIT: usize = 64;
pub(super) const MAX_REPLY: usize = 128 * 1024;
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

pub(super) fn assess(reply: &Value, model: &str, elapsed: Duration) -> Option<ChatMeasurement> {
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
    pub(super) async fn measure_chat(&mut self) -> Result<ChatMeasurement, Denied> {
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
            let bytes = to_bytes(reply.into_body(), MAX_REPLY)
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
    review: crate::inputs::InputReview,
    code: SelectedCode,
    payload: PathBuf,
    context: u32,
}
impl Recording {
    pub(super) fn comparison_identity(&self, content: &str) -> Result<&str, Denied> {
        if self.review.binding.content_id() != content {
            return Err(Denied::Forbidden);
        }
        self.code
            .verify_cache(&self.payload)
            .map_err(|_| Denied::Unavailable)?;
        self.code.reviewed_manifest().ok_or(Denied::Unavailable)
    }

    pub(super) fn deliver(
        &self,
        gateway: &mut crate::gateway::Gateway,
        home: &std::path::Path,
        path: &std::path::Path,
        vault: rlq_vault::layout::Vault,
    ) -> io::Result<PathBuf> {
        gateway
            .issue_checked(home, path, vault, |vault, dir| {
                self.code
                    .verify_cache(&self.payload)
                    .map_err(|_| Denied::Forbidden)?;
                self.review
                    .verify(vault, dir)
                    .map_err(|_| Denied::Forbidden)
            })
            .map_err(|_| io::ErrorKind::PermissionDenied.into())
    }

    pub(super) fn take(
        inputs: SelectedInputs,
        code: SelectedCode,
        payload: PathBuf,
    ) -> Option<Self> {
        let context = inputs.context();
        let review = inputs.into_review()?;
        if !code.recordable() {
            return None;
        }
        Some(Self {
            review,
            context,
            code,
            payload,
        })
    }
}

/// One-shot proof handoff, issued only after stopping the measured child.
/// No prompt, generated text, credential or caller-supplied reply is retained.
pub struct PendingChat {
    isolation: crate::isolation::Evidence,
    trust: rlq_vault::disk::ModelTrust,
    owner: Box<dyn Fn() -> io::Result<()> + Send + Sync>,
    recording: Recording,
    generation: rlq_vault::layout::Generation,
    measured: ChatMeasurement,
}

impl Job {
    pub(super) async fn finish_chat(mut self) -> Result<PendingChat, Denied> {
        if self.scope.private_turns
            || !self.ready
            || !self.evidence.application_offline
            || self.evidence.protection() != crate::isolation::Protection::Enforced
            || self.scope.routes.as_slice() != [ROUTE]
        {
            return Err(Denied::Unavailable);
        }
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
        let trust = self
            .assets
            .take_stopped_trust()
            .map_err(|_| Denied::Unavailable)?;
        let watch = self.watch.clone();
        Ok(PendingChat {
            isolation: self.isolation().clone(),
            trust,
            owner: Box::new(move || watch.check()),
            recording,
            generation,
            measured,
        })
    }
}

impl PendingChat {
    /// Observations from this stopped job only. These are never reconstructed
    /// from a saved generation record or from the requested isolation method.
    pub fn isolation(&self) -> &crate::isolation::Evidence {
        &self.isolation
    }

    /// Blocking finalization for a previously approved run. Repeat the
    /// signed runtime and private cache review under the vault writer.
    #[cfg(all(
        test,
        any(
            target_arch = "aarch64",
            all(target_os = "linux", target_arch = "x86_64")
        )
    ))]
    fn save(
        self,
        v: &rlq_vault::layout::Vault,
        path: &std::path::Path,
        local: &Directory,
        total_memory: u64,
    ) -> io::Result<ChatMeasurement> {
        self.save_guarded(v, path, local, total_memory, || Ok(()), || Ok(()))
    }

    pub fn save_guarded(
        self,
        v: &rlq_vault::layout::Vault,
        path: &std::path::Path,
        local: &Directory,
        total_memory: u64,
        policy: impl Fn() -> io::Result<()>,
        baseline: impl Fn() -> io::Result<()>,
    ) -> io::Result<ChatMeasurement> {
        use io::ErrorKind::PermissionDenied as Deny;
        let check = || -> io::Result<()> {
            (self.owner)()?;
            policy()?;
            self.trust.verify().map_err(|_| Deny)?;
            (self.owner)()
        };
        check()?;
        baseline()?;
        let r = self.recording;
        let relative = r
            .review
            .root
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
        check()?;
        let tx = self
            .generation
            .claim(v, path, local.local_id(false).map_err(|_| Deny)?)
            .map_err(|_| Deny)?;
        check()?;
        let versions = v
            .root
            .child("engines")
            .and_then(|d| d.child("llama.cpp"))
            .map_err(|_| Deny)?;
        let current = r.code.recheck_selection(&versions, local, &r.payload)?;
        check()?;
        r.review
            .binding
            .record_guarded(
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
                || check().map_err(|e| rlq_vault::fsx::Failure::io(e.kind())),
                || baseline().map_err(|e| rlq_vault::fsx::Failure::io(e.kind())),
            )
            .map_err(|e| e.0)?;
        Ok(self.measured)
    }
}
