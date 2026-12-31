//! Explicit, text-only terminal or browser session with an already loaded local tag.
use super::*;
use rlq_engine::gateway::{Denied, Gateway};
use rlq_source::local_chat;
use rlq_vault::fsx::Stamp;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn event(tag: &str, row: Value) -> std::result::Result<Value, Denied> {
    let msg = row.get("message").ok_or(Denied::BadRequest)?;
    if row.get("model").and_then(Value::as_str) != Some(tag)
        || helper::remote(&row)
        || msg.get("role").and_then(Value::as_str) != Some("assistant")
        // Only Ollama's top-level done and done_reason may signal
        // completion. Never translate contradictory frames into a stop.
        || msg.get("message").is_some()
        || msg.get("done").is_some()
        || msg.get("done_reason").is_some()
        || ["choices", "delta", "response", "text", "error", "finish_reason", "stop_reason", "tool_calls", "function_call", "refusal", "images"]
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

// Some templates supply the opening marker themselves. Even the very last
// frame can identify earlier, apparently visible text as private reasoning.
// Keep only bounded assistant content until a clean stop and EOF. Never
// forward separate thinking fields, raw rows or provider errors.
pub(in crate::local) fn answer(
    tag: &str,
    rows: impl IntoIterator<Item = std::result::Result<Value, rlq_source::Error>>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<String> {
    let mut budget = rlq_engine::chat::ResponseBudget::default();
    let mut reply = String::new();
    for row in rows {
        check()?;
        let row = row.map_err(|error| match error {
            rlq_source::Error::Cancelled => Fault::Cancelled,
            rlq_source::Error::Invalid => Fault::Invalid,
            _ => Fault::Offline,
        })?;
        let delta = event(tag, row).map_err(|_| Fault::Invalid)?;
        let text = budget.consume(&delta).map_err(|_| Fault::Invalid)?;
        reply.push_str(&text);
    }
    budget.finish().map_err(|_| Fault::Invalid)?;
    check()?;
    if rlq_engine::chat::has_reasoning_marker(&reply) {
        return Err(Fault::Invalid);
    }
    Ok(reply)
}

use rlq_engine::chat::reply_chunks as chunks;

pub(in crate::local) fn running(id: Uuid, tag: &str, digest: &str, context: u32) -> Result<()> {
    if native::service(id, true)?.as_deref() != Some(digest) {
        return Err(Fault::Changed);
    }
    let bytes = local_chat::ollama_running().map_err(|_| Fault::Offline)?;
    let doc = records::parse(&bytes).map_err(|_| Fault::Damage)?;
    inventory::loaded(&doc, tag, digest, context)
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
        let installation =
            rlq_engine::provider::OllamaInstallation::capture().ok_or(Fault::Unsupported)?;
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
        let (manifest, digest) = inventory::document(&root, item)?;
        let inv = rlq_source::import::verified_ollama_import(&root, item, weight, &digest)?;
        let config = inventory::checked_config(&root, &manifest)?;
        if !inv.files.contains_key(&config) {
            return Err(Fault::Restricted);
        }
        self.verify_input(&v, &selection)?;
        if !installation.unchanged() {
            return Err(Fault::Changed);
        }
        approve(&tag, port())?;
        let flag = crate::transfer_cancellation();
        let cancelled = || flag.load(std::sync::atomic::Ordering::Acquire);
        let rejected = std::cell::Cell::new(false);
        let local = || -> Result<()> {
            if cancelled() {
                return Err(Fault::Cancelled);
            }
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
            root.require_local_write()?;
            if !installation.unchanged() {
                return Err(Fault::Changed);
            }
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            Ok(())
        };
        // Latch any observed loss of trust, even if the stream fails before
        // its final status and the files reappear before a browser retry.
        let verify = |contact_service: bool| -> Result<()> {
            if rejected.replace(true) {
                return Err(Fault::Changed);
            }
            local()?;
            if contact_service {
                running(id, &tag, &digest, ctx)?;
                local()?;
            }
            rejected.set(false);
            Ok(())
        };
        verify(true)?;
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
            validate(true)?;
            if disconnected() {
                return Err(Fault::Cancelled);
            }
            let stream = local_chat::ollama_stream(&payload).map_err(|_| Fault::Offline)?;
            let mut checked = None;
            let mut active = || {
                if disconnected() || cancelled() {
                    return Err(Fault::Cancelled);
                }
                if checked.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250)) {
                    validate(false)?;
                    checked = Some(Instant::now());
                }
                Ok(())
            };
            let reply = answer(name, stream, &mut active)?;
            validate(true)?;
            active()?;
            let mut events = Vec::new();
            let mut parts = chunks(&reply).peekable();
            while let Some(text) = parts.next() {
                let stop = parts.peek().is_none().then_some("stop");
                events.push(Ok(
                    json!({"choices":[{"delta":{"content":text},"finish_reason":stop}]}),
                ));
            }
            Ok(events.into_iter())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(content: &str, done: bool) -> std::result::Result<Value, rlq_source::Error> {
        let mut row = json!({"model":"fixture", "done":done,
            "message":{"role":"assistant", "thinking":"private", "content":content}});
        if done {
            row.as_object_mut()
                .ok_or(rlq_source::Error::Invalid)?
                .insert("done_reason".into(), json!("stop"));
        }
        Ok(row)
    }

    #[test]
    fn ambiguous_or_incomplete_turn_never_releases_buffered_text() -> Result<()> {
        let stop = frame("", true).map_err(|_| Fault::Invalid)?;
        let rejected = |last| {
            assert!(matches!(
                answer("fixture", [frame("partial", false), Ok(last)], || Ok(())),
                Err(Fault::Invalid)
            ));
        };
        for field in [
            "finish_reason",
            "stop_reason",
            "error",
            "choices",
            "response",
            "delta",
            "text",
        ] {
            for target in ["", "/message"] {
                let mut last = stop.clone();
                last.pointer_mut(target)
                    .and_then(Value::as_object_mut)
                    .ok_or(Fault::Invalid)?
                    .insert(field.into(), json!("length"));
                rejected(last);
            }
        }
        for (field, value) in [("done", json!(false)), ("done_reason", json!("length"))] {
            let mut last = stop.clone();
            last.get_mut("message")
                .and_then(Value::as_object_mut)
                .ok_or(Fault::Invalid)?
                .insert(field.into(), value);
            rejected(last);
        }
        for reason in [
            json!("length"),
            json!("tool_calls"),
            json!("load"),
            Value::Null,
        ] {
            let mut last = stop.clone();
            *last.get_mut("done_reason").ok_or(Fault::Invalid)? = reason;
            rejected(last);
        }
        let mut missing = stop.clone();
        missing
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .remove("done_reason");
        rejected(missing);
        assert!(matches!(
            answer("fixture", [Ok(stop.clone()), Ok(stop)], || Ok(())),
            Err(Fault::Invalid)
        ));
        assert!(matches!(
            answer(
                "fixture",
                [frame("visible", true), Err(rlq_source::Error::Invalid)],
                || Ok(())
            ),
            Err(Fault::Invalid)
        ));
        Ok(())
    }

    #[test]
    fn only_clean_stopped_content_is_released() -> Result<()> {
        let clean = || [frame("visible", false), frame("!", true)];
        let reply = answer("fixture", clean(), || Ok(()))?;
        assert_eq!(reply, "visible!");
        assert!(answer("fixture", [frame("partial", false)], || Ok(())).is_err());
        assert!(
            answer(
                "fixture",
                [frame("done", true), frame("extra", false)],
                || Ok(())
            )
            .is_err()
        );
        let mut checks = 0;
        assert!(
            answer("fixture", clean(), || {
                checks += 1;
                if checks == 3 {
                    return Err(Fault::Cancelled);
                }
                Ok(())
            })
            .is_err()
        );
        let long = format!("{}✨", "a".repeat(65535));
        assert!(chunks(&long).all(|text| text.len() <= 65536));
        assert_eq!(chunks(&long).collect::<String>(), long);
        Ok(())
    }

    #[test]
    fn no_inline_reasoning_even_across_frames_or_with_implicit_opener() {
        for marker in [
            "<think>",
            "</think>",
            "<THINKING>",
            "< / Think >",
            "<reasoning>",
            "</analysis>",
            "<think",
        ] {
            for index in 0..=marker.len() {
                let (a, b) = marker.split_at(index);
                let rows = [
                    frame("earlier", false),
                    frame(a, false),
                    frame("", false),
                    frame(b, true),
                ];
                assert!(matches!(
                    answer("fixture", rows, || Ok(())),
                    Err(Fault::Invalid)
                ));
            }
        }
    }
}
