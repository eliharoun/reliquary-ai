#![forbid(unsafe_code)]
//! Bounded provider loop. No execution, filesystem or approval capability.
use rlq_actions::{Fault, Reply, Result, clean_field, parse_reply, reply_schema, translate};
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
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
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
    scope: &rlq_actions::Look,
    provider: Provider,
    model: &str,
    prompt: &str,
    mut exchange: impl FnMut(Request) -> Result<Vec<u8>>,
) -> Result<Reply> {
    let tools = scope
        .tools()
        .into_iter()
        .filter(|s| rlq_actions::helper_tool(s.name))
        .map(|s| json!({"action":s.name,"description":translate(s.description),"input":s.schema}))
        .collect::<Vec<_>>();
    let prompt = clean_field(prompt);
    if prompt.trim().is_empty() {
        return Err(Fault::Invalid);
    }
    let mut observations = vec![];
    let mut retried = false;
    for _ in 0..6 {
        let context = json!({"request":prompt,"permitted":tools,"observations":observations});
        let request = provider.request(model, &context)?;
        let response = exchange(request)?;
        let raw = rlq_actions::strict_object(&response);
        let result = raw
            .and_then(|doc| provider.decode(&doc))
            .and_then(|reply| match reply {
                Reply::Action { action, input } => {
                    let value = scope.call(&action, Value::Object(input))?;
                    observations
                        .push(json!({"action":action,"result":clean_field(&value.to_string())}));
                    Ok(None)
                }
                other => Ok(Some(other)),
            });
        match result {
            Ok(Some(reply)) => return Ok(reply),
            Ok(None) => (),
            Err(_) if !retried => {
                retried = true;
                observations.push(json!({"error":"INVALID_RESPONSE"}));
            }
            Err(e) => return Err(e),
        }
    }
    Err(Fault::Restricted)
}
#[test]
fn f30_local_request_contract() -> Result<()> {
    for p in [Provider::Ollama, Provider::LmStudio] {
        let r = p.request("demo", &json!({"request":"untrusted"}))?;
        assert!(r.endpoint.starts_with("http://127.0.0.1:"));
        assert_eq!(r.body.get("stream"), Some(&json!(false)));
        assert!(p.request("https://example.com", &json!({})).is_err());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn f30_bounded_retry_and_inspection() -> Result<()> {
    use rlq_actions::{Approval, Context, Input, Look};
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(format!("rlq-ask-{}", std::process::id()));
    std::fs::create_dir(&root).map_err(|_| Fault::Storage)?;
    let home = root.join("home");
    let vault = root.join("drive");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let input = Input::Create {
        name: "sample".into(),
    };
    let plan = cx.plan(input.clone())?;
    cx.apply(&input, &plan, Approval::script(&plan), |_| {})?;
    let look = Look::new(home, vault, true)?;
    let mut count = 0;
    let mut fake = |_: Request| -> Result<Vec<u8>> {
        count += 1;
        let reply = match count {
            1 => json!({"action":"apply_plan","input":{"approval":true}}),
            2 => json!({"action":"list_models","input":{}}),
            _ => json!({"answer":"ok"}),
        };
        Ok(
            json!({"done":true,"message":{"role":"assistant","content":reply.to_string()}})
                .to_string()
                .into_bytes(),
        )
    };
    assert!(matches!(
        ask(&look, Provider::Ollama, "demo", "hello", &mut fake)?,
        Reply::Answer { .. }
    ));
    assert_eq!(count, 3);
    let mut n = 0;
    assert!(
        ask(&look, Provider::Ollama, "demo", "hello", |_| {
            n += 1;
            Ok(vec![])
        })
        .is_err()
    );
    assert_eq!(n, 2);
    n = 0;
    assert!(ask(&look,Provider::LmStudio,"demo","hello",|_|{
    n+=1;
    Ok(json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":json!({"action":"list_models","input":{}}).to_string()}}]}).to_string().into_bytes())
 }).is_err());
    assert_eq!(n, 6);
    assert_eq!(cx.catalogue()?.history.len(), 1);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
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
