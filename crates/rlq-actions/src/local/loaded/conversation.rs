//! A private, memory-only conversation. The caller can supply only the next
//! user message. Any failure drops the transcript and the single-use grant.
use super::*;
use rlq_engine::{
    chat::ResponseBudget,
    gateway::Gateway,
    provider::{Mode, tested_cli},
};
use rlq_source::local_chat;

pub struct DesktopConversation {
    proof: DesktopLoaded,
    started: Instant,
    ticket: String,
    gateway: Gateway,
    turns: Vec<[String; 2]>,
}

fn prompt_ok(prompt: &str) -> bool {
    prompt.len() <= 8192
        && !prompt.trim().is_empty()
        && !prompt
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
}

#[test]
fn bounded_desktop_prompts() {
    assert!(prompt_ok("one\n\ttwo"));
    assert!(prompt_ok(&"🦀".repeat(2048)));
    for text in ["   ", "\t\n", "one\r", "a\0", "a\u{7f}", &"🦀".repeat(2049)] {
        assert!(!prompt_ok(text));
    }
}

impl DesktopLoaded {
    pub fn start_chat(
        self,
        cx: &Context,
        id: &str,
        drive: &str,
        model: &str,
        confirmation: &str,
    ) -> Result<DesktopConversation> {
        if self.id != id
            || self.drive != drive
            || self.model != model
            || confirmation != self.address()
            || !matches!(self.target, Target::Ollama { .. })
            || ollama::port() != 11434
        {
            return Err(Fault::Restricted);
        }
        self.verify(cx)?;
        self.root.require_local_write()?;
        let gateway = Gateway::new(cx.gateway_port(None)?, model).map_err(|_| Fault::Restricted)?;
        let session = DesktopConversation {
            proof: self,
            gateway,
            started: Instant::now(),
            ticket: Uuid::now_v7().to_string(),
            turns: Vec::new(),
        };
        session.verify(cx)?;
        Ok(session)
    }
}

impl DesktopConversation {
    pub fn status(&self) -> Value {
        json!({"id":self.ticket,"vault_id":self.proof.drive,"model_id":self.proof.model,
            "turn":self.turns.len(),"context":self.proof.context,"history":false})
    }

    fn check_time(&self) -> Result<()> {
        if self.started.elapsed() >= Duration::from_secs(3600) {
            return Err(Fault::Expired);
        }
        if crate::transfer_cancellation().load(std::sync::atomic::Ordering::Acquire) {
            return Err(Fault::Cancelled);
        }
        Ok(())
    }

    fn verify(&self, cx: &Context) -> Result<&str> {
        self.check_time()?;
        let p = &self.proof;
        let Target::Ollama { tag, manifest } = &p.target else {
            return Err(Fault::Restricted);
        };
        let import = tag
            .strip_prefix("reliquary/")
            .and_then(|s| s.strip_suffix(":latest"))
            .ok_or(Fault::Invalid)?;
        let id = records::id(import).map_err(|_| Fault::Invalid)?;
        p.verify_current(cx)?;
        if ollama::port() != 11434 || tested_cli(Mode::Ollama) != Some("0.35.1") {
            return Err(Fault::Unsupported);
        }
        p.root.require_local_write()?;
        ollama::chat::running(id, tag, manifest, p.context)?;
        p.verify_current(cx)?;
        p.root.require_local_write()?;
        self.check_time()?;
        Ok(tag)
    }

    pub fn send(
        mut self,
        cx: &Context,
        ticket: &str,
        drive: &str,
        model: &str,
        prompt: String,
        mut display: impl FnMut(&str) -> Result<()>,
    ) -> Result<Self> {
        if self.ticket != ticket || self.proof.drive != drive || self.proof.model != model {
            return Err(Fault::Changed);
        }
        if !prompt_ok(&prompt)
            || self.turns.len() >= 16
            || serde_json::to_vec(&self.turns)
                .map_err(|_| Fault::Invalid)?
                .len()
                > 524288
        {
            return Err(Fault::Invalid);
        }
        let dispatch = self
            .gateway
            .chat_request(&prompt, &self.turns)
            .map_err(|_| Fault::Restricted)?;
        let body = dispatch.body.ok_or(Fault::Invalid)?;
        if dispatch.route != "/v1/chat/completions"
            || body.get("model").and_then(Value::as_str) != Some(model)
        {
            return Err(Fault::Restricted);
        }
        let messages = body
            .get("messages")
            .and_then(Value::as_array)
            .ok_or(Fault::Invalid)?;
        let tag = self.verify(cx)?;
        let payload = json!({"model":tag,"stream":true,"messages":messages,"options":{"num_ctx":self.proof.context}});
        let stream = local_chat::ollama_stream(&payload).map_err(transport)?;
        let mut budget = ResponseBudget::default();
        let mut reply = String::new();
        let mut checked = None;
        for row in stream {
            self.check_time()?;
            let delta =
                ollama::chat::event(tag, row.map_err(transport)?).map_err(|_| Fault::Invalid)?;
            let text = budget.consume(&delta).map_err(|_| Fault::Invalid)?;
            if text.is_empty() {
                continue;
            }
            if checked.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250)) {
                self.proof.verify_current(cx)?;
                self.proof.root.require_local_write()?;
                checked = Some(Instant::now());
            }
            self.check_time()?;
            display(&text)?;
            reply.push_str(&text);
        }
        budget.finish().map_err(|_| Fault::Invalid)?;
        self.verify(cx)?;
        self.turns.push([prompt, reply]);
        self.ticket = Uuid::now_v7().to_string();
        Ok(self)
    }
}

fn transport(error: rlq_source::Error) -> Fault {
    match error {
        rlq_source::Error::Cancelled => Fault::Cancelled,
        rlq_source::Error::Invalid => Fault::Invalid,
        _ => Fault::Offline,
    }
}
