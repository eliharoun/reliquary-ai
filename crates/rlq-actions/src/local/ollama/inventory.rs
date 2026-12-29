//! The gallery and interactive chat require the same local tag evidence.
use super::*;
use serde_json::Value;

pub(in crate::local) fn document(root: &Directory, path: &str) -> Result<(Value, String)> {
    let mut bytes = Vec::new();
    root.read_path(path)?
        .take((4 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Fault::Storage)?;
    if bytes.len() > 4 << 20 {
        return Err(Fault::Invalid);
    }
    let doc = records::parse(&bytes).map_err(|_| Fault::Damage)?;
    if helper::remote(&doc) || doc.get("error").is_some() {
        return Err(Fault::Restricted);
    }
    Ok((doc, records::digest(&bytes)))
}

pub(in crate::local) fn checked_config(root: &Directory, manifest: &Value) -> Result<String> {
    let config = manifest
        .pointer("/config/digest")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or(Fault::Damage)?;
    let path = format!("blobs/sha256-{config}");
    if !config.bytes().all(|b| b.is_ascii_hexdigit())
        || config.len() != 64
        || document(root, &path)?.1 != config
        || !manifest
            .get("layers")
            .and_then(Value::as_array)
            .is_some_and(|rows| {
                rows.iter().all(|row| {
                    !helper::remote(row)
                        && matches!(
                            row.get("mediaType").and_then(Value::as_str),
                            Some(
                                "application/vnd.ollama.image.model"
                                    | "application/vnd.ollama.image.template"
                                    | "application/vnd.ollama.image.params"
                                    | "application/vnd.ollama.image.license"
                                    | "application/vnd.ollama.image.system"
                            )
                        )
                })
            })
    {
        return Err(Fault::Restricted);
    }
    Ok(path)
}

pub(in crate::local) fn loaded(doc: &Value, tag: &str, digest: &str, context: u32) -> Result<()> {
    if helper::loaded("ollama", tag, doc)? != digest
        || !doc
            .get("models")
            .and_then(Value::as_array)
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.get("model").and_then(Value::as_str) == Some(tag)
                        && row.get("name").and_then(Value::as_str) == Some(tag)
                        && row.get("context_length").and_then(Value::as_u64) == Some(context.into())
                })
            })
    {
        return Err(Fault::Changed);
    }
    Ok(())
}
