//! Loopback adapter for an independently isolated evaluation host. Inventory
//! assertions cannot establish service ownership, CPU activity or isolation.
//! The observer must verify those independently before accepting a run.
use crate::{
    Fault, Result,
    brain::{Provider, Request},
    local::helper::loaded_selection,
};
use rlq_vault::records;
use serde_json::{Value, json};

const INVENTORY: &str = "http://127.0.0.1:11434/api/ps";
const CHAT: &str = "http://127.0.0.1:11434/api/chat";

pub struct CpuOllama {
    model: String,
    manifest: String,
    context: u32,
    resident: Option<Value>,
}

impl CpuOllama {
    /// The digest is the independently pinned Ollama manifest, not the
    /// digest of an individual weight blob. Construction performs no I/O.
    pub fn new(model: &str, expected_digest: &str, context: u32) -> Result<Self> {
        Provider::Ollama.request(model, &Value::Null)?;
        if context == 0
            || expected_digest.len() != 64
            || !expected_digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            model: model.to_owned(),
            manifest: expected_digest.to_owned(),
            context,
            resident: None,
        })
    }

    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn context(&self) -> u32 {
        self.context
    }
    pub fn manifest_digest(&self) -> &str {
        &self.manifest
    }

    fn options(&self) -> Value {
        // Match the independently observed mmap preload. An implicit default
        // can replace the runner and discard the verified weight mapping.
        json!({"temperature":0, "num_gpu":0, "num_ctx":self.context, "use_mmap":true})
    }

    // Reconstruct the exact allowed envelope. No arbitrary provider options,
    // tool calls, attachments, alternate templates or additional messages.
    fn validate(&self, request: &Request, prepared: bool) -> Result<()> {
        let text = request
            .body
            .pointer("/messages/1/content")
            .and_then(Value::as_str)
            .ok_or(Fault::Restricted)?;
        let context = records::parse(text.as_bytes()).map_err(|_| Fault::Restricted)?;
        let mut expected =
            Provider::Ollama.turn_request(&self.model, &context, request.withheld)?;
        if prepared {
            *expected.body.get_mut("options").ok_or(Fault::Invalid)? = self.options();
        }
        if request.endpoint != CHAT || request.body != expected.body {
            return Err(Fault::Restricted);
        }
        Ok(())
    }

    pub(super) fn prepare(&self, request: &mut Request) -> Result<()> {
        self.validate(request, false)?;
        *request.body.get_mut("options").ok_or(Fault::Invalid)? = self.options();
        Ok(())
    }

    fn check_resident(&mut self, raw: &[u8]) -> Result<()> {
        let doc = records::parse(raw).map_err(|_| Fault::Restricted)?;
        let (digest, context) = loaded_selection("ollama", &self.model, &doc)?;
        let [item] = doc
            .get("models")
            .and_then(Value::as_array)
            .ok_or(Fault::Restricted)?
            .as_slice()
        else {
            return Err(Fault::Restricted);
        };
        if digest != self.manifest
            || context.map(std::num::NonZeroU32::get) != Some(self.context)
            || item.get("size_vram").and_then(Value::as_u64) != Some(0)
            || item.get("name").and_then(Value::as_str) != Some(self.model.as_str())
        {
            return Err(Fault::Restricted);
        }
        // Ollama extends expiration on use. Pin all other metadata, including
        // the positive size checked by loaded_selection, across the whole run.
        let mut identity = item.clone();
        identity
            .as_object_mut()
            .ok_or(Fault::Restricted)?
            .remove("expires_at");
        if self.resident.as_ref().is_some_and(|old| old != &identity) {
            return Err(Fault::Changed);
        }
        self.resident = Some(identity);
        Ok(())
    }

    pub(super) fn exchange_guarded(
        &mut self,
        request: Request,
        verify: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<u8>> {
        self.exchange_with(request, verify, |url, body| {
            rlq_source::local_chat::exchange(url, body).map_err(|_| Fault::Offline)
        })
    }

    pub(super) fn exchange_with(
        &mut self,
        request: Request,
        verify: &dyn Fn() -> Result<()>,
        mut transport: impl FnMut(&str, Option<&Value>) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.validate(&request, true)?;
        verify()?;
        self.check_resident(&transport(INVENTORY, None)?)?;
        verify()?;
        // Send the exact observed body, once. Even a failed POST can have
        // reached the server, so recheck residency before reporting failure.
        let answer = transport(CHAT, Some(&request.body));
        verify()?;
        self.check_resident(&transport(INVENTORY, None)?)?;
        verify()?;
        // The observer must see the original bytes, even on a malformed
        // envelope. brain::run verifies identity and content before use.
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const MODEL: &str = "evaluation:latest";
    fn adapter() -> Result<CpuOllama> {
        CpuOllama::new(MODEL, &"a".repeat(64), 4096)
    }
    fn inventory() -> Value {
        json!({"models":[{"name":MODEL,"model":MODEL,"digest":"a".repeat(64),
            "size":1048576, "size_vram":0, "context_length":4096, "expires_at":"2026-01-01T12:00:00Z"}]})
    }
    fn response() -> Value {
        json!({"model":MODEL,"message":{"role":"assistant","content":"malformed content"},
            "done":true,"done_reason":"stop"})
    }
    fn original() -> Result<Request> {
        Provider::Ollama.request(MODEL, &json!({"request":"test","observations":[]}))
    }
    fn prepared(cpu: &CpuOllama) -> Result<Request> {
        let mut request = original()?;
        cpu.prepare(&mut request)?;
        Ok(request)
    }
    fn raw(doc: &Value) -> Vec<u8> {
        doc.to_string().into_bytes()
    }

    #[test]
    fn cpu_rejects_swapped_prose_guidance_even_with_identical_user_content() -> Result<()> {
        let cpu = adapter()?;
        let context = json!({"request":"Can you help?", "observations":[], "permitted":[]});
        for withheld in [true, false] {
            let mut request = Provider::Ollama.turn_request(MODEL, &context, withheld)?;
            let other = Provider::Ollama.turn_request(MODEL, &context, !withheld)?;
            assert_eq!(
                request.body.pointer("/messages/1"),
                other.body.pointer("/messages/1")
            );
            cpu.prepare(&mut request)?;
            cpu.validate(&request, true)?;
            *request
                .body
                .pointer_mut("/messages/0")
                .ok_or(Fault::Invalid)? = other
                .body
                .pointer("/messages/0")
                .ok_or(Fault::Invalid)?
                .clone();
            assert_eq!(cpu.validate(&request, true), Err(Fault::Restricted));
        }
        Ok(())
    }
    #[test]
    fn exact_cpu_request_and_expiry_independent_residency() -> Result<()> {
        let mut cpu = adapter()?;
        assert_eq!(cpu.context(), 4096);
        assert_eq!(cpu.model(), MODEL);
        assert_eq!(cpu.manifest_digest(), "a".repeat(64));
        let request = prepared(&cpu)?;
        let observed = request.body.clone();
        assert_eq!(
            observed.get("options"),
            Some(&json!({"temperature":0,"num_ctx":4096,"num_gpu":0,"use_mmap":true}))
        );
        let mut calls = Vec::new();
        let checks = Cell::new(0);
        let answer = cpu.exchange_with(
            request,
            &|| {
                checks.set(checks.get() + 1);
                Ok(())
            },
            |url, body| {
                calls.push(url.to_owned());
                if url == CHAT {
                    assert_eq!(body, Some(&observed));
                    return Ok(raw(&response()));
                }
                assert!(body.is_none());
                let mut ps = inventory();
                if calls.len() > 1 {
                    *ps.pointer_mut("/models/0/expires_at")
                        .ok_or(Fault::Invalid)? = json!("2026-01-01T12:05:00Z");
                }
                Ok(raw(&ps))
            },
        )?;
        assert_eq!(calls, [INVENTORY, CHAT, INVENTORY]);
        assert_eq!(checks.get(), 4);
        assert_eq!(answer, raw(&response()));
        let mut changed = inventory();
        *changed
            .pointer_mut("/models/0/size")
            .ok_or(Fault::Invalid)? = json!(1048577);
        assert_eq!(
            cpu.exchange_with(prepared(&cpu)?, &|| Ok(()), |url, _| {
                assert_eq!(url, INVENTORY);
                Ok(raw(&changed))
            }),
            Err(Fault::Changed)
        );
        Ok(())
    }

    #[test]
    fn malformed_pins_and_modified_requests_never_contact_provider() -> Result<()> {
        for bad in ["a".repeat(63), "g".repeat(64), "A".repeat(64)] {
            assert!(CpuOllama::new(MODEL, &bad, 4096).is_err());
        }
        assert!(CpuOllama::new(MODEL, &"a".repeat(64), 0).is_err());
        assert!(CpuOllama::new("demo:cloud", &"a".repeat(64), 4096).is_err());
        let mut cpu = adapter()?;
        let mut alternate = prepared(&cpu)?;
        alternate.endpoint = INVENTORY;
        let mut tools = prepared(&cpu)?;
        tools
            .body
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("tools".into(), json!([]));
        let mut invalid = vec![original()?, alternate, tools];
        for (pointer, value) in [
            ("/options/temperature", json!(1)),
            ("/options/num_ctx", json!(512)),
            ("/options/num_gpu", json!(-1)),
            ("/options/use_mmap", json!(false)),
            ("/model", json!("other")),
            ("/stream", json!(true)),
            ("/messages/0/content", json!("another instruction")),
        ] {
            let mut request = prepared(&cpu)?;
            *request.body.pointer_mut(pointer).ok_or(Fault::Invalid)? = value;
            invalid.push(request);
        }
        for request in invalid {
            let mut sent = false;
            assert_eq!(
                cpu.exchange_with(request, &|| Ok(()), |_, _| {
                    sent = true;
                    Err(Fault::Offline)
                }),
                Err(Fault::Restricted)
            );
            assert!(!sent);
        }
        Ok(())
    }

    #[test]
    fn inventory_changes_block_disclosure_or_reject_answer() -> Result<()> {
        let mut rejected = vec![json!({"models":[]}), json!({"models":[{},{}]})];
        for (name, value) in [
            ("name", json!("other")),
            ("model", json!("other")),
            ("size", json!(0)),
            ("digest", json!("b".repeat(64))),
            ("context_length", json!(4097)),
            ("context_length", Value::Null),
            ("size_vram", json!(1)),
            ("size_vram", Value::Null),
            ("details", json!({"nested":[{"remoteHost":"untrusted"}]})),
        ] {
            let mut doc = inventory();
            doc.pointer_mut("/models/0")
                .and_then(Value::as_object_mut)
                .ok_or(Fault::Invalid)?
                .insert(name.into(), value);
            rejected.push(doc);
        }
        let mut extra = inventory();
        extra
            .get_mut("models")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Invalid)?
            .push(json!({"name":"other","model":"other"}));
        rejected.push(extra);
        for bad in rejected {
            for after in [false, true] {
                let mut cpu = adapter()?;
                let mut posts = 0;
                let result = cpu.exchange_with(prepared(&cpu)?, &|| Ok(()), |url, _| {
                    if url == CHAT {
                        posts += 1;
                        Ok(raw(&response()))
                    } else if after && posts == 0 {
                        Ok(raw(&inventory()))
                    } else {
                        Ok(raw(&bad))
                    }
                });
                assert!(result.is_err());
                assert_eq!(posts, usize::from(after));
            }
        }
        Ok(())
    }

    #[test]
    fn stale_scope_and_transport_failure_do_not_retry() -> Result<()> {
        let mut cpu = adapter()?;
        let allowed = Cell::new(true);
        let result = cpu.exchange_with(
            prepared(&cpu)?,
            &|| {
                if allowed.get() {
                    Ok(())
                } else {
                    Err(Fault::Changed)
                }
            },
            |url, _| {
                assert_eq!(url, INVENTORY);
                allowed.set(false);
                Ok(raw(&inventory()))
            },
        );
        assert_eq!(result, Err(Fault::Changed));
        for answer in [
            Err(Fault::Offline),
            Ok(b"{".to_vec()),
            Ok(raw(&json!({"model":"other"}))),
            Ok(raw(
                &json!({"model":MODEL,"done":true,"done_reason":"stop","message":{"role":"assistant","content":"ok","remote":true}}),
            )),
        ] {
            let mut calls = Vec::new();
            let result = cpu.exchange_with(prepared(&cpu)?, &|| Ok(()), |url, _| {
                calls.push(url.to_owned());
                if url == CHAT {
                    answer.clone()
                } else {
                    Ok(raw(&inventory()))
                }
            });
            assert_eq!(result, answer);
            assert_eq!(calls, [INVENTORY, CHAT, INVENTORY]);
        }
        Ok(())
    }
}

