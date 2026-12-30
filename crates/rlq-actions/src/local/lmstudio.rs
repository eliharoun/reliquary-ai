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

pub(super) fn loaded(
    doc: &Value,
    publisher: &str,
    key: &str,
    size: u64,
    context: u32,
) -> Result<()> {
    instance(doc, publisher, key, size, context).map(|_| ())
}

fn instance<'a>(
    doc: &'a Value,
    publisher: &str,
    key: &str,
    size: u64,
    context: u32,
) -> Result<(&'a str, &'a Value)> {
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
    if helper::loaded("lmstudio", id, doc)? != key
        || instance
            .pointer("/config/context_length")
            .and_then(Value::as_u64)
            != Some(context.into())
    {
        return Err(Fault::Unsupported);
    }
    Ok((id, row))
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
    let (id, row) = instance(doc, publisher, key, size, context)?;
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
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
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
            self.verify_input(&vault, &selection)?;
            generation.verify().map_err(|_| Fault::Changed)?;
            if Directory::absolute(&path)?.identity() != root.identity()
                || root.entries()? != entries
                || Stamp::read(&root.read(name)?)? != stamp
            {
                return Err(Fault::Changed);
            }
            root.verify()?;
            Ok(())
        };
        verify()?;
        approve(&report.run.model_id, ADDRESS)?;
        verify()?;
        let bytes = rlq_source::local_chat::exchange("http://127.0.0.1:1234/api/v1/models", None)
            .map_err(|_| Fault::Offline)?;
        let doc = records::parse(&bytes).map_err(|_| Fault::Invalid)?;
        loaded(&doc, publisher, &key, stamp.len, inputs.context)?;
        verify()?;
        Ok(report)
    }
}
