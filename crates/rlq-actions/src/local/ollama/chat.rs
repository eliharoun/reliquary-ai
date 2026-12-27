//! Explicit, text-only terminal or browser session with an already loaded local tag.
use super::*;
use rlq_engine::gateway::{Denied, Gateway};
use rlq_source::local_chat;
use rlq_vault::fsx::Stamp;
use serde_json::{Value, json};

fn event(tag: &str, row: Value) -> std::result::Result<Value, Denied> {
    let msg = row.get("message").ok_or(Denied::BadRequest)?;
    if row.get("model").and_then(Value::as_str) != Some(tag)
        || helper::remote(&row)
        || helper::remote(msg)
        || row.get("error").is_some()
        || msg.get("role").and_then(Value::as_str) != Some("assistant")
        || ["tool_calls", "function_call", "refusal", "images"]
            .iter()
            .any(|k| msg.get(k).is_some() || row.get(k).is_some())
    {
        return Err(Denied::BadRequest);
    }
    let text = msg
        .get("content")
        .and_then(Value::as_str)
        .ok_or(Denied::BadRequest)?;
    let stop = match (
        row.get("done").and_then(Value::as_bool),
        row.get("done_reason"),
    ) {
        (Some(false), None) => None,
        (Some(true), Some(s)) if s == "stop" => Some("stop"),
        _ => return Err(Denied::BadRequest),
    };
    Ok(json!({"choices":[{"delta":{"content":text},"finish_reason":stop}]}))
}