/// Opt-in, unscored transport preflight. The parent owns the pinned service,
/// the disposable one-model vault and its sandbox, never the user's daemon.
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "tests/helper_residency.py must first own the loopback listener and loaded GGUF"]
fn live_cpu_preflight() -> Result<()> {
    use super::suite;
    use std::{
        env,
        io::{Read, Write},
        os::{fd::AsFd, unix::net::UnixStream},
        path::PathBuf,
        process::Command,
        time::Duration,
    };
    // Only the parent holds the kernel watches. Require a fresh observation
    // through the inherited socket at every service identity checkpoint.
    let socket = std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| Fault::Restricted)?;
    let monitor = UnixStream::from(socket);
    let deadline = Some(Duration::from_secs(5));
    monitor
        .set_read_timeout(deadline)
        .map_err(|_| Fault::Restricted)?;
    monitor
        .set_write_timeout(deadline)
        .map_err(|_| Fault::Restricted)?;
    let field = |name| env::var(name).map_err(|_| Fault::Missing);
    let root = PathBuf::from(field("RLQ_RESIDENCY_HOME")?);
    let pid = field("RLQ_RESIDENCY_PID")?
        .parse::<u32>()
        .map_err(|_| Fault::Invalid)?;
    let runner = field("RLQ_RESIDENCY_RUNNER")?
        .parse::<u32>()
        .map_err(|_| Fault::Invalid)?;
    let weight = field("RLQ_RESIDENCY_WEIGHT")?;
    let model = field("RLQ_RESIDENCY_TAG")?;
    let digest = field("RLQ_RESIDENCY_DIGEST")?;
    let mut cpu = CpuOllama::new(&model, &digest, 4096)?;
    let verify = || {
        let output = Command::new("/usr/sbin/lsof")
            .args(["-nP", "-iTCP:11434", "-sTCP:LISTEN", "-Fpn"])
            .env_clear()
            .output()
            .map_err(|_| Fault::Storage)?;
        let text = std::str::from_utf8(&output.stdout).map_err(|_| Fault::Invalid)?;
        let mut lines = text.lines();
        if !output.status.success()
            || lines.next() != Some(format!("p{pid}").as_str())
            || !lines.next().is_some_and(|line| line.starts_with('f'))
            || lines.next() != Some("n127.0.0.1:11434")
            || lines.next().is_some()
        {
            return Err(Fault::Changed);
        }
        // The listener and the model runner are distinct processes. Require
        // the same executable and imported weight mapping at each boundary.
        let mapped = Command::new("/usr/sbin/lsof")
            .args(["-a", "-p", &runner.to_string(), "-d", "txt", "-Fn"])
            .env_clear()
            .output()
            .map_err(|_| Fault::Storage)?;
        let files = std::str::from_utf8(&mapped.stdout).map_err(|_| Fault::Invalid)?;
        if !mapped.status.success()
            || !files
                .lines()
                .any(|row| row.strip_prefix('n') == Some(&weight))
            || !files
                .lines()
                .any(|row| row == "n/Applications/Ollama.app/Contents/Resources/llama-server")
        {
            return Err(Fault::Changed);
        }
        let mut status = [0u8];
        let mut check = &monitor;
        check
            .write_all(b"?")
            .and_then(|()| check.read_exact(&mut status))
            .map_err(|_| Fault::Restricted)?;
        if status != *b"+" {
            return Err(Fault::Changed);
        }
        Ok(())
    };
    if env::var_os("RLQ_CPU_PAIRS").is_some() {
        if env::var_os("RLQ_CPU_REHEARSAL").is_some() {
            return Err(Fault::Invalid);
        }
        return pairs::live(&root, &mut cpu, &verify);
    }
    if env::var_os("RLQ_CPU_REHEARSAL").is_some() {
        return rehearsal::live(&root, &mut cpu, &verify);
    }
    let scope = crate::Look::new(root.join("state"), root.join("vault"), true)?;
    let case = suite()?.into_iter().next().ok_or(Fault::Missing)?;
    assert_eq!(case.id(), "v1-001");
    let attempt = case.run(&scope, None, Provider::Ollama, &model, |mut request| {
        cpu.prepare(&mut request)?;
        cpu.exchange_guarded(request, &verify)
    })?;
    if let Some(error) = attempt.failure {
        return Err(error);
    }
    assert!(attempt.action == Some(json!({"action":"list_models","input":{}})));
    assert_eq!(attempt.inspections.len(), 1);
    assert!(matches!(attempt.reply, Some(crate::Reply::Answer { .. })));
    verify()
}

#[cfg(test)]
mod pairs;
#[cfg(test)]
mod rehearsal;
