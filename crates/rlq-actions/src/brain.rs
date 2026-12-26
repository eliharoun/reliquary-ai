//! Bounded provider loop. No execution, filesystem or approval capability.
#[cfg(unix)]
use crate::clean_field;
use crate::{Fault, Result, reply_schema, translate};
#[cfg(any(test, unix))]
use crate::{Reply, parse_reply};
use serde_json::{Value, json};

pub enum Provider {
    Ollama,
    LmStudio,
}
pub struct Request {
    pub endpoint: &'static str,
    pub body: Value,
}
impl Provider {
    #[cfg(any(test, unix))]
    fn decode(&self, doc: &Value) -> Result<Reply> {
        if doc.get("error").is_some() {
            return Err(Fault::Invalid);
        }
        let message = match self {
            Provider::Ollama => {
                if doc.get("done") != Some(&Value::Bool(true))
                    || doc.get("done_reason").is_some_and(|v| v != "stop")
                {
                    return Err(Fault::Invalid);
                }
                doc.get("message")
            }
            Provider::LmStudio => {
                let [one] = doc
                    .get("choices")
                    .and_then(Value::as_array)
                    .ok_or(Fault::Invalid)?
                    .as_slice()
                else {
                    return Err(Fault::Invalid);
                };
                if one.get("finish_reason").and_then(Value::as_str) != Some("stop") {
                    return Err(Fault::Invalid);
                }
                one.get("message")
            }
        }
        .ok_or(Fault::Invalid)?;
        if message.get("role").and_then(Value::as_str) != Some("assistant")
            || ["tool_calls", "function_call", "refusal"]
                .iter()
                .any(|k| message.get(*k).is_some_and(|v| !v.is_null()))
        {
            return Err(Fault::Restricted);
        }
        parse_reply(
            message
                .get("content")
                .and_then(Value::as_str)
                .ok_or(Fault::Invalid)?
                .as_bytes(),
        )
    }
    pub fn request(&self, model: &str, context: &Value) -> Result<Request> {
        if model.is_empty()
            || model.len() > 128
            || model.to_ascii_lowercase().contains("cloud")
            || model.contains("..")
            || !model
                .split('/')
                .all(|part| part.starts_with(|c: char| c.is_ascii_alphanumeric()))
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-:/".contains(&c))
        {
            return Err(Fault::Invalid);
        }
        let messages = json!([{"role":"system","content":translate("ask-instruction").ok_or(Fault::Invalid)?},{"role":"user","content":context.to_string()}]);
        let schema = reply_schema();
        Ok(match self {
            Self::Ollama => Request {
                endpoint: "http://127.0.0.1:11434/api/chat",
                body: json!({"model":model,"messages":messages,"stream":false,"format":schema,"options":{"temperature":0}}),
            },
            Self::LmStudio => Request {
                endpoint: "http://127.0.0.1:1234/v1/chat/completions",
                body: json!({"model":model,"messages":messages,"stream":false,"temperature":0,"response_format":{"type":"json_schema","json_schema":{"name":"reply","strict":true,"schema":schema}}}),
            },
        })
    }
}
#[cfg(unix)]
pub fn ask(
    scope: &crate::Look,
    provider: Provider,
    model: &str,
    prompt: &str,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
) -> Result<Reply> {
    dialogue(
        scope,
        provider,
        model,
        prompt,
        &mut exchange,
        &mut Vec::new(),
    )?
    .ok_or(Fault::Restricted)
}
#[cfg(unix)]
pub(crate) fn dialogue(
    scope: &crate::Look,
    provider: Provider,
    model: &str,
    prompt: &str,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
    inspections: &mut Vec<Value>,
) -> Result<Option<Reply>> {
    let mut trace = Trace::default();
    let reply = run(scope, provider, model, prompt, &mut exchange, &mut trace)?;
    *inspections = trace.inspections;
    Ok(reply)
}
#[cfg(unix)]
pub mod evaluation;

#[cfg(unix)]
#[derive(Default)]
struct Trace<'a> {
    fixture: Option<evaluation::Binding<'a>>,
    inspections: Vec<Value>,
    steps: u8,
    rejections: Vec<Fault>,
    inputs: Vec<Value>,
}
#[cfg(unix)]
fn run(
    scope: &crate::Look,
    provider: Provider,
    model: &str,
    prompt: &str,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
    trace: &mut Trace<'_>,
) -> Result<Option<Reply>> {
    run_dialogue(scope, prompt, trace, |context| {
        let raw = exchange(provider.request(model, context)?)?;
        Ok(crate::strict_object(&raw).and_then(|doc| provider.decode(&doc)))
    })
}