fn document(root: &Directory, path: &str) -> Result<(Value, String)> {
    let mut bytes = Vec::new();
    root.read_path(path)?
        .take((4 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Fault::Storage)?;
    if bytes.len() > 4 << 20 {
        return Err(Fault::Invalid);
    }
    let doc = records::parse(&bytes).map_err(|_| Fault::Damage)?;
    if helper::remote(&doc) {
        return Err(Fault::Restricted);
    }
    Ok((doc, records::digest(&bytes)))
}

fn running(id: Uuid, tag: &str, digest: &str, context: u32) -> Result<()> {
    if native::service(id, true)?.as_deref() != Some(digest) {
        return Err(Fault::Changed);
    }
    let bytes = local_chat::ollama_running().map_err(|_| Fault::Offline)?;
    let doc = records::parse(&bytes).map_err(|_| Fault::Damage)?;
    if helper::loaded("ollama", tag, &doc)? != digest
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

impl Context {
    /// The CLI reviews the session before the first loopback request.
    pub fn ollama_chat(
        &self,
        model: &str,
        context: Option<u64>,
        (folder, item): (&Path, &str),
        approve: impl FnOnce(&str, u16) -> Result<()>,
        mut save: Option<Box<crate::SaveTranscript<'static>>>,
        browser: Option<fn(&str) -> Result<()>>,
    ) -> Result<()> {
        if self.offline || self.caller != "cli" || port() == 0 {
            return Err(Fault::Restricted);
        }
        let id = records::id(
            item.strip_prefix("manifests/registry.ollama.ai/reliquary/")
                .and_then(|s| s.strip_suffix("/latest"))
                .ok_or(Fault::Invalid)?,
        )
        .map_err(|_| Fault::Invalid)?;
        let tag = format!("reliquary/{id}:latest");
        let generation = self.open()?.generation(&self.vault)?;
        let (report, selection) =
            self.provider_selection(model, context, "ollama", false, None, None)?;
        if report
            .provider
            .and_then(|p| p.tested_cli_version)
            .as_deref()
            != Some("0.35.1")
            || report.run.model_id != model
        {
            return Err(Fault::Unsupported);
        }
        let selection = selection.ok_or(Fault::Unsupported)?;
        let ctx = report.run.inputs.ok_or(Fault::Unsupported)?.context;
        let folder = host_path(folder.to_owned())?;
        separate(&folder, &self.home)?;
        separate(&folder, &self.vault)?;
        let root = Directory::absolute(&folder)?;
        root.require_local_write()?;
        let (v, dir, m, check) = self.scan(model)?;
        generation
            .verify_vault(&v, &self.vault)
            .map_err(|_| Fault::Changed)?;
        let (record, _) = disk::metadata(&v, &dir)?;
        if m.id != model || !m.confirmed || !check.intact() || record.pin() != &check.pin {
            return Err(Fault::Damage);
        }
        let data = &record.manifest().data;
        let entry = data
            .pointer("/variant/entry")
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        let weight = data
            .get("files")
            .and_then(Value::as_array)
            .and_then(|files| {
                files
                    .iter()
                    .find(|f| f.get("path").and_then(Value::as_str) == Some(entry))
            })
            .and_then(|f| f.get("sha256"))
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        let stamp = Stamp::read(&dir.read_path(entry)?)?;
        let (manifest, digest) = document(&root, item)?;
        let inv = rlq_source::import::verified_ollama_import(&root, item, weight, &digest)?;
        let config = manifest
            .pointer("/config/digest")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("sha256:"))
            .ok_or(Fault::Damage)?;
        let path = format!("blobs/sha256-{config}");
        if !inv.files.contains_key(&path)
            || document(&root, &path)?.1 != config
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
        self.verify_input(&v, &selection)?;
        approve(&tag, port())?;
        let flag = crate::transfer_cancellation();
        let cancelled = || flag.load(std::sync::atomic::Ordering::Acquire);
        let rejected = std::cell::Cell::new(false);
        let verify = || -> Result<()> {
            if rejected.replace(true) {
                return Err(Fault::Changed);
            }
            self.verify_input(&v, &selection)?;
            generation.verify().map_err(|_| Fault::Changed)?;
            running(id, &tag, &digest, ctx)?;
            if Directory::absolute(&folder)?.identity() != root.identity()
                || Stamp::read(&dir.read_path(entry)?)? != stamp
            {
                return Err(Fault::Changed);
            }
            for (name, (expected, _)) in &inv.files {
                let path = if name == "manifest.json" { item } else { name };
                if Stamp::read(&root.read_path(path)?)? != *expected {
                    return Err(Fault::Changed);
                }
            }
            dir.verify()?;
            self.verify_input(&v, &selection)?;
            generation.verify().map_err(|_| Fault::Changed)?;
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            rejected.set(false);
            Ok(())
        };
        verify()?;
        let name = tag.as_str();
        let validate = &verify;
        let generate = |body: Value, disconnected: &dyn Fn() -> bool| {
            if body.get("model").and_then(Value::as_str) != Some(model) {
                return Err(Fault::Restricted);
            }
            let messages = body
                .get("messages")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?;
            let payload =
                json!({"model":name,"stream":true,"messages":messages,"options":{"num_ctx":ctx}});
            validate()?;
            if disconnected() {
                return Err(Fault::Cancelled);
            }
            let stream = local_chat::ollama_stream(&payload).map_err(|_| Fault::Offline)?;
            Ok(stream
                .map(move |row| event(name, row.map_err(|_| Denied::Unavailable)?))
                .chain(
                    std::iter::once_with(move || {
                        validate().err().map(|_| Err(Denied::Unavailable))
                    })
                    .flatten(),
                ))
        };
        if let Some(display) = browser {
            use rlq_engine::chat::http::{Save, run_local};
            let saver = save.map(|mut handler| {
                let callback: Save =
                    Box::new(move |turns| handler(turns).map_err(|_| Denied::Forbidden));
                callback
            });
            return run_local(
                model,
                crate::chat_asset,
                saver,
                move |link| display(link).map_err(|_| std::io::ErrorKind::BrokenPipe.into()),
                |body, closed| generate(body, closed).map_err(|_| Denied::Unavailable),
            )
            .map_err(|_| Fault::Offline);
        }
        let gateway =
            Gateway::new(self.gateway_port(None)?, model).map_err(|_| Fault::Restricted)?;
        crate::terminal_chat(
            &gateway,
            std::io::BufReader::with_capacity(1, std::io::stdin()),
            std::io::stdout(),
            |request| {
                if request.route != "/v1/chat/completions" {
                    return Err(Fault::Restricted);
                }
                generate(request.body.ok_or(Fault::Invalid)?, &cancelled)
            },
            save.as_deref_mut(),
            cancelled,
        )
    }
}
