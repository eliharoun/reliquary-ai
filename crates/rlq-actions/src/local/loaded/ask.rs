//! A single reviewed question for a verified loaded model. Do not export
//! tool inputs, preview plans or raw inspection results to the web view.
use super::*;
use crate::brain::{Provider, dialogue};
use crate::{Look, Reply, clean_field};

fn validate(prompt: &str, scope: &str, confirmation: &str, address: &str) -> Result<bool> {
    if prompt.trim().is_empty() || clean_field(prompt) != prompt {
        return Err(Fault::Invalid);
    }
    match scope {
        "question" if confirmation == format!("ASK {address}") => Ok(false),
        "models" if confirmation == format!("MODELS {address}") => Ok(true),
        "drives" if confirmation == format!("DRIVES {address}") => Ok(true),
        "inventory" if confirmation == format!("INVENTORY {address}") => Ok(true),
        _ => Err(Fault::Restricted),
    }
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "list_models"
            | "list_drives"
            | "check_fit"
            | "plan_check"
            | "plan_remove"
            | "plan_set"
            | "plan_shrink"
    )
}

#[test]
fn terminal_ask_requires_the_exact_question_and_disclosure_choice() {
    for (scope, phrase) in [
        ("question", "ASK"),
        ("models", "MODELS"),
        ("drives", "DRIVES"),
        ("inventory", "INVENTORY"),
    ] {
        for (address, other) in [
            ("127.0.0.1:11434", "127.0.0.1:1234"),
            ("127.0.0.1:1234", "127.0.0.1:11434"),
        ] {
            let confirmation = format!("{phrase} {address}");
            assert!(validate("Hello", scope, &confirmation, address).is_ok());
            assert!(validate("Hello", scope, &confirmation, other).is_err());
            for bad in [" ", "text\nINVENTORY 127.0.0.1:11434", "bad\u{202e}"] {
                assert!(validate(bad, scope, &confirmation, address).is_err());
            }
        }
    }
}

fn terminal_prompt(prompt: &str, scope: &str) -> Result<()> {
    if prompt.trim().is_empty()
        || clean_field(prompt) != prompt
        || !matches!(scope, "question" | "models" | "drives" | "inventory")
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

impl Context {
    /// A single terminal question, with no reusable ticket or transcript.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn ollama_ask(
        &self,
        model: &str,
        context: u64,
        (folder, item): (&Path, &str),
        prompt: &str,
        scope: &str,
        approve: impl FnOnce(&str, &str, &str) -> Result<String>,
    ) -> Result<Value> {
        terminal_prompt(prompt, scope)?;
        let review =
            self.terminal_provider_review(model, context, TerminalProvider::Ollama(folder, item))?;
        let Target::Ollama { tag, manifest } = &review.target else {
            return Err(Fault::Restricted);
        };
        review.before_approval(self)?;
        let confirmation = approve(tag, manifest, review.address())?;
        review.terminal_question(self, prompt, scope, &confirmation)
    }

    /// Match the private GGUF before disclosing anything to LM Studio.
    pub fn lmstudio_ask(
        &self,
        model: &str,
        context: u64,
        folder: &Path,
        prompt: &str,
        scope: &str,
        approve: impl FnOnce(&str, &str) -> Result<String>,
    ) -> Result<Value> {
        terminal_prompt(prompt, scope)?;
        let review =
            self.terminal_provider_review(model, context, TerminalProvider::LmStudio(folder))?;
        let Target::Lm { key, .. } = &review.target else {
            return Err(Fault::Restricted);
        };
        if !review.can_ask_lm() {
            return Err(Fault::Restricted);
        }
        review.before_approval(self)?;
        let confirmation = approve(key, review.address())?;
        review.terminal_question(self, prompt, scope, &confirmation)
    }
}

impl DesktopLoaded {
    fn before_approval(&self, cx: &Context) -> Result<()> {
        self.verify(cx)?;
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
    }

    fn terminal_question(
        self,
        cx: &Context,
        prompt: &str,
        scope: &str,
        confirmation: &str,
    ) -> Result<Value> {
        let result = self.question(
            cx,
            (&self.id, &self.drive, &self.model),
            prompt,
            scope,
            confirmation,
        );
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let report = result?;
        self.verify(cx)?;
        Ok(json!({"kind": report.get("kind").ok_or(Fault::Invalid)?,
                  "inspections": report.get("inspections").ok_or(Fault::Invalid)?,
                  "text": report.get("text").ok_or(Fault::Invalid)?}))
    }
}

