//! Model text can request a permitted inspection, never authorise an effect.
use crate::{Fault, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum Reply {
    Answer {
        answer: String,
    },
    Question {
        question: String,
    },
    Action {
        action: String,
        input: serde_json::Map<String, Value>,
    },
}
pub fn strict_object(raw: &[u8]) -> Result<Value> {
    if raw.len() > 65536 {
        return Err(Fault::Invalid);
    }
    rlq_vault::records::parse(raw).map_err(|_| Fault::Invalid)
}
pub fn clean_field(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(2000)
        .collect()
}
pub fn parse_reply(raw: &[u8]) -> Result<Reply> {
    let reply: Reply = serde_json::from_value(strict_object(raw)?).map_err(|_| Fault::Invalid)?;
    match reply {
        Reply::Action { action, input } => {
            if !matches!(
                action.as_str(),
                "list_models" | "list_drives" | "plan_set" | "check_fit"
            ) || input.len() > 4
                || input.values().any(|v| {
                    !(v.is_u64()
                        || v.as_str()
                            .is_some_and(|s| s.len() <= 128 && clean_field(s) == s))
                })
            {
                return Err(Fault::Restricted);
            }
            Ok(Reply::Action { action, input })
        }
        Reply::Answer { answer } if !clean_field(&answer).trim().is_empty() => Ok(Reply::Answer {
            answer: clean_field(&answer),
        }),
        Reply::Question { question } if !clean_field(&question).trim().is_empty() => {
            Ok(Reply::Question {
                question: clean_field(&question),
            })
        }
        _ => Err(Fault::Invalid),
    }
}
pub fn reply_schema() -> Value {
    json!(schemars::schema_for!(Reply))
}
pub fn ask_status(prompt: &str, provider: Option<&str>) -> Result<Value> {
    let provider = provider.unwrap_or("vault");
    if !matches!(
        provider,
        "vault" | "ollama" | "lmstudio" | "claude" | "codex"
    ) || clean_field(prompt).trim().is_empty()
    {
        return Err(Fault::Invalid);
    }
    Ok(
        json!({"provider":provider,"qualified":false,"execution":false,"disclosed":false,"alternatives":["ollama","lmstudio"]}),
    )
}
#[test]
fn f30_strict_output() {
    for raw in [
        r#"{"action":"apply_plan","input":{}}"#,
        r#"{"answer":"ok","question":"ok"}"#,
        r#"{"answer":"ok","answer":"bad"}"#,
        r#"{"action":"list_models","input":{"nested":{}}}"#,
        r#"{"question":"test","confirm":true}"#,
    ] {
        assert!(parse_reply(raw.as_bytes()).is_err());
    }
    assert_eq!(clean_field(&"x".repeat(2500)).len(), 2000);
}
