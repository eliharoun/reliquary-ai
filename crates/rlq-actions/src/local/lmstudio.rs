//! A loaded-instance report is advisory. It conveys no execution authority.
use super::*;
use rlq_vault::fsx::Stamp;
use serde_json::Value;

const ADDRESS: &str = "127.0.0.1:1234";

pub(super) fn component(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| {
            s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && !s.contains("..")
                && !s.to_ascii_lowercase().contains("cloud")
        })
        .ok_or(Fault::Invalid)
}

fn checked_context(
    requested: u32,
    observed: u32,
    verify: impl FnOnce() -> Result<()>,
    hint: impl FnOnce(u32),
) -> Result<()> {
    verify()?;
    if observed != requested {
        hint(observed);
        return Err(Fault::Unsupported);
    }
    Ok(())
}

/// Advisory only. Never return the service's routing identity to the gallery.
pub(super) fn observed_context(doc: &Value, publisher: &str, key: &str, size: u64) -> Result<u32> {
    observed_instance(doc, publisher, key, size).map(|(_, _, context)| context)
}

fn observed_instance<'a>(
    doc: &'a Value,
    publisher: &str,
    key: &str,
    size: u64,
) -> Result<(&'a str, &'a Value, u32)> {
    let mut rows = doc
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
        .iter()
        .filter(|row| row.get("key").and_then(Value::as_str) == Some(key));
    let row = rows.next().ok_or(Fault::Unsupported)?;
    let single_variant = match (row.get("variants"), row.get("selected_variant")) {
        (None, None) => true,
        (Some(Value::Array(variants)), Some(Value::String(selected))) => {
            matches!(variants.as_slice(), [Value::String(one)] if !one.is_empty() && one == selected)
        }
        _ => false,
    };
    if rows.next().is_some()
        || !single_variant
        || row.get("publisher").and_then(Value::as_str) != Some(publisher)
        || row.get("format").and_then(Value::as_str) != Some("gguf")
        || row.get("size_bytes").and_then(Value::as_u64) != Some(size)
    {
        return Err(Fault::Unsupported);
    }
    let [instance] = row
        .get("loaded_instances")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
        .as_slice()
    else {
        return Err(Fault::Unsupported);
    };
    let id = instance
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(Fault::Invalid)?;
    if helper::loaded("lmstudio", id, doc)? != key {
        return Err(Fault::Unsupported);
    }
    let context = instance
        .pointer("/config/context_length")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or(Fault::Unsupported)?;
    Ok((id, row, context))
}

/// Ephemeral routing identity for a single, explicitly disclosed question.
/// Neither the identifier nor the service's metadata goes to the renderer.
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
pub(super) fn ask_identity(
    doc: &Value,
    publisher: &str,
    key: &str,
    size: u64,
    context: u32,
) -> Result<(String, String)> {
    let (id, row, observed) = observed_instance(doc, publisher, key, size)?;
    if observed != context {
        return Err(Fault::Unsupported);
    }
    Ok((id.to_owned(), digest(row)?))
}

impl Context {
    /// Only GET the model inventory. A loopback service can use LM Link and
    /// does not attest a digest of the loaded file. Never forward a prompt.
    pub fn lmstudio_loaded_review(
        &self,
        selector: &str,
        context: Option<u64>,
        folder: &Path,
        approve: impl FnOnce(&str, &str) -> Result<()>,
    ) -> Result<ProviderReview> {
        self.lmstudio_loaded_review_with_hint(selector, context, folder, approve, |_| {})
    }

