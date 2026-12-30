//! A typed, one-use decision to change one verified local model's residency.
//! No prompts, model paths or arbitrary service parameters cross the boundary.
use super::*;
use rlq_engine::provider::{Mode, tested_cli};
use rlq_source::local_chat;

#[test]
fn contradictory_residency_is_not_absence() -> Result<()> {
    let tag = "reliquary/0193a000-1111-7000-8000-1111ccdd1234:latest";
    let digest = "b".repeat(64);
    let state = |rows: Value| present(&json!({"models":rows}), tag, &digest, 512);
    let row = json!({"name":tag,"model":tag,"digest":digest,"context_length":512,"size":923});
    assert!(!state(json!([]))?);
    assert!(state(json!([row]))?);
    assert!(state(json!([row, row])).is_err());
    for (key, value) in [
        ("digest", json!("a".repeat(64))),
        ("model", json!("other")),
        ("name", json!("other")),
        ("remote_host", json!("untrusted")),
        ("context_length", json!(4096)),
        ("error", json!(true)),
    ] {
        let mut bad = row.clone();
        bad.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert(key.into(), value);
        assert!(state(json!([bad])).is_err());
    }
    assert!(state(json!([null])).is_err());
    assert!(state(json!([{"name":"alias","model":"alias","digest":digest,"context_length":512,"size":923}])).is_err());
    Ok(())
}

#[test]
fn exact_empty_acknowledgement_only() {
    let row = json!({"model":"example","done":true,"done_reason":"load","response":""});
    assert!(acknowledged(&row, "example", "load"));
    assert!(!acknowledged(&row, "example", "unload"));
    assert!(!acknowledged(&row, "wrong", "load"));
    for key in [
        "response",
        "thinking",
        "tool_calls",
        "error",
        "remote_model",
        "done",
    ] {
        let mut bad = row.clone();
        if let Some(obj) = bad.as_object_mut() {
            obj.insert(key.into(), json!("unexpected"));
        }
        assert!(!acknowledged(&bad, "example", "load"));
    }
}

// Absence is a positive observation. A malformed or conflicting record must
// never fall through to loading, or count as confirmation of an unload.
fn present(doc: &Value, tag: &str, digest: &str, context: u32) -> Result<bool> {
    if helper::remote(doc) || doc.get("error").is_some() {
        return Err(Fault::Restricted);
    }
    let rows = doc
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    let mut found = false;
    for row in rows {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)?;
        let hash = row
            .get("digest")
            .and_then(Value::as_str)
            .ok_or(Fault::Invalid)?;
        if name.is_empty()
            || row.get("model").and_then(Value::as_str) != Some(name)
            || row.get("error").is_some()
            || !crate::catalogue::hex(hash, 64)
        {
            return Err(Fault::Invalid);
        }
        if name == tag {
            found = true;
        } else if hash == digest
            || name.eq_ignore_ascii_case(tag.trim_end_matches(":latest"))
            || name.eq_ignore_ascii_case(tag)
        {
            return Err(Fault::Changed);
        }
    }
    if found {
        ollama::inventory::loaded(doc, tag, digest, context)?;
    }
    Ok(found)
}

fn acknowledged(doc: &Value, tag: &str, action: &str) -> bool {
    doc.get("model").and_then(Value::as_str) == Some(tag)
        && doc.get("done").and_then(Value::as_bool) == Some(true)
        && doc.get("done_reason").and_then(Value::as_str) == Some(action)
        && doc.get("response").and_then(Value::as_str) == Some("")
        && doc.get("created_at").is_none_or(Value::is_string)
        && doc.as_object().is_some_and(|obj| {
            obj.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "model" | "created_at" | "done" | "done_reason" | "response"
                )
            })
        })
}

impl DesktopLoaded {
    pub fn memory(
        mut self,
        cx: &Context,
        id: &str,
        drive: &str,
        model: &str,
        action: &str,
        confirmation: &str,
    ) -> Result<(Self, Value)> {
        let load = loading(action)?;
        if self.id != id
            || self.drive != drive
            || self.model != model
            || ollama::port() != 11434
            || confirmation != format!("{} {}", action.to_ascii_uppercase(), self.address())
        {
            return Err(Fault::Restricted);
        }
        let Target::Ollama { tag, manifest } = &self.target else {
            return Err(Fault::Restricted);
        };
        let import = tag
            .strip_prefix("reliquary/")
            .and_then(|s| s.strip_suffix(":latest"))
            .ok_or(Fault::Invalid)?;
        let key = records::id(import).map_err(|_| Fault::Invalid)?;
        let local = || -> Result<()> {
            self.verify(cx)?;
            self.root.require_local_write()?;
            self.verify_installation()?;
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
        };
        let changed = transition(key, tag, manifest, self.context, load, local)?;
        self.verify_installation()?;
        self.id = Uuid::now_v7().to_string();
        self.created = Instant::now();
        let report = json!({"id":id,"vault_id":drive,"model_id":model,"context":self.context,
            "loaded":load,"changed":changed,"history":false,"inquiry":{"id":self.id,"address":self.address()}});
        Ok((self, report))
    }
}

fn loading(action: &str) -> Result<bool> {
    match action {
        "load" => Ok(true),
        "unload" => Ok(false),
        _ => Err(Fault::Invalid),
    }
}

