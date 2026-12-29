use super::*;
use serde_json::{Value, json};
fn pinned_entry(manifest: &Value, file: &Value, candidate: &Value) -> bool {
    let Some(name) = candidate.get("path").and_then(Value::as_str) else {
        return false;
    };
    let path = json!(format!("files/{name}"));
    manifest.pointer("/variant/purpose") == Some(&json!("ready"))
        && manifest.pointer("/variant/entry") == Some(&path)
        && manifest.pointer("/source/kind").and_then(Value::as_str) == Some("huggingface")
        && manifest.pointer("/source/repo") == candidate.get("repo")
        && manifest.pointer("/source/revision") == candidate.get("revision")
        && manifest.pointer("/capabilities/chat") == Some(&json!("unknown"))
        && file.get("path") == Some(&path)
        && file.get("role") == Some(&json!("weights"))
        && file.get("matched_publisher") == Some(&json!(true))
        && file.pointer("/publisher_hash/algorithm") == Some(&json!("sha256"))
        && file.pointer("/publisher_hash/value") == candidate.get("sha256")
        && file.get("sha256") == candidate.get("sha256")
        && file.get("size") == candidate.get("weight_bytes")
}

struct HelperMatches {
    generation: rlq_vault::layout::Generation,
    profile: Option<rlq_vault::fsx::Object>,
    evidence: Vec<(String, disk::Check)>,
    checked: std::collections::BTreeSet<String>,
    pinned: std::collections::BTreeSet<String>,
}

impl HelperMatches {
    fn verify(&self, ctx: &Context, vault: &Vault) -> Result<()> {
        let local = ctx.local(false)?;
        if local.as_ref().map(Directory::identity) != self.profile {
            return Err(Fault::Changed);
        }
        for (location, scan) in &self.evidence {
            let (group, leaf) = location.split_once('/').ok_or(Fault::Changed)?;
            let dir = vault.models.child(group)?.child(leaf)?;
            scan.verify_snapshot(vault, local.as_ref().ok_or(Fault::Changed)?, &dir)
                .map_err(|_| Fault::Changed)?;
        }
        if ctx.local(false)?.as_ref().map(Directory::identity) != self.profile {
            return Err(Fault::Changed);
        }
        self.generation
            .verify_vault(vault, &ctx.vault)
            .map_err(|_| Fault::Changed)
    }
}

