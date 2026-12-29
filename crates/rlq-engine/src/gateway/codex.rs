//! Single-turn, text-only Codex 0.138.0 Responses requests.
use super::Denied::{self, Unsupported};
use serde_json::Value;

// SHA-256 of compact, sorted-key JSON. The installed client still declares
// update_plan, request_user_input and view_image with optional features off.
// None of these declarations may reach a model.
const DECLARATIONS: &str = "511e99b75b381d52524939d3e91c90edcd11cdc4feeb5b3a0247c1bb4ee04afb";

fn identifier(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    })
}

pub(super) fn normalize(data: &mut Value) -> Result<(), Denied> {
    let fields = data.as_object_mut().ok_or(Unsupported)?;
    if fields.len() != 12
        || !fields
            .get("client_metadata")
            .and_then(Value::as_object)
            .is_some_and(|obj| {
                obj.len() == 1 && obj.get("x-codex-installation-id").is_some_and(identifier)
            })
        || !fields.get("prompt_cache_key").is_some_and(identifier)
        || !fields
            .get("include")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        || !fields.get("reasoning").is_some_and(Value::is_null)
        || fields.get("parallel_tool_calls").and_then(Value::as_bool) != Some(false)
        || fields.get("tool_choice").and_then(Value::as_str) != Some("auto")
    {
        return Err(Unsupported);
    }
    let tools = fields
        .get("tools")
        .and_then(Value::as_array)
        .filter(|v| v.len() == 3)
        .ok_or(Unsupported)?;
    let sorted = serde_json::to_vec(tools).map_err(|_| Unsupported)?;
    if sorted.len() > 65536 || rlq_vault::records::digest(&sorted) != DECLARATIONS {
        return Err(Unsupported);
    }
    for key in [
        "client_metadata",
        "prompt_cache_key",
        "include",
        "reasoning",
        "parallel_tool_calls",
        "tool_choice",
        "tools",
    ] {
        fields.remove(key);
    }
    validate(data)
}

pub(super) fn validate(data: &Value) -> Result<(), Denied> {
    if data.as_object().map(|o| o.len()) != Some(5)
        || !data.get("model").is_some_and(Value::is_string)
        || data.get("store").and_then(Value::as_bool) != Some(false)
        || data.get("stream").and_then(Value::as_bool) != Some(true)
        || !data
            .get("instructions")
            .and_then(Value::as_str)
            .is_some_and(|s| (1..=131072).contains(&s.len()))
    {
        return Err(Unsupported);
    }
    let messages = data
        .get("input")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .ok_or(Unsupported)?;
    for (msg, role) in messages.iter().zip(["developer", "user", "user"]) {
        if msg.as_object().map(|o| o.len()) != Some(3)
            || msg.get("type").and_then(Value::as_str) != Some("message")
            || msg.get("role").and_then(Value::as_str) != Some(role)
        {
            return Err(Unsupported);
        }
        let blocks = msg
            .get("content")
            .and_then(Value::as_array)
            .filter(|a| (1..=16).contains(&a.len()))
            .ok_or(Unsupported)?;
        for block in blocks {
            if block.as_object().map(|o| o.len()) != Some(2)
                || block.get("type").and_then(Value::as_str) != Some("input_text")
                || block
                    .get("text")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err(Unsupported);
            }
        }
    }
    Ok(())
}

#[test]
fn no_default_access_or_nested_tools() -> Result<(), Denied> {
    use serde_json::json;
    let mut gateway = super::Gateway::new(8642, "demo")?;
    let path = "/v1/responses";
    let key = gateway.private_key().ok_or(Unsupported)?.to_owned();
    let headers = [
        ("host", "localhost:8642"),
        ("X-Api-Key", key.as_str()),
        ("Content-Type", "application/json"),
    ];
    let input = ["developer", "user", "user"].map(
        |role| json!({"type":"message","role":role,"content":[{"type":"input_text","text":"hi"}]}),
    );
    let doc =
        json!({"model":"demo","input":input,"instructions":"test","store":false,"stream":true});
    validate(&doc)?;
    let send = |g: &super::Gateway, d: &Value| {
        g.validate("POST", path, &headers, d.to_string().as_bytes(), &[path])
            .is_ok()
    };
    assert!(!send(&gateway, &doc));
    gateway.text_client = Some(super::TextClient::Codex);
    assert!(!send(&gateway, &doc));
    assert!(!send(&gateway, &json!({"model":"demo","input":"hello"})));
    for (pointer, value) in [
        ("/store", json!(true)),
        ("/stream", json!(false)),
        ("/instructions", json!({})),
        ("/input/0/role", json!("system")),
        ("/input/2/type", json!("function_call_output")),
        ("/input/2/content/0/type", json!("input_image")),
        (
            "/input/0/content/0",
            json!({"type":"input_text","text":"x","url":"file:///"}),
        ),
    ] {
        let mut bad = doc.clone();
        *bad.pointer_mut(pointer).ok_or(Unsupported)? = value;
        assert!(validate(&bad).is_err());
    }
    let mut changed = doc;
    let id = "00000000-0000-4000-8000-000000000000";
    let extra = json!({"client_metadata":{"x-codex-installation-id":id},"prompt_cache_key":id,"include":[],"reasoning":null,"tool_choice":"auto","parallel_tool_calls":false,"tools":[{},{},{}]});
    changed
        .as_object_mut()
        .ok_or(Unsupported)?
        .extend(extra.as_object().ok_or(Unsupported)?.clone());
    assert!(!send(&gateway, &changed));
    Ok(())
}