    /// A different verified context is a hint for a new review only. Never
    /// offer it if local evidence changed while waiting for the service.
    pub fn lmstudio_loaded_review_with_hint(
        &self,
        selector: &str,
        context: Option<u64>,
        folder: &Path,
        approve: impl FnOnce(&str, &str) -> Result<()>,
        hint: impl FnOnce(u32),
    ) -> Result<ProviderReview> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        if self.offline {
            return Err(Fault::Offline);
        }
        let path = host_path(folder.to_owned())?;
        separate(&path, &self.home)?;
        separate(&path, &self.vault)?;
        let publisher = component(path.parent().ok_or(Fault::Invalid)?)?;
        let key = format!("{publisher}/{}", component(&path)?);
        let root = Directory::absolute(&path)?;
        let entries = root.entries()?;
        let [(name, false)] = entries.as_slice() else {
            return Err(Fault::Unsupported);
        };
        if !name.to_ascii_lowercase().ends_with(".gguf") {
            return Err(Fault::Unsupported);
        }
        let stamp = Stamp::read(&root.read(name)?)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let (vault, dir, model) = self.resolve(selector)?;
        let generation = vault.generation(&self.vault)?;
        let pin_name = format!("{}-{}.pin", vault.id, model.id);
        let read_pin = || -> Result<Stamp> {
            let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
            Ok(Stamp::read(&local.read(&pin_name)?)?)
        };
        let pin = read_pin()?;
        let (report, selection) = self.provider_selection(
            selector,
            context,
            "lmstudio",
            false,
            Some((&path, Some(root.identity()))),
            None,
        )?;
        let selection = selection.ok_or(Fault::Unsupported)?;
        let inputs = report.run.inputs.as_ref().ok_or(Fault::Unsupported)?;
        if report.provider.as_ref().and_then(|p| p.weight_match) != Some(true)
            || inputs.weight_files != 1
            || inputs.weight_bytes != stamp.len
        {
            return Err(Fault::Unsupported);
        }
        let verify = || -> Result<()> {
            profile.verify(self, &binding)?;
            self.verify_input(&vault, &selection)?;
            generation
                .verify_vault(&vault, &self.vault)
                .map_err(|_| Fault::Changed)?;
            dir.verify().map_err(|_| Fault::Changed)?;
            if report.run.model_id != model.id
                || Directory::absolute(&path)?.identity() != root.identity()
                || root.entries()? != entries
                || Stamp::read(&root.read(name)?)? != stamp
                || read_pin().map_err(|_| Fault::Changed)? != pin
            {
                return Err(Fault::Changed);
            }
            root.verify()?;
            profile.verify(self, &binding)
        };
        verify()?;
        approve(&report.run.model_id, ADDRESS)?;
        verify()?;
        let bytes = rlq_source::local_chat::exchange("http://127.0.0.1:1234/api/v1/models", None)
            .map_err(|_| Fault::Offline)?;
        let doc = records::parse(&bytes).map_err(|_| Fault::Invalid)?;
        let observed = observed_context(&doc, publisher, &key, stamp.len)?;
        checked_context(inputs.context, observed, verify, hint)?;
        Ok(report)
    }
}

#[test]
fn advisory_context_requires_exact_loaded_identity_and_never_relaxes_routing() -> Result<()> {
    use serde_json::json;
    let key = "publisher/demo";
    let instance = json!({"id":"private-instance","config":{"context_length":128}});
    let row = json!({"type":"llm","format":"gguf","publisher":"publisher","key":key,
        "size_bytes":42,"loaded_instances":[instance]});
    let doc = json!({"models":[row]});
    let observe = |value: &Value| observed_context(value, "publisher", key, 42);
    assert_eq!(observe(&doc)?, 128);
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    assert_eq!(
        ask_identity(&doc, "publisher", key, 42, 512),
        Err(Fault::Unsupported)
    );
    for value in [
        json!(0),
        json!(-1),
        json!(4294967296_u64),
        json!("128"),
        json!(true),
        Value::Null,
    ] {
        let mut bad = doc.clone();
        *bad.pointer_mut("/models/0/loaded_instances/0/config/context_length")
            .ok_or(Fault::Invalid)? = value;
        assert!(observe(&bad).is_err());
    }
    for (field, value) in [
        ("publisher", json!("other")),
        ("key", json!("other/demo")),
        ("size_bytes", json!(43)),
        ("format", json!("other")),
        ("type", json!("embedding")),
        ("loaded_instances", json!([instance, instance])),
        ("loaded_instances", json!([])),
        ("remote_host", json!("untrusted")),
        ("variants", json!(["one", "two"])),
    ] {
        let mut bad = row.clone();
        bad.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert(field.into(), value);
        assert!(observe(&json!({"models":[bad]})).is_err());
    }
    assert!(observe(&json!({"models":[row,row]})).is_err());
    assert!(observe(&json!({"models":[row,{"key":"other/model","type":"llm","loaded_instances":[instance]}]})).is_err());
    Ok(())
}

#[test]
fn terminal_context_hint_never_survives_revocation_or_grants_a_match() -> Result<()> {
    let mut hints = Vec::new();
    checked_context(128, 128, || Ok(()), |n| hints.push(n))?;
    for actual in [128, 4096] {
        assert_eq!(
            checked_context(128, actual, || Err(Fault::Changed), |n| hints.push(n)),
            Err(Fault::Changed)
        );
    }
    assert!(hints.is_empty());
    assert_eq!(
        checked_context(128, 4096, || Ok(()), |n| hints.push(n)),
        Err(Fault::Unsupported)
    );
    assert_eq!(hints, [4096]);
    Ok(())
}