/// Embedded metadata never authorises installation or execution. Match locally
/// by verified bytes only, without exposing model names or private locations.
impl Context {
    fn scan_helpers(&self, v: &Vault, candidates: &[Value]) -> Result<HelperMatches> {
        let generation = v.generation(&self.vault)?;
        let local = self.local(false)?;
        let mut evidence = Vec::new();
        let mut pinned = std::collections::BTreeSet::new();
        let mut checked = std::collections::BTreeSet::new();
        for model in self.list()?.into_iter().filter(|m| m.confirmed) {
            let (a, b) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(a)?.child(b)?;
            let (r, _) = disk::metadata(v, &dir)?;
            let files = r
                .manifest()
                .data
                .get("files")
                .and_then(Value::as_array)
                .ok_or(Fault::Damage)?;
            let mut scan = None;
            let mut contributes = false;
            for item in files {
                let hash = item
                    .get("sha256")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Damage)?;
                if let Some(candidate) = candidates.iter().find(|c| {
                    c.get("sha256").and_then(Value::as_str) == Some(hash)
                        && c.get("weight_bytes") == item.get("size")
                }) {
                    if scan.is_none() {
                        let local = local.as_ref().ok_or(Fault::UnknownIdentity)?;
                        let current = disk::inspect(v, local, &dir)?;
                        if current.pin.model.to_string() != model.id
                            || current.pin.content != model.content_id
                            || r.pin() != &current.pin
                        {
                            return Err(Fault::Changed);
                        }
                        if !current.intact() {
                            break;
                        }
                        scan = Some(current);
                    }
                    contributes |= checked.insert(hash.to_owned());
                    if pinned_entry(&r.manifest().data, item, candidate) {
                        contributes |= pinned.insert(hash.to_owned());
                    }
                }
            }
            // Keep at most two supporting scans per candidate regardless of duplicates.
            if contributes {
                evidence.push((model.location, scan.ok_or(Fault::Changed)?));
            }
        }
        Ok(HelperMatches {
            generation,
            profile: local.as_ref().map(Directory::identity),
            evidence,
            checked,
            pinned,
        })
    }

    pub fn helper_preview(&self) -> Result<Value> {
        self.helper_review(&self.open()?, || Ok(()))
            .map(|(plan, ())| plan)
    }

    pub(super) fn helper_review<T>(
        &self,
        v: &Vault,
        review_runtime: impl FnOnce() -> Result<T>,
    ) -> Result<(Value, T)> {
        let mut plan = records::parse(include_bytes!("../../../../data/helpers.json"))
            .map_err(|_| Fault::Invalid)?;
        let candidates = plan
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Invalid)?;
        let matches = self.scan_helpers(v, candidates)?;
        // Inspect the runtime after hashing weights, then recheck the supporting snapshots.
        let runtime = review_runtime()?;
        let free = v.staging.available()?.1;
        v.unchanged()?;
        for c in candidates {
            let hash = c
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            let present = matches.checked.contains(hash);
            let matched = matches.pinned.contains(hash);
            let preview = json!([
                "rlq",
                "save",
                c.get("repo"),
                "--revision",
                c.get("revision"),
                "--variant",
                c.get("path"),
                "--dry-run"
            ]);
            let n = c
                .get("weight_bytes")
                .and_then(Value::as_u64)
                .ok_or(Fault::Invalid)?;
            let (recovery, index) = disk::protection(&[n])?;
            let fields = c.as_object_mut().ok_or(Fault::Invalid)?;
            fields.insert(
                "minimum_repair_bytes".into(),
                json!(recovery.checked_add(index).ok_or(Fault::Invalid)?),
            );
            fields.insert("weight_verified_locally".into(), json!(present));
            fields.insert("pinned_entry_verified".into(), json!(matched));
            let required = pack::transfer_peak(n, n, 1)?
                .checked_add(2 << 30)
                .ok_or(Fault::Invalid)?;
            fields.insert("minimum_free_bytes".into(), json!(required));
            fields.insert(
                "minimum_shortfall_bytes".into(),
                json!(required.saturating_sub(free)),
            );
            if !matched && cfg!(feature = "https") {
                fields.insert("save_preview".into(), preview);
            }
            fields.insert("qualified".into(), json!(false));
        }
        matches.verify(self, v)?;
        Ok((
            json!({"inventory":plan,"free_bytes":free,"suite_sha256":records::digest(include_bytes!("../../../../evals/ask/v1.yaml")),"required_consecutive_cpu_runs":3,"refresh_required":true,"selected":null}),
            runtime,
        ))
    }
}

#[cfg(feature = "https")]
pub enum AskConsent<'a> {
    Preview,
    ExplicitTarget,
    Review(&'a dyn Fn(&Value) -> Result<()>),
}
#[cfg(feature = "https")]
pub struct AskScope<'a> {
    pub inventory: bool,
    pub log: bool,
    pub job: Option<&'a str>,
    pub cached_save: Option<&'a str>,
    pub destination: Option<&'a str>,
    pub source: Option<&'a str>,
}

#[cfg(feature = "https")]
impl Context {
    pub fn helper_scope(&self, permissions: AskScope<'_>) -> Result<Look> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        let scope = Look::new(self.home.clone(), self.vault.clone(), permissions.inventory)?
            .bind_helper()?
            .with_previews(permissions.log, permissions.destination, permissions.source)?
            .select_job(permissions.job)?
            .select_save(permissions.cached_save)?;
        scope.verify_scope()?;
        Ok(scope)
    }
    pub fn local_ask(
        &self,
        provider: &str,
        model: &str,
        recipient: &str,
        permissions: AskScope<'_>,
        prompt: &str,
        consent: AskConsent<'_>,
    ) -> Result<Value> {
        use crate::brain::{Provider, dialogue};
        use rlq_source::local_chat::exchange;
        let (brain, endpoint) = match (provider, recipient) {
            ("ollama", "127.0.0.1:11434") => (Provider::Ollama, "http://127.0.0.1:11434/api/ps"),
            ("lmstudio", "127.0.0.1:1234") => {
                (Provider::LmStudio, "http://127.0.0.1:1234/api/v1/models")
            }
            _ => return Err(Fault::Restricted),
        };
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        brain.request(model, &Value::Null)?;
        let inventory = permissions.inventory;
        let scope = self.helper_scope(permissions)?;
        let permitted = scope
            .helper_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect::<Vec<_>>();
        let mut out = json!({"permitted":permitted,"provider":provider,"model":model,"recipient":recipient,"inventory":inventory,"disclosed":false,"execution":false,"qualified":false,"untrusted":true});
        if matches!(consent, AskConsent::Preview) {
            return Ok(out);
        }
        if self.offline {
            return Err(Fault::Offline);
        }
        if let AskConsent::Review(review) = consent {
            review(&out)?;
            scope.verify_scope()?;
        }
        let mut inspections = vec![];
        let verify = || scope.verify_scope().map_err(|_| Fault::Changed);
        let mut identity = None;
        let mut verify_provider = || -> Result<Option<std::num::NonZeroU32>> {
            verify()?;
            let raw = exchange(endpoint, None).map_err(|_| Fault::Offline)?;
            let doc = records::parse(&raw).map_err(|_| Fault::Invalid)?;
            let current = loaded_selection(provider, model, &doc)?;
            if identity.get_or_insert_with(|| current.clone()) != &current {
                return Err(Fault::Changed);
            }
            verify()?;
            Ok(current.1)
        };
        let reply = dialogue(
            &scope,
            brain,
            model,
            prompt,
            |mut request| {
                // An omitted num_ctx can cause Ollama to reload a small
                // resident model with its larger service-wide default.
                if let Some(context) = verify_provider()? {
                    request
                        .body
                        .get_mut("options")
                        .and_then(Value::as_object_mut)
                        .ok_or(Fault::Invalid)?
                        .insert("num_ctx".into(), json!(context));
                }
                let bytes =
                    exchange(request.endpoint, Some(&request.body)).map_err(|_| Fault::Offline)?;
                verify_provider()?;
                Ok(bytes)
            },
            &mut inspections,
        )?;
        verify()?;
        let fields = out.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("disclosed".into(), json!(true));
        fields.insert("execution".into(), json!(true));
        crate::brain::finish_dialogue(out, inspections, reply)
    }
}

