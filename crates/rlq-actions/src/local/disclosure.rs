//! A trusted host supplies a pinned transport and a separate human review.
//! No client lookup, network, credential selection or process launch here.
use super::*;
use crate::{brain, reply_schema, translate};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime};

const REVIEW_LIFETIME: Duration = Duration::from_secs(300);

fn current(monotonic: Duration, wall: Option<Duration>) -> Result<()> {
    if monotonic >= REVIEW_LIFETIME || wall.is_none_or(|d| d >= REVIEW_LIFETIME) {
        return Err(Fault::Expired);
    }
    Ok(())
}

#[test]
fn expire_on_sleep_or_clock_rollback() {
    assert!(current(Duration::ZERO, Some(Duration::ZERO)).is_ok());
    for (elapsed, wall) in [
        (REVIEW_LIFETIME, Some(Duration::ZERO)),
        (Duration::ZERO, Some(REVIEW_LIFETIME)),
        (Duration::ZERO, None),
    ] {
        assert_eq!(current(elapsed, wall), Err(Fault::Expired));
    }
}

/// Supplied by the host after identifying the actual recipient. Do not infer
/// a remote destination from an executable name or model-generated fields.
pub struct ExternalTarget<'a> {
    pub client: Client,
    pub version: &'a str,
    pub recipient: &'a str,
    pub model: &'a str,
    pub executable_sha256: &'a str,
}

/// Only host-derived fields may appear in the human approval prompt.
/// Never serialize a reusable permission or include model/web text.
pub struct Disclosure<'a> {
    pub target: &'a ExternalTarget<'a>,
    pub turn: u8,
    pub bytes: usize,
    pub permitted: &'a [&'static str],
    pub inspections: &'a [&'static str],
    pub challenge: String,
    pub expires_in: Duration,
}

fn client(name: &str) -> Result<Client> {
    match name {
        "claude" => Ok(Client::ClaudeCode),
        "codex" => Ok(Client::Codex),
        _ => Err(Fault::Invalid),
    }
}
// Registration compatibility is independent of the external disclosure contract.
fn disclosure_version(client: Client) -> &'static str {
    match client {
        Client::ClaudeCode => "2.1.153",
        Client::Codex => "0.138.0",
    }
}

impl ExternalTarget<'_> {
    fn provider(&self) -> Result<&'static str> {
        if disclosure_version(self.client) != self.version
            || self.executable_sha256.len() != 64
            || !self
                .executable_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
            || self.recipient.len() > 253
            || !self.recipient.contains('.')
            || !self.recipient.split('.').all(|part| {
                (1..=63).contains(&part.len())
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
            || self.model.len() > 128
            || !self.model.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !self
                .model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err(Fault::Restricted);
        }
        Ok(match self.client {
            Client::ClaudeCode => "claude",
            Client::Codex => "codex",
        })
    }
}

impl Context {
    pub fn external_preview(
        &self,
        provider: &str,
        prompt: &str,
        permissions: AskScope<'_>,
    ) -> Result<Value> {
        let selected = client(provider)?;
        let mut view = crate::ask_status(prompt, Some(provider))?;
        let inventory = permissions.inventory;
        let scope = self.helper_scope(permissions)?;
        let permitted = scope
            .helper_specs()
            .into_iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();
        let fields = view.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("external".into(), json!(true));
        fields.insert("client_version".into(), json!(disclosure_version(selected)));
        fields.insert("offline".into(), json!(self.offline));
        fields.insert("inventory".into(), json!(inventory));
        fields.insert("permitted".into(), json!(permitted));
        fields.insert("recipient".into(), Value::Null);
        fields.insert("max_turns".into(), json!(brain::MAX_TURNS));
        fields.insert("review_each_turn".into(), json!(true));
        scope.verify_scope()?;
        Ok(view)
    }

    /// The trusted transport must independently enforce the reviewed target,
    /// version, digest, no redirects, no native tools and no automatic retries.
    /// It receives the exact bytes only after the terminal challenge succeeds.
    pub fn external_ask(
        &self,
        target: &ExternalTarget<'_>,
        permissions: AskScope<'_>,
        prompt: &str,
        mut review: impl FnMut(&Disclosure<'_>) -> Result<String>,
        mut exchange: impl FnMut(&ExternalTarget<'_>, &[u8]) -> Result<Vec<u8>>,
    ) -> Result<Value> {
        if self.offline {
            return Err(Fault::Offline);
        }
        let provider = target.provider()?;
        let inventory = permissions.inventory;
        let scope = self.helper_scope(permissions)?;
        let permitted = scope
            .helper_specs()
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>();
        let instruction = translate("ask-instruction").ok_or(Fault::Invalid)?;
        let mut turn = 0u8;
        let (reply, inspections) = brain::external_dialogue(&scope, prompt, |context| {
            scope.verify_scope()?;
            turn += 1;
            let payload = serde_json::to_vec(&json!({"instruction":instruction,"context":context,
                "model":target.model,"temperature":0,"schema":reply_schema()}))
            .map_err(|_| Fault::Invalid)?;
            if payload.len() > 65536 {
                return Err(Fault::Restricted);
            }
            let challenge = digest(&(
                Uuid::now_v7(),
                provider,
                target.version,
                target.executable_sha256,
                target.recipient,
                target.model,
                turn,
                records::digest(&payload),
            ))?;
            // Map observation names back to the static, host-approved tool
            // set. The review never displays generated names or results.
            let mut inspections = Vec::new();
            for observation in context
                .get("observations")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?
            {
                if let Some(action) = observation.get("action") {
                    let name = permitted
                        .iter()
                        .copied()
                        .find(|&name| action == name)
                        .ok_or(Fault::Restricted)?;
                    inspections.push(name);
                }
            }
            let disclosure = Disclosure {
                target,
                turn,
                bytes: payload.len(),
                permitted: &permitted,
                inspections: &inspections,
                challenge,
                expires_in: REVIEW_LIFETIME,
            };
            let start = Instant::now();
            let wall = SystemTime::now();
            if review(&disclosure)? != disclosure.challenge {
                return Err(Fault::Cancelled);
            }
            scope.verify_scope()?;
            current(start.elapsed(), wall.elapsed().ok())?;
            let response = exchange(target, &payload)?;
            scope.verify_scope()?;
            Ok(response)
        })?;
        scope.verify_scope()?;
        brain::finish_dialogue(
            json!({"external":true,"provider":provider,"recipient":target.recipient,"model":target.model,
            "inventory":inventory,"permitted":permitted,"qualified":false,"untrusted":true,
            "execution":true,"disclosed":true,"turns":turn}),
            inspections,
            reply,
        )
    }
}