fn transition(
    key: Uuid,
    tag: &str,
    manifest: &str,
    context: u32,
    load: bool,
    local: impl Fn() -> Result<()>,
) -> Result<bool> {
    let action = if load { "load" } else { "unload" };
    let status = || -> Result<bool> {
        local()?;
        if tested_cli(Mode::Ollama) != Some("0.35.1") {
            return Err(Fault::Unsupported);
        }
        if ollama::native::service(key, true)?.as_deref() != Some(manifest) {
            return Err(Fault::Changed);
        }
        let bytes = local_chat::ollama_running().map_err(|_| Fault::Offline)?;
        let doc = records::parse(&bytes).map_err(|_| Fault::Invalid)?;
        let loaded = present(&doc, tag, manifest, context)?;
        local()?;
        Ok(loaded)
    };
    let changed = status()? != load;
    if changed {
        let context = if load {
            Some(std::num::NonZeroU32::new(context).ok_or(Fault::Invalid)?)
        } else {
            None
        };
        let bytes = local_chat::ollama_memory(key, context).map_err(|_| Fault::Offline)?;
        let doc = records::parse(&bytes).map_err(|_| Fault::Invalid)?;
        if !acknowledged(&doc, tag, action) {
            return Err(Fault::Changed);
        }
        // Expiring a runner may be asynchronous. Poll only the inventory,
        // never repeat the state-changing request.
        let mut actual = status()?;
        for delay in [100, 250, 500, 1000] {
            if load || !actual {
                break;
            }
            std::thread::sleep(Duration::from_millis(delay));
            actual = status()?;
        }
        if actual != load {
            return Err(Fault::Changed);
        }
    }

    Ok(changed)
}

impl Context {
    /// Hold the exact local comparison across a single terminal decision.
    /// Only the reviewed tag can cross loopback, after approval.
    pub fn ollama_memory(
        &self,
        model: &str,
        context: u64,
        (folder, item): (&Path, &str),
        action: &str,
        approve: impl FnOnce(&str, &str, &str) -> Result<()>,
    ) -> Result<Value> {
        let load = loading(action)?;
        if self.offline || disabled() {
            return Err(Fault::Offline);
        }
        if self.caller != "cli" || ollama::port() != 11434 || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        records::id(model).map_err(|_| Fault::Invalid)?;
        let key = records::id(
            item.strip_prefix("manifests/registry.ollama.ai/reliquary/")
                .and_then(|s| s.strip_suffix("/latest"))
                .ok_or(Fault::Invalid)?,
        )
        .map_err(|_| Fault::Invalid)?;
        let tag = format!("reliquary/{key}:latest");
        let installation =
            rlq_engine::provider::OllamaInstallation::capture().ok_or(Fault::Unsupported)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let pin_path = format!("{}-{model}.pin", vault.id);
        let read_pin = || -> Result<Stamp> {
            Ok(Stamp::read(
                &self.local(false)?.ok_or(Fault::Changed)?.read(&pin_path)?,
            )?)
        };
        let pin = read_pin()?;
        let folder = host_path(folder.to_owned())?;
        let root = Directory::absolute(&folder)?;
        let (report, input, weights) = self.observe_provider(
            model,
            Some(context),
            "ollama",
            false,
            Some((&folder, Some(root.identity()))),
            Some(item),
        )?;
        let provider = report.provider.ok_or(Fault::Unsupported)?;
        if report.run.model_id != model
            || provider.weight_match != Some(true)
            || provider.tested_cli_version.as_deref() != Some("0.35.1")
        {
            return Err(Fault::Unsupported);
        }
        let ctx = report.run.inputs.ok_or(Fault::Unsupported)?.context;
        if u64::from(ctx) != context {
            return Err(Fault::Changed);
        }
        let input = input.ok_or(Fault::Changed)?;
        let weights = weights.ok_or(Fault::Changed)?;
        let (doc, manifest) = ollama::inventory::document(&root, item)?;
        ollama::inventory::checked_config(&root, &doc)?;
        let created = Instant::now();
        let local = || -> Result<()> {
            if created.elapsed() >= Duration::from_secs(300) {
                return Err(Fault::Expired);
            }
            profile.verify(self, &binding)?;
            generation
                .verify_vault(&self.open()?, &self.vault)
                .map_err(|_| Fault::Changed)?;
            self.verify_input(&vault, &input)?;
            root.require_local_write()?;
            if read_pin()? != pin
                || Directory::absolute(&folder)?.identity() != root.identity()
                || !weights.checked_match(&root).map_err(|_| Fault::Changed)?
            {
                return Err(Fault::Changed);
            }
            generation.verify().map_err(|_| Fault::Changed)?;
            if !installation.unchanged() {
                return Err(Fault::Changed);
            }
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
        };
        local()?;
        approve(&tag, &manifest, "127.0.0.1:11434")?;
        // The provider adapters report transport failures as offline. If
        // the terminal cancelled during a request, preserve its exit status
        // even when the service may have already changed residency.
        let result = transition(key, &tag, &manifest, ctx, load, local);
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let changed = result?;
        Ok(json!({"model_id":model,"context":ctx,"loaded":load,"changed":changed,"history":false}))
    }
}