#[cfg(feature = "https")]
pub(super) use crate::brain::remote;
#[cfg(feature = "https")]
pub(super) fn loaded(provider: &str, model: &str, doc: &Value) -> Result<String> {
    loaded_selection(provider, model, doc).map(|(identity, _)| identity)
}

#[cfg(feature = "https")]
fn loaded_selection(
    provider: &str,
    model: &str,
    doc: &Value,
) -> Result<(String, Option<std::num::NonZeroU32>)> {
    if remote(doc) || doc.get("error").is_some() || !matches!(provider, "ollama" | "lmstudio") {
        return Err(Fault::Restricted);
    }
    let mut found = None;
    for item in doc
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
    {
        if item.get("error").is_some() {
            return Err(Fault::Restricted);
        }
        let identity = if provider == "ollama" {
            let selected = item.get("model").and_then(Value::as_str) == Some(model);
            if item
                .get("name")
                .is_some_and(|name| (name.as_str() == Some(model)) != selected)
            {
                return Err(Fault::Restricted);
            }
            if !selected {
                continue;
            }
            item.get("digest")
                .and_then(Value::as_str)
                .filter(|s| {
                    s.len() == 64
                        && s.bytes().all(|b| b.is_ascii_hexdigit())
                        && item
                            .get("size")
                            .and_then(Value::as_u64)
                            .is_some_and(|n| n > 0)
                })
                .ok_or(Fault::Restricted)?
        } else {
            let mut instances = item
                .get("loaded_instances")
                .and_then(Value::as_array)
                .ok_or(Fault::Invalid)?
                .iter()
                .filter(|v| v.get("id").and_then(Value::as_str) == Some(model));
            if instances.next().is_none() {
                // A second model key must not alias a loaded instance ID.
                if item.get("key").and_then(Value::as_str) == Some(model) {
                    return Err(Fault::Restricted);
                }
                continue;
            }
            if instances.next().is_some() || item.get("type").and_then(Value::as_str) != Some("llm")
            {
                return Err(Fault::Restricted);
            }
            item.get("key")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(Fault::Restricted)?
        };
        let context = if provider == "ollama" {
            item.get("context_length")
                .map(|value| {
                    value
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .and_then(std::num::NonZeroU32::new)
                        .ok_or(Fault::Restricted)
                })
                .transpose()?
        } else {
            None
        };
        if found.replace((identity.to_owned(), context)).is_some() {
            return Err(Fault::Restricted);
        }
    }
    found.ok_or(Fault::Restricted)
}