impl DesktopLoaded {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn ask(
        mut self,
        cx: &Context,
        selection: (&str, &str, &str),
        prompt: &str,
        scope: &str,
        confirmation: &str,
    ) -> Result<(Self, Value)> {
        if !matches!(self.target, Target::Ollama { .. }) || ollama::port() != 11434 {
            return Err(Fault::Restricted);
        }
        let mut report = self.question(cx, selection, prompt, scope, confirmation)?;
        self.id = Uuid::now_v7().to_string();
        self.created = Instant::now();
        report.as_object_mut().ok_or(Fault::Invalid)?.insert(
            "inquiry".into(),
            json!({"id":self.id,"address":self.address()}),
        );
        Ok((self, report))
    }

    pub fn can_ask_lm(&self) -> bool {
        matches!(self.target, Target::Lm { .. })
            && !self.inventory_used
            && self.root.require_local_write().is_ok()
    }

    /// Consume the original local comparison. No LM Studio routing identity
    /// or authority survives the question, even on a successful exchange.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn ask_lm(
        self,
        cx: &Context,
        selection: (&str, &str, &str),
        prompt: &str,
        scope: &str,
        confirmation: &str,
    ) -> Result<Value> {
        if !self.can_ask_lm() {
            return Err(Fault::Restricted);
        }
        self.question(cx, selection, prompt, scope, confirmation)
    }

    fn question(
        &self,
        cx: &Context,
        selection: (&str, &str, &str),
        prompt: &str,
        scope: &str,
        confirmation: &str,
    ) -> Result<Value> {
        let (id, drive, model) = selection;
        if self.id != id || self.drive != drive || self.model != model {
            return Err(Fault::Restricted);
        }
        let inventory = validate(prompt, scope, confirmation, self.address())?;
        self.verify(cx)?;
        let look = match scope {
            "models" | "drives" => Look::listing(cx.home.clone(), cx.vault.clone(), scope)?,
            _ => Look::new(cx.home.clone(), cx.vault.clone(), inventory)?.bind_helper()?,
        };
        let permits = |name: &str| match scope {
            "models" => name == "list_models",
            "drives" => name == "list_drives",
            "inventory" => allowed(name),
            _ => false,
        };
        if look.helper_specs().iter().any(|spec| !permits(spec.name)) {
            return Err(Fault::Restricted);
        }
        let local = || -> Result<()> {
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
            self.verify(cx)?;
            self.root.require_local_write()?;
            look.verify_scope()?;
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
        };
        let loaded = || -> Result<(String, String)> {
            let Target::Lm {
                publisher,
                key,
                size,
            } = &self.target
            else {
                return Err(Fault::Restricted);
            };
            local()?;
            let raw = rlq_source::local_chat::exchange("http://127.0.0.1:1234/api/v1/models", None)
                .map_err(|_| Fault::Offline)?;
            let doc = records::parse(&raw).map_err(|_| Fault::Invalid)?;
            let identity = lmstudio::ask_identity(&doc, publisher, key, *size, self.context)?;
            local()?;
            Ok(identity)
        };
        // The first inventory read supplies the exact request model. Check it
        // again after the reply, and on both sides of every subsequent turn.
        let (provider, recipient, proof) = match &self.target {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Target::Ollama { tag, .. } => (Provider::Ollama, tag.clone(), None),
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            Target::Ollama { .. } => return Err(Fault::Restricted),
            Target::Lm { .. } => {
                let (instance, proof) = loaded()?;
                (Provider::LmStudio, instance, Some(proof))
            }
        };
        let check = || -> Result<()> {
            if let Some(expected) = &proof {
                let (instance, current) = loaded()?;
                if instance != recipient || current != *expected {
                    return Err(Fault::Changed);
                }
            } else {
                #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
                return Err(Fault::Restricted);
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                {
                    rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
                    self.verify_deadline()?;
                    self.verified_tag(cx)?;
                    self.verify_deadline()?;
                    look.verify_scope()?;
                    rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
                }
            }
            Ok(())
        };
        let mut first_lm = proof.is_some();
        let mut inspections = vec![];
        let answer = dialogue(
            &look,
            provider,
            &recipient,
            prompt,
            |mut request| {
                if first_lm {
                    first_lm = false;
                    local()?;
                } else {
                    check()?;
                }
                if matches!(provider, Provider::Ollama) {
                    request.ollama_context(self.context)?;
                }
                let raw = rlq_source::local_chat::exchange(request.endpoint, Some(&request.body))
                    .map_err(|_| Fault::Offline)?;
                check()?;
                Ok(raw)
            },
            &mut inspections,
        )?;
        let limited = answer.is_none();
        let (kind, text) = match answer {
            Some(Reply::Answer { answer }) => ("answer", answer),
            Some(Reply::Question { question }) => ("question", question),
            Some(Reply::Action { .. }) => return Err(Fault::Restricted),
            None => ("limit", String::new()),
        };
        let names = inspections
            .iter()
            .map(|entry| {
                entry
                    .get("action")
                    .and_then(Value::as_str)
                    .filter(|name| permits(name))
                    .ok_or(Fault::Restricted)
            })
            .collect::<Result<Vec<_>>>()?;
        self.verify(cx)?;
        self.root.require_local_write()?;
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let mut report = json!({"id":id,"vault_id":drive,"model_id":model,
            "context":self.context,"history":false,"scope":scope,"kind":kind,
            "text":text,"inspections":names});
        if limited {
            let (summary, _) = crate::brain::limit_guidance(&inspections)?;
            report
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("summary".into(), summary);
        }
        Ok(report)
    }
}