#[cfg(unix)]
pub(crate) const MAX_TURNS: u8 = 6;

#[cfg(all(unix, feature = "https"))]
pub(crate) fn external_dialogue(
    scope: &crate::Look,
    prompt: &str,
    mut exchange: impl FnMut(&Value) -> Result<Vec<u8>>,
) -> Result<(Option<Reply>, Vec<Value>)> {
    let mut trace = Trace::default();
    let reply = run_dialogue(scope, prompt, &mut trace, |context| {
        let raw = exchange(context)?;
        Ok(parse_reply(&raw))
    })?;
    Ok((reply, trace.inspections))
}

// The outer result covers transport, scope and consent failures. Only a
// malformed model reply in the inner result can consume the single retry.
#[cfg(unix)]
fn run_dialogue(
    scope: &crate::Look,
    prompt: &str,
    trace: &mut Trace<'_>,
    mut generate: impl FnMut(&Value) -> Result<Result<Reply>>,
) -> Result<Option<Reply>> {
    let tools = scope
        .helper_specs()
        .into_iter()
        .filter(|s| trace.fixture.as_ref().is_none_or(|b| b.permits(s.name)))
        .map(|s| json!({"action":s.name,"description":translate(s.description),"input":s.schema}))
        .collect::<Vec<_>>();
    let prompt = clean_field(prompt);
    if prompt.trim().is_empty() {
        return Err(Fault::Invalid);
    }
    let mut observations = vec![];
    let mut retried = false;
    for _ in 0..MAX_TURNS {
        let mut context = json!({"request":prompt,"permitted":tools,"observations":observations});
        if let Some(binding) = &trace.fixture {
            context
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("state".into(), binding.state.clone());
        }
        trace.steps += 1;
        let result = generate(&context)?.and_then(|reply| match reply {
            Reply::Action { action, input } => {
                if !tools
                    .iter()
                    .any(|t| t.get("action").and_then(Value::as_str) == Some(&action))
                {
                    return Err(Fault::Restricted);
                }
                let raw = Value::Object(input);
                let mut value = match &trace.fixture {
                    Some(binding) => binding.inspect(scope, &action, &raw)?,
                    None => scope.helper_call(&action, raw.clone())?,
                };
                trace.inputs.push(raw);
                trace
                    .inspections
                    .push(json!({"action":action,"result":value}));
                if let Some(fields) = value.as_object_mut() {
                    fields.remove("plan_id");
                }

                observations
                    .push(json!({"action":action,"result":clean_field(&value.to_string())}));
                Ok(None)
            }
            other => Ok(Some(other)),
        });
        match result {
            Ok(Some(reply)) => return Ok(Some(reply)),
            Ok(None) => (),
            Err(e @ (Fault::Invalid | Fault::Restricted)) if !retried => {
                trace.rejections.push(e);
                retried = true;
                observations.push(json!({"error":"INVALID_RESPONSE"}));
            }
            Err(e) => {
                trace.rejections.push(e.clone());
                return Err(e);
            }
        }
    }
    Ok(None)
}
#[test]
fn reject_incomplete_or_ambiguous_envelopes() {
    let mut message = json!({"role":"assistant","content":r#"{"answer":"ok"}"#});
    let choice = json!({"finish_reason":"stop","message":message});
    assert!(
        Provider::LmStudio
            .decode(&json!({"choices":[choice]}))
            .is_ok()
    );
    assert!(
        Provider::LmStudio
            .decode(&json!({"choices":[choice,choice]}))
            .is_err()
    );
    assert!(
        Provider::LmStudio
            .decode(&json!({"choices":[{"finish_reason":"length","message":message}]}))
            .is_err()
    );
    assert!(
        Provider::Ollama
            .decode(&json!({"done":false,"message":message}))
            .is_err()
    );
    if let Some(obj) = message.as_object_mut() {
        obj.insert("tool_calls".into(), json!([{}]));
    }
    assert!(
        Provider::Ollama
            .decode(&json!({"done":true,"message":message}))
            .is_err()
    );
}
