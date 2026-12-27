//! Translate only the tool-disabled Claude Code 2.1.153 and 2.1.358 Messages envelopes.
//! The gateway authenticates the route and model first, then revalidates the result.
use super::Denied::{self, Unsupported};
use serde_json::Value;

fn text(input: &mut Value) -> Result<(), Denied> {
    let blocks = input.as_array().ok_or(Unsupported)?;
    if !(1..=1024).contains(&blocks.len()) {
        return Err(Unsupported);
    }
    let mut result = String::new();
    for block in blocks {
        let object = block.as_object().ok_or(Unsupported)?;
        if object.len() != 2 || object.get("type").and_then(Value::as_str) != Some("text") {
            return Err(Unsupported);
        }
        let part = object
            .get("text")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(Unsupported)?;
        if !result.is_empty() {
            result.push_str("\n\n");
        }
        result.push_str(part);
    }
    *input = Value::String(result);
    Ok(())
}

pub(super) fn normalize(data: &mut Value) -> Result<(), Denied> {
    let fields = data.as_object_mut().ok_or(Unsupported)?;
    if fields.len() != 7
        || !fields
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        || !fields
            .get("metadata")
            .and_then(Value::as_object)
            .is_some_and(|m| {
                m.len() == 1
                    && m.get("user_id")
                        .and_then(Value::as_str)
                        .is_some_and(|s| (1..=4096).contains(&s.len()))
            })
        || fields.get("stream").and_then(Value::as_bool) != Some(true)
        || !fields
            .get("max_tokens")
            .and_then(Value::as_u64)
            .is_some_and(|n| (1..=8192).contains(&n))
    {
        return Err(Unsupported);
    }
    fields.remove("tools");
    fields.remove("metadata");
    text(fields.get_mut("system").ok_or(Unsupported)?)?;
    let messages = fields
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .ok_or(Unsupported)?;
    if !(1..=1024).contains(&messages.len()) {
        return Err(Unsupported);
    }
    // The 2.1.358 single-print client appends environment details in a
    // separate message. Discard the whole trailer. Never promote its text
    // to a system instruction or forward it as part of the user prompt.
    if let [user, trailer] = messages.as_slice()
        && user.get("role").and_then(Value::as_str) == Some("user")
        && trailer.get("role").and_then(Value::as_str) == Some("system")
        && trailer.as_object().is_some_and(|m| m.len() == 2)
        && trailer
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|s| {
                s.len() <= 16384
                    && s.strip_prefix("# Environment\n")
                        .is_some_and(|rest| !rest.trim().is_empty())
            })
    {
        messages.pop();
    }
    for msg in messages {
        if !matches!(
            msg.get("role").and_then(Value::as_str),
            Some("user" | "assistant")
        ) {
            return Err(Unsupported);
        }
        text(msg.get_mut("content").ok_or(Unsupported)?)?;
    }
    Ok(())
}

#[test]
fn scoped_text_translation() -> Result<(), Denied> {
    use serde_json::json;
    let gateway = super::Gateway::new(8642, "demo")?;
    let key = gateway.private_key().ok_or(Denied::Entropy)?;
    let headers = [
        ("host", "localhost:8642"),
        ("X-Api-Key", key),
        ("Content-Type", "application/json"),
    ];
    let path = "/v1/messages?beta=true";
    let routes = ["/v1/messages"];
    let doc = json!({"model":"demo","tools":[],"metadata":{"user_id":"private"},"max_tokens":2048,
        "stream":true,"system":[{"type":"text","text":"sys"}],
        "messages":[{"role":"user","content":[{"type":"text","text":"one"},{"type":"text","text":"two"}]}]});
    let call = |target: &str, data: &Value| {
        gateway.validate(
            "POST",
            target,
            &headers,
            data.to_string().as_bytes(),
            &routes,
        )
    };
    let request = call(path, &doc)?;
    assert_eq!(request.route, "/v1/messages");
    assert_eq!(
        request.body,
        Some(json!({"model":"demo","max_tokens":2048,"stream":true,
        "system":"sys","messages":[{"role":"user","content":"one\n\ntwo"}]}))
    );
    // 2.1.358 adds a trailing environment description outside the typed blocks.
    let mut with_environment = doc.clone();
    let messages = with_environment
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .ok_or(Unsupported)?;
    let trailer = json!({"role":"system","content":"# Environment\nprivate-machine-details"});
    messages.push(trailer.clone());
    assert_eq!(call(path, &with_environment)?.body, request.body);
    for bad in [
        json!({"role":"system","content":"other"}),
        json!({"role":"system","content":"# Environment\n"}),
        json!({"role":"system","content":format!("# Environment\n{}", "x".repeat(16384))}),
        json!({"role":"system","content":"# Environment\nprivate","extra":true}),
        json!({"role":"assistant","content":"# Environment\nprivate"}),
        json!({"role":"system","content":[{"type":"tool_use"}]}),
    ] {
        let mut changed = with_environment.clone();
        *changed.pointer_mut("/messages/1").ok_or(Unsupported)? = bad;
        assert!(call(path, &changed).is_err());
    }
    for bad in [
        json!([trailer]),
        json!([trailer, doc.pointer("/messages/0")]),
        json!([doc.pointer("/messages/0"), trailer, trailer]),
        json!([{"role":"assistant","content":[{"type":"text","text":"a"}]},trailer]),
    ] {
        let mut changed = with_environment.clone();
        *changed.get_mut("messages").ok_or(Unsupported)? = bad;
        assert!(call(path, &changed).is_err());
    }
    for target in [
        "/v1/messages",
        "/v1/messages?beta=true&x=1",
        "/v1/messages?beta=%74rue",
        "/v1/messages/count_tokens?beta=true",
    ] {
        assert!(call(target, &doc).is_err());
    }
    for (pointer, bad) in [
        ("/tools", json!([{"name":"read"}])),
        ("/metadata", json!({"user_id":"x","extra":1})),
        ("/metadata/user_id", json!("x".repeat(4097))),
        ("/model", json!("other")),
        ("/system", json!([])),
        (
            "/system/0",
            json!({"type":"text","text":"s","cache_control":{}}),
        ),
        ("/messages/0/role", json!("system")),
        ("/messages/0/content/1/type", json!("tool_result")),
        (
            "/messages/0/content",
            json!([{"type":"image","url":"file:///"}]),
        ),
        ("/messages/0/content/0/text", json!("")),
        ("/stream", json!(false)),
        ("/max_tokens", json!(8193)),
    ] {
        let mut changed = doc.clone();
        *changed.pointer_mut(pointer).ok_or(Unsupported)? = bad;
        assert!(call(path, &changed).is_err());
    }
    let bytes = doc.to_string();
    assert!(
        gateway
            .validate("POST", path, &headers, bytes.as_bytes(), &[])
            .is_err()
    );
    assert!(
        gateway
            .validate("POST", path, &[], bytes.as_bytes(), &routes)
            .is_err()
    );
    Ok(())
}
