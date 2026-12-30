use super::*;
use axum::body::Bytes;

pub(in crate::supervision) fn frames() -> Vec<Value> {
    let chunk = |delta: Value, tokens: Value, end: Value| {
        json!({
            "object":"chat.completion.chunk","model":"demo","choices":[{
            "index":0,"delta":delta,"finish_reason":end,"logprobs":tokens}]
        })
    };
    vec![
        chunk(json!({"role":"assistant"}), Value::Null, Value::Null),
        chunk(
            json!({"content":"hello"}),
            json!({"content":[{"token":"hello","bytes":b"hello","logprob":-0.5}]}),
            Value::Null,
        ),
        chunk(
            json!({"content":" world"}),
            json!({"content":[{"token":" world","bytes":b" world","logprob":-0.2}]}),
            Value::Null,
        ),
        chunk(json!({}), Value::Null, json!("stop")),
        json!({"object":"chat.completion.chunk","model":"demo","choices":[],"usage":{"completion_tokens":2}}),
    ]
}
pub(in crate::supervision) fn wire(events: &[Value]) -> String {
    let mut body = events
        .iter()
        .map(|event| format!("data: {event}\r\n\r\n"))
        .collect::<String>();
    body.push_str("data: [DONE]\n\n");
    body
}
fn parse(bytes: &str, limit: u32) -> Result<Turn, Denied> {
    let mut stream = Transcript::default();
    for (i, byte) in bytes.bytes().enumerate() {
        stream.push(
            Bytes::from(vec![byte]),
            "demo",
            "secret",
            limit,
            Duration::from_millis(i as u64),
        )?;
    }
    stream.finish(Duration::from_secs(2), "secret")
}
#[test]
fn comparison_visible_measurements() -> Result<(), Denied> {
    let good = wire(&frames());
    let result = parse(&good, 2)?;
    assert_eq!(result.text, "hello world");
    assert_eq!(result.tokens_per_second, 1.0);
    assert!(result.peak_bytes.is_none());
    assert_eq!(
        result.first_visible_ms,
        good.split_inclusive("\r\n\r\n")
            .take(2)
            .map(str::len)
            .sum::<usize>() as u64
            - 1
    );
    assert!(parse(&good, 1).is_err());
    for bad in [
        good.replace("data: [DONE]\n\n", ""),
        format!("{good}x"),
        good.replace("data: [DONE]", "data: [DONE]\n\ndata: [DONE]"),
        good.replace("demo", "secret"),
        good.replace("data: {", "data: {\"model\":\"demo\","),
    ] {
        assert!(parse(&bad, 2).is_err());
    }
    Ok(())
}
#[test]
fn comparison_refuses_unverifiable_metrics() {
    for (path, value) in [
        ("/1/model", json!("other")),
        ("/1/choices/0/index", json!(1)),
        (
            "/1/choices/0/delta",
            json!({"content":"hello","reasoning_content":"private"}),
        ),
        (
            "/1/choices/0/delta",
            json!({"content":"hello","tool_calls":[]}),
        ),
        ("/1/choices/0/logprobs/content/0/bytes", json!([42])),
        ("/1/choices/0/logprobs/content/0/logprob", json!(1)),
        ("/1/choices/0/logprobs", Value::Null),
        ("/2/choices/0/delta/content", json!("new")),
        ("/3/choices/0/finish_reason", json!("length")),
        ("/4/usage/completion_tokens", json!(1)),
        (
            "/4/usage",
            json!({"completion_tokens":2,"completion_tokens_details":{"reasoning_tokens":1}}),
        ),
    ] {
        let mut events = Value::Array(frames());
        let Some(field) = events.pointer_mut(path) else {
            panic!()
        };
        *field = value;
        let Value::Array(events) = events else {
            panic!()
        };
        assert!(parse(&wire(&events), 2).is_err(), "{path}");
    }
}

pub(in crate::supervision) async fn exchange(job: &mut Job) -> Result<(), Denied> {
    assert!(job.timed_exchange("bad", f64::NAN, 42, 8).await.is_err());
    let turn = job.timed_exchange("fixture prompt", 0.25, 42, 8).await?;
    assert_eq!(turn.text, "hello world");
    assert!(turn.tokens_per_second > 0.0);
    #[cfg(target_os = "linux")]
    assert!(turn.peak_bytes.is_some_and(|n| n > 0 && n % 1024 == 0));
    #[cfg(not(target_os = "linux"))]
    assert!(turn.peak_bytes.is_none());
    Ok(())
}

#[test]
fn split_private_key_and_incomplete_usage_are_rejected() -> Result<(), Denied> {
    let mut events = frames();
    for (event, text) in events.iter_mut().skip(1).zip(["sec", "ret"]) {
        *event.pointer_mut("/choices/0/delta/content").ok_or(Bad)? = json!(text);
        *event
            .pointer_mut("/choices/0/logprobs/content/0")
            .ok_or(Bad)? = json!({"token":text,"logprob":-0.1,"bytes":text.as_bytes()});
    }
    assert!(parse(&wire(&events), 2).is_err());
    let mut events = frames();
    events.pop();
    assert!(parse(&wire(&events), 2).is_err());
    Ok(())
}

#[test]
fn comparison_rejects_reasoning_split_across_valid_tokens() -> Result<(), Denied> {
    for (first, second) in [("private</th", "ink>visible"), ("<ANAL", "YSIS>private")] {
        let mut rows = frames();
        for (row, text) in rows.iter_mut().skip(1).zip([first, second]) {
            let choice = row.pointer_mut("/choices/0").ok_or(Denied::BadRequest)?;
            *choice
                .pointer_mut("/delta/content")
                .ok_or(Denied::BadRequest)? = json!(text);
            *choice
                .pointer_mut("/logprobs/content")
                .ok_or(Denied::BadRequest)? =
                json!([{"token":text,"bytes":text.as_bytes(),"logprob":-0.2}]);
        }
        assert!(parse(&wire(&rows), 2).is_err());
    }
    Ok(())
}
