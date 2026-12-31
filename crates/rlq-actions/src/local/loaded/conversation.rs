//! A private, memory-only conversation. The caller can supply only the next
//! user message. Any failure drops the transcript and the single-use grant.
use super::*;
use rlq_engine::{
    gateway::Gateway,
    provider::{Mode, tested_cli},
    supervision::GalleryOwner,
};
use rlq_source::local_chat;
use std::rc::Rc;

pub struct DesktopConversation {
    proof: DesktopLoaded,
    owner: Rc<GalleryOwner>,
    started: Instant,
    ticket: String,
    gateway: Gateway,
    turns: Vec<[String; 2]>,
}

fn prompt_ok(prompt: &str) -> bool {
    prompt.len() <= 8192 && rlq_engine::chat::valid_chat_text(prompt)
}

#[test]
fn bounded_desktop_prompts() {
    assert!(prompt_ok("one\n\ttwo"));
    assert!(prompt_ok(&"🦀".repeat(2048)));
    for text in [
        "   ",
        "\t\n",
        "one\r",
        "a\0",
        "a\u{7f}",
        "x\u{200f}",
        "x\u{202e}",
        "x\u{061c}",
        &"🦀".repeat(2049),
    ] {
        assert!(!prompt_ok(text));
    }
}

impl DesktopLoaded {
    pub(super) fn verified_tag(&self, cx: &Context) -> Result<&str> {
        let Target::Ollama { tag, manifest } = &self.target else {
            return Err(Fault::Restricted);
        };
        let import = tag
            .strip_prefix("reliquary/")
            .and_then(|s| s.strip_suffix(":latest"))
            .ok_or(Fault::Invalid)?;
        let id = records::id(import).map_err(|_| Fault::Invalid)?;
        self.verify_current(cx)?;
        if ollama::port() != 11434 || tested_cli(Mode::Ollama) != Some("0.35.1") {
            return Err(Fault::Unsupported);
        }
        self.root.require_local_write()?;
        self.verify_installation()?;
        ollama::chat::running(id, tag, manifest, self.context)?;
        self.verify_current(cx)?;
        self.root.require_local_write()?;
        self.verify_installation()?;
        Ok(tag)
    }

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
        let owner = Rc::new(GalleryOwner::capture().map_err(|_| Fault::Cancelled)?);
        self.verify(cx)?;
        self.root.require_local_write()?;
        let gateway = Gateway::new(cx.gateway_port(None)?, model).map_err(|_| Fault::Restricted)?;
        let session = DesktopConversation {
            proof: self,
            owner: owner.clone(),
            gateway,
            started: Instant::now(),
            ticket: Uuid::now_v7().to_string(),
            turns: Vec::new(),
        };
        local_chat::while_owned(move || owner.live(), || session.verify(cx))
            .map_err(transport)??;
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
        if !self.owner.live()
            || crate::transfer_cancellation().load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(Fault::Cancelled);
        }
        Ok(())
    }

    fn verify(&self, cx: &Context) -> Result<&str> {
        self.check_time()?;
        let tag = self.proof.verified_tag(cx)?;
        self.check_time()?;
        Ok(tag)
    }

    /// Consume the chat ticket and discard all messages. Recheck local evidence
    /// only. The next operation needs a new decision before contacting Ollama.
    pub fn end_for_memory(
        self,
        cx: &Context,
        ticket: &str,
        drive: &str,
        model: &str,
    ) -> Result<(DesktopLoaded, Value)> {
        if self.ticket != ticket || self.proof.drive != drive || self.proof.model != model {
            return Err(Fault::Changed);
        }
        self.check_time()?;
        drop(self.turns);
        drop(self.gateway);
        let mut proof = self.proof;
        proof.verify_current(cx)?;
        proof.root.require_local_write()?;
        proof.verify_installation()?;
        if self.started.elapsed() >= Duration::from_secs(3600) {
            return Err(Fault::Expired);
        }
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        if !self.owner.live() {
            return Err(Fault::Cancelled);
        }
        proof.id = Uuid::now_v7().to_string();
        proof.created = Instant::now();
        let report = json!({"id":ticket,"vault_id":drive,"model_id":model,
            "context":proof.context,"history":false,
            "inquiry":{"id":proof.id,"address":proof.address()}});
        Ok((proof, report))
    }

    pub fn send(
        self,
        cx: &Context,
        ticket: &str,
        drive: &str,
        model: &str,
        prompt: String,
        display: impl FnMut(&str) -> Result<()>,
    ) -> Result<Self> {
        if self.ticket != ticket || self.proof.drive != drive || self.proof.model != model {
            return Err(Fault::Changed);
        }
        let owner = self.owner.clone();
        local_chat::while_owned(
            move || owner.live(),
            || self.turn(cx, model, prompt, display),
        )
        .map_err(transport)?
    }

    fn turn(
        mut self,
        cx: &Context,
        model: &str,
        prompt: String,
        mut display: impl FnMut(&str) -> Result<()>,
    ) -> Result<Self> {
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
        let mut checked = None;
        let reply = ollama::chat::answer(tag, stream, || {
            self.check_time()?;
            if checked.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250)) {
                self.proof.verify_current(cx)?;
                self.proof.root.require_local_write()?;
                self.proof.verify_installation()?;
                checked = Some(Instant::now());
            }
            self.check_time()
        })?;
        self.verify(cx)?;
        for text in rlq_engine::chat::reply_chunks(&reply) {
            self.check_time()?;
            self.proof.verify_current(cx)?;
            self.proof.root.require_local_write()?;
            self.proof.verify_installation()?;
            display(text)?;
        }
        self.check_time()?;
        self.proof.verify_installation()?;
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
