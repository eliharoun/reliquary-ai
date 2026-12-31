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
fn observed_context_is_only_for_an_exact_unique_resident() -> Result<()> {
    let tag = "reliquary/0193a000-1111-7000-8000-1111ccdd1234:latest";
    let digest = "b".repeat(64);
    let observe = |rows: Value| observed_context(&json!({"models":rows}), tag, &digest);
    let row = json!({"name":tag,"model":tag,"digest":digest,"context_length":4096,"size":923});
    let other = json!({"name":"other","model":"other","digest":"c".repeat(64)});
    assert_eq!(observe(json!([]))?, None);
    assert_eq!(observe(json!([other]))?, None);
    assert_eq!(observe(json!([other, row]))?, Some(4096));
    let doc = json!({"models":[row]});
    assert!(present(&doc, tag, &digest, 4096)?);
    assert!(matches!(
        present(&doc, tag, &digest, 512),
        Err(Fault::Changed)
    ));
    assert!(observe(json!([row, row])).is_err());
    assert!(observe(json!([row, null])).is_err());
    assert!(observe(json!([row,{"name":"alias","model":"alias","digest":digest}])).is_err());
    for name in [
        tag.trim_end_matches(":latest").to_owned(),
        tag.to_uppercase(),
    ] {
        assert!(observe(json!([{"name":name,"model":name,"digest":"c".repeat(64)}])).is_err());
    }
    for value in [
        json!(0),
        json!(-1),
        json!(4294967296_u64),
        json!("4096"),
        Value::Null,
    ] {
        let mut bad = row.clone();
        bad.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("context_length".into(), value);
        assert!(observe(json!([bad])).is_err());
    }
    let mut bad = row;
    bad.as_object_mut()
        .ok_or(Fault::Invalid)?
        .remove("context_length");
    assert!(observe(json!([bad])).is_err());
    assert!(
        observe(json!([{"name":tag,"model":tag,"digest":digest,"context_length":512,"size":0}]))
            .is_err()
    );
    assert!(observed_context(&json!({"models":[],"remote_host":"remote"}), tag, &digest).is_err());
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
pub(super) fn present(doc: &Value, tag: &str, digest: &str, context: u32) -> Result<bool> {
    match observed_context(doc, tag, digest)? {
        None => Ok(false),
        Some(actual) if actual == context => Ok(true),
        Some(_) => Err(Fault::Changed),
    }
}

pub(super) fn observed_context(doc: &Value, tag: &str, digest: &str) -> Result<Option<u32>> {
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
    if !found {
        return Ok(None);
    }
    // The scan above binds both names and rules out aliases. The shared
    // selection check also rejects duplicate matches and validates size.
    let (manifest, context) = helper::loaded_selection("ollama", tag, doc)?;
    if manifest != digest {
        return Err(Fault::Changed);
    }
    Ok(Some(context.ok_or(Fault::Changed)?.get()))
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

// Once the request may have reached Ollama, a lost owner cannot establish
// the resulting residency. Never return a success ticket or retry the POST.
fn owned_memory<T>(
    live: impl Fn() -> bool + 'static,
    work: impl FnOnce(&dyn Fn() -> Result<()>) -> Result<T>,
) -> Result<T> {
    let attempted = std::cell::Cell::new(false);
    let before_post = || {
        local_chat::poll().map_err(|_| Fault::Cancelled)?;
        if attempted.replace(true) {
            return Err(Fault::Restricted);
        }
        Ok(())
    };
    local_chat::while_owned(live, || work(&before_post)).map_err(|error| match error {
        rlq_source::Error::Cancelled if attempted.get() => Fault::Storage,
        rlq_source::Error::Cancelled => Fault::Cancelled,
        _ => Fault::Restricted,
    })?
}

#[test]
fn owner_loss_before_or_after_a_memory_request() {
    use std::{cell::Cell, rc::Rc};
    for dispatched in [false, true] {
        let live = Rc::new(Cell::new(true));
        let owner = live.clone();
        let mut requests = 0;
        let result = owned_memory(
            move || owner.get(),
            |before_post| {
                if dispatched {
                    before_post()?;
                    requests += 1;
                    assert_eq!(before_post(), Err(Fault::Restricted));
                }
                live.set(false);
                assert_eq!(before_post(), Err(Fault::Cancelled));
                Ok("late receipt")
            },
        );
        assert_eq!(requests, i32::from(dispatched));
        assert_eq!(
            result,
            Err(if dispatched {
                Fault::Storage
            } else {
                Fault::Cancelled
            })
        );
    }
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
            || (self.load_only() && !load)
            || self.drive != drive
            || self.model != model
            || ollama::port() != 11434
            || confirmation != format!("{} {}", action.to_ascii_uppercase(), self.address())
        {
            return Err(Fault::Restricted);
        }
        // Only the typed load decision can consume an absence review.
        // The usual local checks and service preflight still run below.
        if self.load_only() {
            self.origin = ReviewOrigin::Gallery;
        }
        let owner =
            rlq_engine::supervision::GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        owned_memory(
            move || owner.live(),
            |before_post| self.reviewed_memory(cx, load, before_post),
        )
    }

    fn reviewed_memory(
        mut self,
        cx: &Context,
        load: bool,
        before_post: &dyn Fn() -> Result<()>,
    ) -> Result<(Self, Value)> {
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
            local_chat::poll().map_err(|_| Fault::Cancelled)
        };
        let changed =
            transition_checked(key, tag, manifest, self.context, load, local, before_post)?;
        self.verify_installation()?;
        let id = std::mem::replace(&mut self.id, Uuid::now_v7().to_string());
        self.created = Instant::now();
        let report = json!({"id":id,"vault_id":self.drive,"model_id":self.model,"context":self.context,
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
    transition_checked(key, tag, manifest, context, load, local, || Ok(()))
}

fn transition_checked(
    key: Uuid,
    tag: &str,
    manifest: &str,
    context: u32,
    load: bool,
    local: impl Fn() -> Result<()>,
    before_post: impl FnOnce() -> Result<()>,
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
        before_post()?;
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
        let review =
            self.terminal_provider_review(model, context, TerminalProvider::Ollama(folder, item))?;
        let key = import_key(item)?;
        let Target::Ollama { tag, manifest } = &review.target else {
            return Err(Fault::Restricted);
        };
        let ctx = review.context;
        let local = || -> Result<()> {
            review.verify(self)?;
            review.verify_installation()?;
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
        };
        local()?;
        approve(tag, manifest, review.address())?;
        // The provider adapters report transport failures as offline. If
        // the terminal cancelled during a request, preserve its exit status
        // even when the service may have already changed residency.
        let result = transition(key, tag, manifest, ctx, load, local);
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let changed = result?;
        Ok(json!({"model_id":model,"context":ctx,"loaded":load,"changed":changed,"history":false}))
    }
}
