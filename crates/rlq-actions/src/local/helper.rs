use super::*;
use serde_json::{Value, json};
/// Embedded metadata never authorises installation or execution. Match locally
/// by verified bytes only, without exposing model names or private locations.
impl Context {
    pub fn helper_preview(&self) -> Result<Value> {
        let mut plan = records::parse(include_bytes!("../../../../data/helpers.json"))
            .map_err(|_| Fault::Invalid)?;
        let candidates = plan
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Invalid)?;
        let v = self.open()?;
        let mut checked = std::collections::BTreeSet::new();
        for model in self.list()?.into_iter().filter(|m| m.confirmed) {
            let (a, b) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(a)?.child(b)?;
            let (r, _) = disk::metadata(&v, &dir)?;
            let files = r
                .manifest()
                .data
                .get("files")
                .and_then(Value::as_array)
                .ok_or(Fault::Damage)?;
            for item in files {
                let hash = item
                    .get("sha256")
                    .and_then(Value::as_str)
                    .ok_or(Fault::Damage)?;
                if candidates.iter().any(|c| {
                    c.get("sha256").and_then(Value::as_str) == Some(hash)
                        && c.get("weight_bytes") == item.get("size")
                }) {
                    let (_, _, m, scan) = self.scan(&model.id)?;
                    if m.confirmed && scan.intact() && r.pin() == &scan.pin {
                        checked.insert(hash.to_owned());
                    }
                }
            }
        }
        v.unchanged()?;
        for c in candidates {
            let hash = c
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?;
            let present = checked.contains(hash);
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
            fields.insert("qualified".into(), json!(false));
        }
        Ok(
            json!({"inventory":plan,"suite_sha256":records::digest(include_bytes!("../../../../evals/ask/v1.yaml")),"required_consecutive_cpu_runs":3,"refresh_required":true,"selected":null}),
        )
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
        Look::new(self.home.clone(), self.vault.clone(), permissions.inventory)?
            .with_previews(permissions.log, permissions.destination, permissions.source)?
            .select_job(permissions.job)?
            .select_save(permissions.cached_save)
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
        let mut identity = None;
        let reply = dialogue(
            &scope,
            brain,
            model,
            prompt,
            |request| {
                let raw = exchange(endpoint, None).map_err(|_| Fault::Offline)?;
                let doc = records::parse(&raw).map_err(|_| Fault::Invalid)?;
                let current = loaded(provider, model, &doc)?;
                if identity.get_or_insert_with(|| current.clone()) != &current {
                    return Err(Fault::Changed);
                }
                let bytes =
                    exchange(request.endpoint, Some(&request.body)).map_err(|_| Fault::Offline)?;
                if let Ok(response) = crate::strict_object(&bytes)
                    && (response.get("model").and_then(Value::as_str) != Some(model)
                        || remote(&response))
                {
                    return Err(Fault::Restricted);
                }
                Ok(bytes)
            },
            &mut inspections,
        )?;
        let fields = out.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("disclosed".into(), json!(true));
        fields.insert("execution".into(), json!(true));
        fields.insert("inspections".into(), json!(inspections));
        fields.insert("step_limit".into(), json!(reply.is_none()));
        if reply.is_none() {
            fields.insert("next".into(), json!(["rlq list"]));
        }
        fields.insert("reply".into(), json!(reply));
        Ok(out)
    }
}

#[cfg(feature = "https")]
fn remote(item: &Value) -> bool {
    [
        "remote_host",
        "remote_model",
        "remote",
        "cloud",
        "remoteHost",
        "remoteModel",
    ]
    .iter()
    .any(|k| item.get(*k).is_some())
}
#[cfg(feature = "https")]
fn loaded(provider: &str, model: &str, doc: &Value) -> Result<String> {
    let mut found = None;
    for item in doc
        .get("models")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?
    {
        let identity = if provider == "ollama" {
            if item.get("model").and_then(Value::as_str) != Some(model) {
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
            let Some(instance) = instances.next() else {
                continue;
            };
            if instances.next().is_some()
                || remote(instance)
                || item.get("type").and_then(Value::as_str) != Some("llm")
            {
                return Err(Fault::Restricted);
            }
            item.get("key")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(Fault::Restricted)?
        };
        if remote(item) || found.replace(identity.to_owned()).is_some() {
            return Err(Fault::Restricted);
        }
    }
    found.ok_or(Fault::Restricted)
}
