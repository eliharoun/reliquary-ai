//! The WebView gets a single-use ticket, never the transcript or launch proof.
//! A dropped ticket also drops the only conversation and its supervised worker.
use super::*;
use rlq_engine::{chat::ResponseBudget, supervision::GalleryOwner};
use std::{rc::Rc, sync::atomic::Ordering};

struct Lease {
    cx: Rc<Context>,
    connected: ConnectedVault,
    owner: GalleryOwner,
    started: Instant,
}

impl Lease {
    fn check(&self) -> Result<()> {
        if self.started.elapsed() >= Duration::from_secs(3600) {
            return Err(Fault::Expired);
        }
        if crate::transfer_cancellation().load(Ordering::Acquire) || !self.owner.live() {
            return Err(Fault::Cancelled);
        }
        Ok(())
    }

    fn verify(&self) -> Result<()> {
        self.check()?;
        if self.connected.confirm(&self.cx.home)? != self.cx.vault {
            return Err(Fault::Changed);
        }
        self.check()
    }
}

pub struct DesktopVaultChat {
    lease: Rc<Lease>,
    session: Conversation<'static>,
    gateway: Gateway,
    ticket: String,
    model: String,
    context: u32,
    turns: Vec<[String; 2]>,
}

fn validate_prompt(prompt: &str, turns: &[[String; 2]]) -> Result<()> {
    if prompt.len() > 8192
        || prompt.trim().is_empty()
        || prompt.chars().any(|c| {
            (c.is_control() && !matches!(c, '\t' | '\n'))
                || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        || turns.len() >= 16
        || serde_json::to_vec(turns).map_err(|_| Fault::Invalid)?.len() > 524288
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

impl DesktopVaultChat {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        cx: Context,
        drive: &str,
        model: &str,
        context: u32,
        version: &str,
        key: &str,
        inputs: &str,
        manifest: &str,
    ) -> Result<Option<Self>> {
        if cx.caller != "desktop" || !cx.offline || cx.kit.is_some() {
            return Err(Fault::Restricted);
        }
        records::id(drive).map_err(|_| Fault::Invalid)?;
        crate::validate_identity_digest(inputs)?;
        crate::validate_identity_digest(manifest)?;
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let connected = ConnectedVault::inspect(&history(&cx.home)?, drive)?;
        if connected.path != cx.vault {
            return Err(Fault::Changed);
        }
        let review = Review::prepare(&cx, model, context, version, key, false, false)?;
        let r = &review.request;
        if r.pin.vault_id != drive || r.pin.inputs_sha256 != inputs || r.pin.manifest != manifest {
            return Err(Fault::Changed);
        }
        let gateway = Gateway::new(cx.gateway_port(None)?, model).map_err(|_| Fault::Restricted)?;
        let mut plan = r.view()?;
        let fields = plan.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("name".into(), json!(review.name));
        fields.insert("created_at".into(), json!(r.issued));
        let stopped = crate::transfer_cancellation();
        let live = || owner.live() && !stopped.load(Ordering::Acquire);
        let expired = || {
            r.fresh(review.start.elapsed(), Timestamp::now().as_second())
                .is_err()
        };
        if !diagnostic::ask_vault_chat(&plan, &live, expired)? {
            return Ok(None);
        }
        let lease = Rc::new(Lease {
            cx: Rc::new(cx),
            connected,
            owner,
            started: Instant::now(),
        });
        lease.verify()?;
        let guard = lease.clone();
        let session = review.launch(lease.cx.clone(), move || guard.check().is_ok())?;
        lease.verify()?;
        Ok(Some(Self {
            lease,
            session,
            gateway,
            ticket: Uuid::now_v7().to_string(),
            model: model.into(),
            context,
            turns: Vec::new(),
        }))
    }

    pub fn status(&self) -> Value {
        json!({"id":self.ticket,"vault_id":self.lease.connected.id,"model_id":self.model,
            "turn":self.turns.len(),"context":self.context,"history":false,"engine":"llama.cpp"})
    }

    fn verify(&self, id: &str, drive: &str, model: &str) -> Result<()> {
        if self.ticket != id || self.lease.connected.id != drive || self.model != model {
            return Err(Fault::Changed);
        }
        self.lease.verify()
    }

    pub fn send(
        mut self,
        id: &str,
        drive: &str,
        model: &str,
        prompt: &str,
        mut emit: impl FnMut(&str) -> Result<()>,
    ) -> Result<Self> {
        self.verify(id, drive, model)?;
        validate_prompt(prompt, &self.turns)?;
        let request = self
            .gateway
            .chat_request(prompt, &self.turns)
            .map_err(|_| Fault::Restricted)?;
        if request.route != "/v1/chat/completions" {
            return Err(Fault::Restricted);
        }
        let lease = self.lease.clone();
        let events = self.session.begin(
            request.body.ok_or(Fault::Invalid)?,
            Box::new(move || lease.check().is_err()),
        )?;
        let mut budget = ResponseBudget::default();
        let mut reply = String::new();
        let mut checked = None;
        for event in events {
            self.lease.check()?;
            let text = budget
                .consume(&event.map_err(|_| Fault::Restricted)?)
                .map_err(|_| Fault::Invalid)?;
            if text.is_empty() {
                continue;
            }
            if checked.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250)) {
                self.lease.verify()?;
                checked = Some(Instant::now());
            }
            emit(&text)?;
            reply.push_str(&text);
        }
        budget.finish().map_err(|_| Fault::Invalid)?;
        self.lease.verify()?;
        self.turns.push([prompt.into(), reply]);
        self.ticket = Uuid::now_v7().to_string();
        Ok(self)
    }

    pub fn end(self, id: &str, drive: &str, model: &str) -> Result<()> {
        self.verify(id, drive, model)?;
        drop(self.turns);
        self.session.finish()?;
        self.lease.verify()
    }
}

#[test]
fn vault_chat_prompts_and_history_are_bounded() -> Result<()> {
    validate_prompt("one\n\ttwo", &[])?;
    validate_prompt(&"🦀".repeat(2048), &[])?;
    for text in [
        " ",
        "\t\n",
        "a\0",
        "b\r",
        "c\u{061c}",
        "d\u{200f}",
        "e\u{202e}",
        "f\u{2066}",
        &"🦀".repeat(2049),
    ] {
        assert!(validate_prompt(text, &[]).is_err());
    }
    let history = vec![["prompt".into(), "reply".into()]; 16];
    assert!(validate_prompt("hi", &history).is_err());
    assert!(validate_prompt("hi", &[["prompt".into(), "x".repeat(524288)]]).is_err());
    Ok(())
}
