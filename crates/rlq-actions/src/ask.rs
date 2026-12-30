//! Model text can request a permitted inspection, never authorise an effect.
use crate::{Fault, Result};
use rlq_engine::chat::has_reasoning_marker;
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
/// Terminal control codes, explicit directional formatting and line separators.
/// Callers render escapes for display, strip prose or reject changed arguments.
pub fn is_display_control(c: char) -> bool {
    c.is_control()
        || matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' |
        '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

const FIELD_LIMIT: usize = 2000;

pub fn clean_field(s: &str) -> String {
    s.chars()
        .filter(|&c| !is_display_control(c))
        .take(FIELD_LIMIT)
        .collect()
}
/// Keep the helper capability set independent of future MCP additions.
pub fn helper_tool(action: &str) -> bool {
    matches!(
        action,
        "list_models"
            | "list_drives"
            | "plan_set"
            | "check_fit"
            | "plan_check"
            | "plan_remove"
            | "plan_shrink"
            | "plan_copy"
            | "plan_add"
            | "get_log"
            | "get_job"
            | "plan_save"
    )
}
fn reply_prose(mut text: String) -> Result<String> {
    // The decoded string is bounded by strict_object. Removing controls can
    // join a split marker, and truncation can hide a closing marker entirely.
    text.retain(|c| !is_display_control(c));
    if has_reasoning_marker(&text) {
        return Err(Fault::Invalid);
    }
    if let Some((end, _)) = text.char_indices().nth(FIELD_LIMIT) {
        text.truncate(end);
    }
    if text.trim().is_empty() {
        return Err(Fault::Invalid);
    }
    Ok(text)
}

pub fn parse_reply(raw: &[u8]) -> Result<Reply> {
    validate_reply(decode_reply(raw)?)
}

pub(super) fn decode_reply(raw: &[u8]) -> Result<Reply> {
    serde_json::from_value(strict_object(raw)?).map_err(|_| Fault::Invalid)
}

pub(super) fn validate_reply(reply: Reply) -> Result<Reply> {
    match reply {
        Reply::Action { action, input } => {
            if !helper_tool(&action)
                || input.len() > 4
                || input.iter().any(|(key, v)| {
                    !(v.is_u64()
                        || v.as_str().is_some_and(|s| {
                            s.len()
                                <= (if action == "plan_save" && key == "repo" {
                                    257
                                } else {
                                    128
                                })
                                && !s.chars().any(is_display_control)
                                && !has_reasoning_marker(s)
                        }))
                })
            {
                return Err(Fault::Restricted);
            }
            let fields = match action.as_str() {
                "list_models" | "list_drives" | "plan_add" | "get_log" => input.is_empty(),
                "get_job" => {
                    input.len() == 1 && input.get("job").and_then(Value::as_str) == Some("current")
                }
                "plan_save" => {
                    #[cfg(feature = "https")]
                    {
                        input
                            .get("repo")
                            .and_then(Value::as_str)
                            .is_some_and(rlq_source::hub::valid_repo)
                            && input
                                .keys()
                                .all(|k| matches!(k.as_str(), "repo" | "variant"))
                            && input.get("variant").is_none_or(|v| v == "original")
                    }
                    #[cfg(not(feature = "https"))]
                    {
                        false
                    }
                }
                "plan_set" => {
                    input.len() == 2
                        && ["size", "uses"]
                            .iter()
                            .all(|k| input.get(*k).is_some_and(Value::is_string))
                }
                _ => {
                    let valid_id = input
                        .get("model_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| rlq_vault::records::id(id).is_ok());
                    valid_id
                        && if action == "check_fit" {
                            input.get("on").is_some_and(Value::is_string)
                                && input.get("context").is_none_or(Value::is_u64)
                                && input
                                    .keys()
                                    .all(|k| matches!(k.as_str(), "on" | "context" | "model_id"))
                        } else {
                            input.len() == 1
                        }
                }
            };
            if !fields {
                return Err(Fault::Invalid);
            }
            Ok(Reply::Action { action, input })
        }
        Reply::Answer { answer } => Ok(Reply::Answer {
            answer: reply_prose(answer)?,
        }),
        Reply::Question { question } => Ok(Reply::Question {
            question: reply_prose(question)?,
        }),
    }
}
pub fn reply_schema() -> Value {
    json!(schemars::schema_for!(Reply))
}
pub fn ask_status(prompt: &str, provider: Option<&str>) -> Result<Value> {
    if clean_field(prompt).trim().is_empty() {
        return Err(Fault::Invalid);
    }
    provider_status(provider.unwrap_or("vault"))
}

pub(crate) fn provider_status(provider: &str) -> Result<Value> {
    if !matches!(
        provider,
        "vault" | "ollama" | "lmstudio" | "claude" | "codex"
    ) {
        return Err(Fault::Invalid);
    }
    Ok(
        json!({"provider":provider,"qualified":false,"execution":false,"disclosed":false,"alternatives":["ollama","lmstudio"]}),
    )
}
#[test]
fn f30_strict_output() {
    for raw in [
        r#"{"action":"plan_copy","input":{"model_id":"019246fc-8dd0-7a40-8c0e-b878580cd080","drive":"/outside"}}"#,
        r#"{"action":"plan_shrink","input":{"model_id":"019246fc-8dd0-7a40-8c0e-b878580cd080","execute":1}}"#,
        r#"{"action":"plan_add","input":{"source":"../outside"}}"#,
        r#"{"action":"get_log","input":{"vault":"all"}}"#,
        r#"{"action":"apply_plan","input":{}}"#,
        r#"{"action":"plan_check","input":{"model_id":"../other"}}"#,
        r#"{"action":"list_models","input":{"level":"full"}}"#,
        r#"{"action":"plan_remove","input":{"model_id":"019246fc-8dd0-7a40-8c0e-b878580cd080","now":1}}"#,
        r#"{"answer":"ok","question":"ok"}"#,
        r#"{"answer":"ok","answer":"bad"}"#,
        r#"{"action":"list_models","input":{"nested":{}}}"#,
        r#"{"question":"test","confirm":true}"#,
    ] {
        assert!(parse_reply(raw.as_bytes()).is_err());
    }
    assert_eq!(clean_field(&"x".repeat(2500)).len(), 2000);
}

#[test]
fn helper_rejects_reasoning_before_display_or_inspection() -> Result<()> {
    for raw in [
        r#"{"answer":"hidden\u003c\/ThInK\u003evisible"}"#,
        r#"{"question":"visible <rea\u202esoning>hidden"}"#,
        r#"{"answer":"hidden</ana\nlysis>visible"}"#,
    ] {
        assert!(matches!(parse_reply(raw.as_bytes()), Err(Fault::Invalid)));
    }
    let visible = "é".repeat(2000);
    let hidden = format!("{visible}hidden</think>");
    for raw in [json!({"answer":hidden}), json!({"question":hidden})] {
        assert!(matches!(
            parse_reply(raw.to_string().as_bytes()),
            Err(Fault::Invalid)
        ));
    }
    let action = br#"{"action":"plan_set","input":{"size":"4GB","uses":"\u003cthink>hidden"}}"#;
    assert!(matches!(parse_reply(action), Err(Fault::Restricted)));
    let raw = json!({"answer":format!("\n{visible}extra")}).to_string();
    assert!(matches!(parse_reply(raw.as_bytes())?, Reply::Answer { answer } if answer == visible));
    Ok(())
}

#[test]
fn helper_controls_are_removed_from_prose_and_rejected_in_arguments() -> Result<()> {
    for c in [
        '\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202e}', '\u{2066}',
        '\u{2069}', '\n', '\u{85}',
    ] {
        let prose = format!("模型{c}é");
        assert_eq!(clean_field(&prose), "模型é");
        assert!(ask_status(&c.to_string(), Some("ollama")).is_err());
        let raw = json!({"question":prose}).to_string();
        assert!(
            matches!(parse_reply(raw.as_bytes())?,Reply::Question{question} if question=="模型é")
        );
        let request =
            json!({"action":"plan_set","input":{"size":format!("4{c}GB"),"uses":"coding"}});
        assert!(matches!(
            parse_reply(request.to_string().as_bytes()),
            Err(Fault::Restricted)
        ));
    }
    assert_eq!(clean_field(&"🤝".repeat(2001)).chars().count(), 2000);
    Ok(())
}