#[test]
fn archive_or_unrelated_entry_cannot_satisfy_helper_pin() -> Result<()> {
    let catalog = records::parse(include_bytes!("../../../../data/helpers.json"))
        .map_err(|_| Fault::Invalid)?;
    let candidate = catalog.pointer("/candidates/0").ok_or(Fault::Invalid)?;
    let name = candidate
        .get("path")
        .and_then(Value::as_str)
        .ok_or(Fault::Invalid)?;
    let entry = format!("files/{name}");
    let manifest = json!({"variant":{"purpose":"ready","entry":entry},
        "source":{"kind":"huggingface","repo":candidate.get("repo"),"revision":candidate.get("revision")},
        "capabilities":{"chat":"unknown"}});
    let file = json!({"path":entry,"role":"weights","matched_publisher":true,
        "publisher_hash":{"algorithm":"sha256","value":candidate.get("sha256")},
        "sha256":candidate.get("sha256"),"size":candidate.get("weight_bytes")});
    assert!(pinned_entry(&manifest, &file, candidate));
    for (field, value) in [
        ("/variant/purpose", json!("archive")),
        ("/variant/entry", json!("files/other.gguf")),
        ("/source/kind", json!("folder")),
        ("/source/kind", Value::Null),
        ("/source/repo", json!("another/source")),
        ("/source/revision", json!("main")),
        ("/capabilities/chat", json!("incomplete")),
    ] {
        let mut other = manifest.clone();
        *other.pointer_mut(field).ok_or(Fault::Invalid)? = value;
        assert!(!pinned_entry(&other, &file, candidate));
    }
    for (field, value) in [
        ("/path", json!("files/extra")),
        ("/role", json!("optional")),
        ("/matched_publisher", json!(false)),
        ("/publisher_hash/algorithm", json!("other")),
        ("/publisher_hash/value", json!("unknown")),
        ("/size", json!(1)),
        ("/sha256", json!("other")),
    ] {
        let mut other = file.clone();
        *other.pointer_mut(field).ok_or(Fault::Invalid)? = value;
        assert!(!pinned_entry(&manifest, &other, candidate));
    }
    Ok(())
}

#[test]
fn helper_presence_expires_with_local_trust_or_vault_changes() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(Uuid::now_v7().to_string());
    let home = root.join("home");
    let source = root.join("source");
    std::fs::create_dir_all(&source).map_err(|_| Fault::Storage)?;
    std::fs::write(source.join("inert.bin"), b"test").map_err(|_| Fault::Storage)?;
    let cx = Context::new(home.clone(), root.join("vault"), true)?;
    for input in [
        Input::Create {
            name: "demo".into(),
        },
        Input::Add {
            source: source.to_str().ok_or(Fault::Invalid)?.into(),
            name: "fixture".into(),
            kind: "folder".into(),
            item: None,
        },
    ] {
        let plan = cx.plan(input.clone())?;
        cx.apply(&input, &plan, crate::Approval::script(&plan), |_| {})?;
    }
    let hash = records::digest(b"test");
    let candidates = [json!({"sha256":hash,"weight_bytes":4})];
    let v = cx.open()?;
    let review = cx.scan_helpers(&v, &candidates)?;
    assert!(review.checked.contains(&hash) && !review.pinned.contains(&hash));
    review.verify(&cx, &v)?;
    let models = cx.list()?;
    let [model] = models.as_slice() else {
        return Err(Fault::Invalid);
    };
    let pin = home.join(format!("{}-{}.pin", v.id, model.id));
    let revoked = root.join("revoked");
    let old = root.join("old-profile");
    assert_eq!(
        cx.helper_review(&v, || {
            std::fs::rename(&home, &old).map_err(|_| Fault::Storage)?;
            Ok(())
        }),
        Err(Fault::Changed)
    );
    let other = Directory::absolute(&root)?.mkdir("home")?;
    let (_, scan) = review.evidence.first().ok_or(Fault::Missing)?;
    other.remember(&scan.pin)?;
    assert_eq!(review.verify(&cx, &v), Err(Fault::Changed));
    std::fs::rename(&home, root.join("duplicate")).map_err(|_| Fault::Storage)?;
    std::fs::rename(&old, &home).map_err(|_| Fault::Storage)?;
    std::fs::rename(&pin, &revoked).map_err(|_| Fault::Storage)?;
    assert!(review.verify(&cx, &v).is_err());
    std::fs::rename(&revoked, &pin).map_err(|_| Fault::Storage)?;
    review.verify(&cx, &v)?;
    let local = cx.local(false)?.ok_or(Fault::Missing)?;
    drop(v.writer(local.local_id(false)?)?);
    assert!(review.verify(&cx, &v).is_err());
    let fresh = cx.scan_helpers(&v, &candidates)?;
    let weight = root
        .join("vault/models")
        .join(&model.location)
        .join("files/inert.bin");
    std::fs::write(weight, b"edit").map_err(|_| Fault::Storage)?;
    assert!(fresh.verify(&cx, &v).is_err());
    assert!(cx.scan_helpers(&v, &candidates)?.checked.is_empty());
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
