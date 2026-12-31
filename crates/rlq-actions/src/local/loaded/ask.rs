//! A single reviewed question for a verified loaded model. Do not export
//! tool inputs, preview plans or raw inspection results to the web view.
use super::*;
use crate::brain::{Provider, dialogue};
use crate::{Look, Reply, clean_field};
mod estimate;

fn validate(prompt: &str, scope: &str, confirmation: &str, address: &str) -> Result<bool> {
    if prompt.trim().is_empty() || clean_field(prompt) != prompt {
        return Err(Fault::Invalid);
    }
    match scope {
        "question" if confirmation == format!("ASK {address}") => Ok(false),
        "models" if confirmation == format!("MODELS {address}") => Ok(true),
        "drives" if confirmation == format!("DRIVES {address}") => Ok(true),
        "inventory" if confirmation == format!("INVENTORY {address}") => Ok(true),
        _ if estimate::selected(scope).is_some()
            && confirmation == format!("ESTIMATE {address}") =>
        {
            Ok(true)
        }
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

fn permits(scope: &str, name: &str) -> bool {
    match scope {
        "models" => name == "list_models",
        "drives" => name == "list_drives",
        "inventory" => allowed(name),
        _ if estimate::selected(scope).is_some() => name == "plan_save",
        _ => false,
    }
}

fn question_look(cx: &Context, scope: &str) -> Result<Look> {
    let look = match scope {
        "models" | "drives" => Look::listing(cx.home.clone(), cx.vault.clone(), scope)?,
        "inventory" | "question" => {
            Look::new(cx.home.clone(), cx.vault.clone(), scope == "inventory")?.bind_helper()?
        }
        _ if cx.offline_desktop() => {
            let plan = estimate::selected(scope).ok_or(Fault::Restricted)?;
            Look::cached_only(cx.home.clone(), cx.vault.clone(), plan)?
        }
        _ => return Err(Fault::Restricted),
    };
    if look
        .helper_specs()
        .iter()
        .any(|spec| !permits(scope, spec.name))
    {
        return Err(Fault::Restricted);
    }
    Ok(look)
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

// Preserve the exact scope across the human decision. A fresh scope after
// consent could silently follow a changed vault or profile.
fn review_offers(
    cx: &Context,
    prompt: &str,
    scope: &str,
    approve: impl FnOnce(&[String]) -> Result<String>,
) -> Result<(Look, String)> {
    let look = question_look(cx, scope)?;
    let actions = crate::brain::first_actions(&look, prompt)?;
    look.verify_scope()?;
    let confirmation = approve(&actions)?;
    look.verify_scope()?;
    Ok((look, confirmation))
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
        approve: impl FnOnce(&str, &str, &str, &[String]) -> Result<String>,
    ) -> Result<Value> {
        terminal_prompt(prompt, scope)?;
        let review =
            self.terminal_provider_review(model, context, TerminalProvider::Ollama(folder, item))?;
        let Target::Ollama { tag, manifest } = &review.target else {
            return Err(Fault::Restricted);
        };
        review.before_approval(self)?;
        let (look, confirmation) = review_offers(self, prompt, scope, |actions| {
            approve(tag, manifest, review.address(), actions)
        })?;
        review.terminal_question(self, prompt, scope, &confirmation, look)
    }

    /// Match the private GGUF before disclosing anything to LM Studio.
    pub fn lmstudio_ask(
        &self,
        model: &str,
        context: u64,
        folder: &Path,
        prompt: &str,
        scope: &str,
        approve: impl FnOnce(&str, &str, &[String]) -> Result<String>,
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
        let (look, confirmation) = review_offers(self, prompt, scope, |actions| {
            approve(key, review.address(), actions)
        })?;
        review.terminal_question(self, prompt, scope, &confirmation, look)
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn owned_ask<T>(
    live: impl Fn() -> bool + 'static,
    question: impl FnOnce() -> Result<T>,
) -> Result<T> {
    rlq_source::local_chat::while_owned(live, question).map_err(|error| match error {
        rlq_source::Error::Cancelled => Fault::Cancelled,
        _ => Fault::Restricted,
    })?
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn gallery_ask<T>(question: impl FnOnce() -> Result<T>) -> Result<T> {
    let owner = rlq_engine::supervision::GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
    owned_ask(move || owner.live(), question)
}

fn check_provider_turn(verify: impl FnOnce() -> Result<()>) -> Result<()> {
    // Local revalidation can outlast the last inventory GET. Recheck the
    // owner before returning any proposed inspection to the dialogue.
    rlq_source::local_chat::poll().map_err(|_| Fault::Cancelled)?;
    verify()?;
    rlq_source::local_chat::poll().map_err(|_| Fault::Cancelled)
}

impl DesktopLoaded {
    /// Describe the initial offer only. No service lookup, inspection,
    /// renewed inquiry, or authorization can result from this preview.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn ask_preview(
        &self,
        cx: &Context,
        selection: (&str, &str, &str),
        engine: &str,
        prompt: &str,
        scope: &str,
    ) -> Result<Value> {
        let (id, drive, model) = selection;
        if estimate::selected(scope).is_some() {
            if prompt.trim().is_empty() || clean_field(prompt) != prompt {
                return Err(Fault::Invalid);
            }
        } else {
            terminal_prompt(prompt, scope)?;
        }
        self.verify_preview(cx, selection, engine)?;
        let look = question_look(cx, scope)?;
        let actions = crate::brain::first_actions(&look, prompt)?;
        self.verify_preview(cx, selection, engine)?;
        estimate::verify(cx, id, scope, &look)?;
        self.verify_deadline()?;
        Ok(
            json!({"id":id,"drive":drive,"model":model,"engine":engine,"scope":scope,"actions":actions}),
        )
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn verify_preview(
        &self,
        cx: &Context,
        selection: (&str, &str, &str),
        engine: &str,
    ) -> Result<()> {
        let (id, drive, model) = selection;
        if !matches!(self.origin, ReviewOrigin::Gallery)
            || self.id != id
            || self.drive != drive
            || self.model != model
        {
            return Err(Fault::Restricted);
        }

        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        self.verify(cx)?;
        self.root.require_local_write()?;
        match (&self.target, engine) {
            (Target::Lm { .. }, "lmstudio") if self.can_ask_lm() => (),
            (Target::Ollama { .. }, "ollama") if ollama::port() == 11434 => {
                self.verify_installation()?
            }
            _ => return Err(Fault::Restricted),
        }
        self.verify_deadline()?;
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
    }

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
        look: Look,
    ) -> Result<Value> {
        let result = self.question(
            cx,
            (&self.id, &self.drive, &self.model),
            prompt,
            scope,
            confirmation,
            Some(look),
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
        // Cover the full dialogue, including service checks, any
        // correction and the handoff of the next single-use inquiry.
        gallery_ask(|| {
            let mut report = self.question(cx, selection, prompt, scope, confirmation, None)?;
            self.id = Uuid::now_v7().to_string();
            self.created = Instant::now();
            report.as_object_mut().ok_or(Fault::Invalid)?.insert(
                "inquiry".into(),
                json!({"id":self.id,"address":self.address()}),
            );
            Ok((self, report))
        })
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
        gallery_ask(|| self.question(cx, selection, prompt, scope, confirmation, None))
    }

    fn question(
        &self,
        cx: &Context,
        selection: (&str, &str, &str),
        prompt: &str,
        scope: &str,
        confirmation: &str,
        reviewed: Option<Look>,
    ) -> Result<Value> {
        let (id, drive, model) = selection;
        if self.id != id || self.drive != drive || self.model != model {
            return Err(Fault::Restricted);
        }
        validate(prompt, scope, confirmation, self.address())?;
        self.verify(cx)?;
        rlq_source::local_chat::poll().map_err(|_| Fault::Cancelled)?;
        let look = match (&self.origin, reviewed) {
            (ReviewOrigin::Terminal(_), Some(look)) => look,
            (ReviewOrigin::Gallery, None) => question_look(cx, scope)?,
            _ => return Err(Fault::Restricted),
        };
        estimate::verify(cx, id, scope, &look)?;
        let local = || {
            check_provider_turn(|| {
                self.verify(cx)?;
                self.root.require_local_write()?;
                estimate::verify(cx, id, scope, &look)
            })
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
                check_provider_turn(|| {
                    self.verify_deadline()?;
                    if estimate::selected(scope).is_some() {
                        estimate::verify(cx, id, scope, &look)?;
                    }
                    self.verified_tag(cx)?;
                    self.verify_deadline()?;
                    estimate::verify(cx, id, scope, &look)
                })?;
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
                    .filter(|name| permits(scope, name))
                    .ok_or(Fault::Restricted)
            })
            .collect::<Result<Vec<_>>>()?;
        self.verify(cx)?;
        self.root.require_local_write()?;
        rlq_source::local_chat::poll().map_err(|_| Fault::Cancelled)?;
        estimate::verify(cx, id, scope, &look)?;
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

#[cfg(test)]
fn question_fixture() -> Result<(std::path::PathBuf, Context)> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-question-{}", Uuid::now_v7());
    Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(name);
    let cx = Context::new(path.join("home"), path.join("vault"), true)?;
    let create = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&create.input, &create, Approval::script(&create), |_| {})?;
    Ok((path, cx))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn owner_loss_during_local_ask_recheck_stops_before_inspection() {
    use std::{cell::Cell, rc::Rc};
    let live = Rc::new(Cell::new(true));
    let owner = live.clone();
    let mut verified = 0;
    let mut inspected = false;
    let result = owned_ask(
        move || owner.get(),
        || {
            let mut verify = || {
                verified += 1;
                live.set(false);
                Ok(())
            };
            if check_provider_turn(&mut verify).is_ok() {
                inspected = true;
            }
            assert_eq!(check_provider_turn(verify), Err(Fault::Cancelled));
            Ok(())
        },
    );
    assert_eq!(result, Err(Fault::Cancelled));
    assert_eq!(verified, 1);
    assert!(!inspected);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ollama_ask_after_owner_loss_never_retries_or_returns_an_inquiry() -> Result<()> {
    use std::{cell::Cell, rc::Rc};
    let (path, cx) = question_fixture()?;
    let look = question_look(&cx, "question")?;
    let live = Rc::new(Cell::new(true));
    let guard = || {
        let owner = live.clone();
        move || owner.get()
    };
    let mut calls = 0;
    let mut inspections = Vec::new();
    let result = owned_ask(guard(), || {
        dialogue(
            &look,
            Provider::Ollama,
            "reliquary/01930fff-aaa0-7000-8000-000000000001:latest",
            "Hello",
            |_| {
                calls += 1;
                live.set(false);
                // Cancellation in a provider exchange may surface as an
                // unavailable service. It must not consume a correction.
                Err(Fault::Offline)
            },
            &mut inspections,
        )
    });
    assert!(matches!(result, Err(Fault::Cancelled)));
    assert_eq!(calls, 1);
    assert!(inspections.is_empty());
    assert_eq!(
        owned_ask(guard(), || {
            calls += 1;
            Ok(())
        }),
        Err(Fault::Cancelled)
    );
    assert_eq!(calls, 1);
    live.set(true);
    let late = owned_ask(guard(), || {
        live.set(false);
        Ok(json!({"inquiry": {"id": Uuid::now_v7().to_string()}}))
    });
    assert_eq!(late, Err(Fault::Cancelled));
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}

#[test]
fn ask_preview_matches_the_initial_offer_without_calling_tools() -> Result<()> {
    let (path, cx) = question_fixture()?;
    let generation = cx.open()?.generation(&cx.vault)?;
    assert!(question_look(&cx, "everything").is_err());
    for (scope, prompt, expected) in [
        ("question", "List models", vec![]),
        ("models", "Hello", vec!["list_models"]),
        ("drives", "Hello", vec!["list_drives"]),
        ("inventory", "Hello", vec![]),
        ("inventory", "How much space is free?", vec!["list_drives"]),
        ("inventory", "List models", vec!["list_models"]),
        (
            "inventory",
            "Plan a set for 40 GB",
            vec!["list_models", "list_drives", "plan_set"],
        ),
        (
            "inventory",
            "Check 01930fff-aaa0-7000-8000-000000000001",
            vec![
                "list_models",
                "list_drives",
                "check_fit",
                "plan_check",
                "plan_remove",
                "plan_shrink",
            ],
        ),
    ] {
        let (look, confirmation) = review_offers(&cx, prompt, scope, |actions| {
            assert_eq!(actions, expected);
            Ok("typed".into())
        })?;
        assert_eq!(confirmation, "typed");
        let offered = crate::brain::first_actions(&look, prompt)?;
        assert_eq!(offered, expected);
        let (reply, seen) = crate::brain::external_dialogue(&look, prompt, |context, _| {
            let tools = context
                .get("permitted")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            let names = tools
                .iter()
                .filter_map(|t| t.get("action").and_then(Value::as_str))
                .collect::<Vec<_>>();
            assert_eq!(names, offered);
            Ok(br#"{"answer":"done"}"#.to_vec())
        })?;
        assert!(reply.is_some() && seen.is_empty());
    }
    generation.verify()?;
    let held = path.join("detached");
    let stale = review_offers(&cx, "List models", "models", |actions| {
        assert_eq!(actions, ["list_models"]);
        std::fs::rename(&cx.vault, &held).map_err(|_| Fault::Storage)?;
        Ok("MODELS 127.0.0.1:1234".into())
    });
    assert!(held.exists() && stale.is_err());
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}
