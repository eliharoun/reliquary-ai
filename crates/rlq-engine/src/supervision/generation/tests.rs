use super::*;
use serde_json::json;

pub(in crate::supervision) fn fixture() -> Value {
    let answer = "2 4 6 8 10 12 14 16 18 20";
    let tokens = answer
        .split_inclusive(' ')
        .map(|s| json!({"token":s,"bytes":s.as_bytes(),"logprob":-0.1}))
        .collect::<Vec<_>>();
    json!({"model":"demo","object":"chat.completion","choices":[{
        "index":0,"message":{"role":"assistant","content":answer},"finish_reason":"stop",
        "logprobs":{"content":tokens}
    }],"usage":{"completion_tokens":10}})
}

pub(in crate::supervision) fn set(data: &mut Value, path: &str, key: &str, value: Value) {
    let Some(object) = data.pointer_mut(path).and_then(Value::as_object_mut) else {
        panic!("missing fixture path {path}")
    };
    object.insert(key.to_owned(), value);
}

#[test]
fn generated_and_correct_are_separate() {
    let mut data = fixture();
    let measure = |v: &Value| assess(v, "demo", Duration::from_secs(2));
    let Some(hit) = measure(&data) else { panic!() };
    assert_eq!(hit.visible_tokens(), 10);
    assert_eq!(hit.millitokens_per_second(), 5000);
    assert!(hit.passed());
    assert!(assess(&data, "other", Duration::from_secs(1)).is_none());
    assert!(assess(&data, "demo", Duration::ZERO).is_none());
    set(
        &mut data,
        "/choices/0/message",
        "content",
        json!("3 4 6 8 10 12 14 16 18 20"),
    );
    set(
        &mut data,
        "/choices/0/logprobs/content/0",
        "token",
        json!("3 "),
    );
    set(
        &mut data,
        "/choices/0/logprobs/content/0",
        "bytes",
        json!([51, 32]),
    );
    assert!(measure(&data).is_some_and(|m| !m.passed()));
}

#[test]
fn no_credit_for_ambiguous_or_incomplete_tokens() {
    for (path, replacement) in [
        ("/choices/0/finish_reason", json!("length")),
        ("/choices/0/message/role", json!("user")),
        (
            "/choices/0/message/content",
            json!("<think>2 4 6 8 10 12 14 16 18 20</think>"),
        ),
        ("/choices/0/logprobs/content/0/bytes", json!([51, 32])),
        ("/choices/0/logprobs/content/0/token", json!("3 ")),
        ("/choices/0/logprobs/content/0/logprob", json!(0.8)),
        ("/usage/completion_tokens", json!(9)),
        ("/usage/completion_tokens", json!(65)),
        ("/choices/0/index", json!(1)),
    ] {
        let mut data = fixture();
        let Some(field) = data.pointer_mut(path) else {
            panic!()
        };
        *field = replacement;
        assert!(
            assess(&data, "demo", Duration::from_secs(1)).is_none(),
            "{path}"
        );
    }
    for field in [
        "reasoning_content",
        "reasoning",
        "tool_calls",
        "function_call",
        "refusal",
    ] {
        let mut data = fixture();
        set(&mut data, "/choices/0/message", field, json!("private"));
        assert!(assess(&data, "demo", Duration::from_secs(1)).is_none());
    }
    for details in [
        json!({"reasoning_tokens":1}),
        json!({"reasoning_tokens":"0"}),
        json!({"audio_tokens":1}),
        json!("invalid"),
    ] {
        let mut data = fixture();
        set(&mut data, "/usage", "completion_tokens_details", details);
        assert!(assess(&data, "demo", Duration::from_secs(1)).is_none());
    }
    for n in [7, 8] {
        let mut data = fixture();
        let text = "1".repeat(n);
        let mut tokens = vec![json!({"token":"1","bytes":[49],"logprob":-0.1}); n];
        tokens.extend(vec![json!({"token":" ","bytes":[32],"logprob":0}); 2]);
        set(&mut data, "/choices/0/logprobs", "content", json!(tokens));
        set(
            &mut data,
            "/choices/0/message",
            "content",
            json!(format!("{text}  ")),
        );
        set(
            &mut data,
            "/usage",
            "completion_tokens",
            json!(tokens.len()),
        );
        assert_eq!(
            assess(&data, "demo", Duration::from_secs(1)).is_some(),
            n == 8
        );
    }
}
