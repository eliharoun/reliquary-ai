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
    /// An offline explanation only. The local scope never leaves this call
    /// and no prompt, client process or permission token is involved.
    pub fn desktop_disclosure(&self, provider: &str, inventory: bool) -> Result<Value> {
        const INVENTORY: &[&str] = &[
            "list_models",
            "list_drives",
            "check_fit",
            "plan_check",
            "plan_remove",
            "plan_set",
            "plan_shrink",
        ];
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let selected = client(provider)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let drive = ConnectedVault::inspect(&self.raw_catalogue()?, &vault.id.to_string())?;
        let scope = Look::new(self.home.clone(), self.vault.clone(), inventory)?.bind_helper()?;
        let permitted = scope
            .helper_specs()
            .into_iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();
        let expected = if inventory { INVENTORY } else { &[] };
        if permitted.as_slice() != expected {
            return Err(Fault::Restricted);
        }
        let mut view = self.disclosure_preview(
            crate::ask::provider_status(provider)?,
            selected,
            inventory,
            &permitted,
        )?;
        if drive.confirm(&self.home)? != self.vault {
            return Err(Fault::Changed);
        }
        generation.verify().map_err(|_| Fault::Changed)?;
        profile.verify(self, &binding)?;
        scope.verify_scope()?;
        view.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("vault_id".into(), json!(drive.id));
        Ok(view)
    }

    pub fn external_preview(
        &self,
        provider: &str,
        prompt: &str,
        permissions: AskScope<'_>,
    ) -> Result<Value> {
        let selected = client(provider)?;
        let view = crate::ask_status(prompt, Some(provider))?;
        let inventory = permissions.inventory;
        let scope = self.helper_scope(permissions)?;
        let permitted = scope
            .helper_specs()
            .into_iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();
        let view = self.disclosure_preview(view, selected, inventory, &permitted)?;
        scope.verify_scope()?;
        Ok(view)
    }

    fn disclosure_preview(
        &self,
        mut view: Value,
        selected: Client,
        inventory: bool,
        permitted: &[&str],
    ) -> Result<Value> {
        let fields = view.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("external".into(), json!(true));
        fields.insert("client_version".into(), json!(disclosure_version(selected)));
        fields.insert("offline".into(), json!(self.offline));
        fields.insert("inventory".into(), json!(inventory));
        fields.insert("permitted".into(), json!(permitted));
        fields.insert("recipient".into(), Value::Null);
        fields.insert("max_turns".into(), json!(brain::MAX_TURNS));
        fields.insert("review_each_turn".into(), json!(true));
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
        let mut turn = 0u8;
        let (reply, inspections) = brain::external_dialogue(&scope, prompt, |context| {
            scope.verify_scope()?;
            turn += 1;
            let mut schema = reply_schema();
            // The scope is an upper bound. Display only this turn's tools,
            // using static names even when a prior listing changed eligibility.
            let mut offered = Vec::new();
            for tool in context
                .get("permitted")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?
            {
                let action = tool.get("action").ok_or(Fault::Invalid)?;
                let name = permitted
                    .iter()
                    .copied()
                    .find(|&name| action == name)
                    .ok_or(Fault::Restricted)?;
                if offered.contains(&name) {
                    return Err(Fault::Restricted);
                }
                offered.push(name);
            }
            let instruction = if offered.is_empty() {
                brain::remove_actions(&mut schema)?;
                if brain::prose_retry(context) {
                    "ask-instruction-clarify"
                } else {
                    "ask-instruction-no-tools"
                }
            } else {
                "ask-instruction"
            };
            let instruction = translate(instruction).ok_or(Fault::Invalid)?;
            let payload = serde_json::to_vec(&json!({"instruction":instruction,"context":context,
                "model":target.model,"temperature":0,"schema":schema}))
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
                permitted: &offered,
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

#[test]
fn desktop_disclosure_matches_only_basic_offline_cli_previews() -> Result<()> {
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    Directory::absolute(&temp)?.mkdir(&name)?;
    let root = temp.join(name);
    let home = root.join("private");
    let vault = root.join("vault");
    let desktop = || Context::desktop(home.clone(), vault.clone());
    let cli = Context::new(home.clone(), vault.clone(), true)?;
    assert_eq!(
        cli.desktop_disclosure("codex", false),
        Err(Fault::Restricted)
    );
    let mut online = desktop()?;
    online.offline = false;
    assert_eq!(
        online.desktop_disclosure("claude", true),
        Err(Fault::Restricted)
    );
    let cx = desktop()?;
    for invalid in [
        "claude-code",
        "ollama",
        "lmstudio",
        "vault",
        "/bin/sh",
        "codex ",
    ] {
        assert_eq!(cx.desktop_disclosure(invalid, true), Err(Fault::Invalid));
    }
    assert!(!home.exists() && !vault.exists());
    let create = DesktopReview::prepare(
        desktop()?,
        Input::Create {
            name: "Private".into(),
        },
    )?;
    let hash = create.plan().plan_hash.clone();
    let id = create.approve(&hash, |_| {})?.vault_id;
    let local = Directory::absolute(&home)?;
    let before = local.entries()?;
    let stamp = rlq_vault::fsx::Stamp::read(&local.read("drives.json")?)?;
    let generation = cx.open()?.generation(&vault)?;
    for provider in ["codex", "claude"] {
        for inventory in [false, true] {
            let permissions = || AskScope {
                inventory,
                log: false,
                job: None,
                cached_save: None,
                destination: None,
                source: None,
            };
            assert!(matches!(
                cx.helper_scope(permissions()),
                Err(Fault::Restricted)
            ));
            assert_eq!(
                cx.external_preview(provider, "private question", permissions()),
                Err(Fault::Restricted)
            );
            let mut expected = cli.external_preview(provider, "private question", permissions())?;
            expected
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("vault_id".into(), json!(id));
            let view = cx.desktop_disclosure(provider, inventory)?;
            assert_eq!(view, expected);
            assert_eq!(
                view.get("permitted")
                    .and_then(Value::as_array)
                    .map(Vec::len),
                Some(if inventory { 7 } else { 0 })
            );
            assert_eq!(view.get("recipient"), Some(&Value::Null));
            for field in ["execution", "disclosed", "qualified"] {
                assert_eq!(view.get(field), Some(&Value::Bool(false)));
            }
            let text = view.to_string();
            assert!(
                !text.contains("private question")
                    && !text.contains(root.to_str().ok_or(Fault::Invalid)?)
            );
        }
    }
    assert_eq!(local.entries()?, before);
    assert_eq!(
        rlq_vault::fsx::Stamp::read(&local.read("drives.json")?)?,
        stamp
    );
    generation.verify()?;
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