#[test]
fn lm_question_requires_its_own_recipient_and_scope() -> Result<()> {
    let address = "127.0.0.1:1234";
    let question = "ASK 127.0.0.1:1234";
    let inventory = "INVENTORY 127.0.0.1:1234";
    assert!(!validate("hello", "question", question, address)?);
    assert!(validate("hello", "inventory", inventory, address)?);
    for (scope, typed) in [
        ("question", inventory),
        ("inventory", question),
        ("question", "ASK 127.0.0.1:11434"),
        ("inventory", "INVENTORY 127.0.0.1:11434"),
        ("inventory", address),
    ] {
        assert_eq!(
            validate("hello", scope, typed, address),
            Err(Fault::Restricted)
        );
    }
    Ok(())
}

#[test]
fn lm_ask_binds_single_instance_context_and_selected_metadata() -> Result<()> {
    let row = |instance: &str, context: u32, variant: &str| {
        json!({
            "type":"llm", "publisher":"publisher", "key":"publisher/model",
            "format":"gguf", "size_bytes":42, "variants":[variant], "selected_variant":variant,
            "loaded_instances":[{"id":instance,"config":{"context_length":context}}]
        })
    };
    let identify = |rows| {
        lmstudio::ask_identity(
            &json!({"models":rows}),
            "publisher",
            "publisher/model",
            42,
            512,
        )
    };
    let original = row("instance-1", 512, "one");
    let selected = identify(vec![original.clone()])?;
    assert_eq!(selected.0, "instance-1");
    assert_ne!(selected, identify(vec![row("instance-2", 512, "one")])?);
    assert_ne!(selected, identify(vec![row("instance-1", 512, "two")])?);
    assert!(identify(vec![row("instance-1", 1024, "one")]).is_err());
    assert!(identify(vec![original.clone(), original.clone()]).is_err());
    let alias = json!({"key":"instance-1","loaded_instances":[]});
    assert!(identify(vec![original.clone(), alias]).is_err());
    let mut remote = original;
    remote
        .as_object_mut()
        .ok_or(Fault::Invalid)?
        .insert("extra".into(), json!([{"remoteHost":"example"}]));
    assert!(identify(vec![remote]).is_err());
    let request = Provider::LmStudio.request(&selected.0, &json!({}))?;
    assert_eq!(
        request.endpoint,
        "http://127.0.0.1:1234/v1/chat/completions"
    );
    assert_eq!(request.body.get("model"), Some(&json!("instance-1")));
    assert!(request.body.get("options").is_none() && request.body.get("format").is_none());
    Ok(())
}

#[test]
fn question_and_inventory_are_separate_decisions() {
    let validate =
        |prompt: &str, scope: &str, typed: &str| validate(prompt, scope, typed, "127.0.0.1:11434");
    let question = "ASK 127.0.0.1:11434";
    let inventory = "INVENTORY 127.0.0.1:11434";
    assert!(matches!(validate("hello", "question", question), Ok(false)));
    assert!(matches!(
        validate(&"💡".repeat(2000), "inventory", inventory),
        Ok(true)
    ));
    assert!(validate("hello", "inventory", question).is_err());
    assert!(validate("hello", "question", inventory).is_err());
    for input in [" ", "a\u{202e}b", "a\nb", &"💡".repeat(2001)] {
        assert!(validate(input, "question", question).is_err());
    }
    for name in [
        "get_job",
        "get_log",
        "plan_add",
        "plan_copy",
        "plan_save",
        "apply_plan",
    ] {
        assert!(!allowed(name));
    }
}

#[test]
fn listing_confirmation_cannot_cross_scopes_or_providers() {
    for address in ["127.0.0.1:11434", "127.0.0.1:1234"] {
        for scope in ["models", "drives"] {
            let phrase = format!("{} {address}", scope.to_ascii_uppercase());
            for candidate in ["models", "drives", "question", "inventory"] {
                assert_eq!(
                    validate("hello", candidate, &phrase, address).is_ok(),
                    candidate == scope
                );
            }
            assert!(validate("hello", scope, &format!("INVENTORY {address}"), address).is_err());
            assert!(validate("hello", scope, &phrase, "other").is_err());
        }
    }
}
