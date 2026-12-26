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
            .and_then(|doc| {
                let path = match provider {
                    Provider::Ollama => "/message/content",
                    Provider::LmStudio => "/choices/0/message/content",
                };
                parse_reply(
                    doc.pointer(path)
                        .and_then(Value::as_str)
                        .ok_or(Fault::Invalid)?
                        .as_bytes(),
                )
            })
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
        Ok(json!({"message":{"content":reply.to_string()}})
            .to_string()
            .into_bytes())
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
    Ok(json!({"choices":[{"message":{"content":json!({"action":"list_models","input":{}}).to_string()}}]}).to_string().into_bytes())
 }).is_err());
    assert_eq!(n, 6);
    assert_eq!(cx.catalogue()?.history.len(), 1);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
