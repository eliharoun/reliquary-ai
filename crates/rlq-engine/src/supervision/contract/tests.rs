use super::*;
use serde_json::Value;

type Test = Result<(), Box<dyn std::error::Error>>;

fn fixture() -> Value {
    let frames = comparison::tests::frames();
    let body = |status, value: Value| {
        json!({
            "status":status,"content_type":"application/json","body":value.to_string()
        })
    };
    json!({
        "loading":body(503,json!({"error":{"code":503,"message":"Loading model","type":"unavailable_error"}})),
        "ready":body(200,json!({"status":"ok"})),
        "diagnostic":body(200,generation::tests::fixture()),
        "stream":{"status":200,"content_type":"text/event-stream","body":comparison::tests::wire(&frames)}
    })
}

fn replay(raw: &[u8]) -> Option<(bool, Value)> {
    let (matched, bytes) = tokio::runtime::Builder::new_current_thread()
        .build()
        .ok()?
        .block_on(review_server_contract(raw))?;
    Some((matched, serde_json::from_slice(&bytes).ok()?))
}

#[test]
fn captures_compare_format_without_proof_or_generated_text() -> Test {
    let mut capture = fixture();
    let raw = serde_json::to_vec(&capture)?;
    let (matched, report) = replay(&raw).ok_or("missing report")?;
    assert!(matched);
    assert_eq!(
        report.get("captures_sha256"),
        Some(&json!(records::digest(&raw)))
    );
    for name in ["loading", "ready", "diagnostic", "stream"] {
        let body = capture
            .pointer(&format!("/{name}/body"))
            .and_then(Value::as_str)
            .ok_or("body")?;
        assert_eq!(report.get(name), Some(&json!(true)));
        assert_eq!(
            report.pointer(&format!("/body_sha256/{name}")),
            Some(&json!(records::digest(body.as_bytes())))
        );
    }
    assert_eq!(report.get("answer_correct"), Some(&json!(true)));
    for name in ["verified", "execution"] {
        assert_eq!(report.get(name), Some(&json!(false)));
    }
    for private in [
        "hello",
        "demo",
        "Loading model",
        "tokens_per_second",
        "2 4 6",
    ] {
        assert!(!report.to_string().contains(private));
    }
    let mut incorrect = generation::tests::fixture();
    generation::tests::set(
        &mut incorrect,
        "/choices/0/message",
        "content",
        json!("3 4 6 8 10 12 14 16 18 20"),
    );
    generation::tests::set(
        &mut incorrect,
        "/choices/0/logprobs/content/0",
        "token",
        json!("3 "),
    );
    generation::tests::set(
        &mut incorrect,
        "/choices/0/logprobs/content/0",
        "bytes",
        json!([51, 32]),
    );
    *capture.pointer_mut("/diagnostic/body").ok_or("fixture")? = json!(incorrect.to_string());
    let (matched, report) = replay(&serde_json::to_vec(&capture)?).ok_or("report")?;
    assert!(matched);
    assert_eq!(report.get("answer_correct"), Some(&json!(false)));
    Ok(())
}

#[test]
fn captured_phase_failures_stay_independent() -> Test {
    let good = fixture();
    let stream = good
        .pointer("/stream/body")
        .and_then(Value::as_str)
        .ok_or("stream")?;
    let mut wrong = generation::tests::fixture();
    generation::tests::set(&mut wrong, "/usage", "completion_tokens", json!(11));
    for (phase, field, replacement) in [
        ("ready", "status", json!(503)),
        ("ready", "body", json!(r#"{"status":"ok","status":"ok"}"#)),
        ("loading", "body", json!(r#"{"status":"ok"}"#)),
        ("diagnostic", "content_type", json!("text/plain")),
        ("diagnostic", "body", json!(wrong.to_string())),
        (
            "diagnostic",
            "body",
            json!(" ".repeat(generation::MAX_REPLY + 1)),
        ),
        ("stream", "status", json!(201)),
        (
            "stream",
            "body",
            json!(stream.replace("demo", "private-alias")),
        ),
        ("stream", "body", json!(stream.replace("[DONE]", "[]"))),
        (
            "stream",
            "body",
            json!(stream.replace(
                "\"content\":\"hello\"",
                "\"reasoning_content\":\"secret-reply\",\"content\":\"hello\""
            )),
        ),
    ] {
        let mut capture = good.clone();
        *capture
            .pointer_mut(&format!("/{phase}/{field}"))
            .ok_or("field")? = replacement;
        let (matched, report) = replay(&serde_json::to_vec(&capture)?).ok_or("report")?;
        assert!(!matched);
        for name in ["ready", "loading", "diagnostic", "stream"] {
            assert_eq!(report.get(name), Some(&json!(name != phase)));
        }
        if phase == "diagnostic" {
            assert_eq!(report.get("answer_correct"), Some(&Value::Null));
        }
        assert!(!report.to_string().contains("secret-reply"));
    }
    Ok(())
}

#[test]
fn reject_noncanonical_envelopes_before_reporting() -> Test {
    let raw = fixture().to_string();
    for bad in [
        raw.replacen('{', r#"{"ready":{},"#, 1),
        raw.replacen('{', r#"{"prompt":"private","#, 1),
        raw.replace("\"status\":200", "\"status\":200,\"key\":1"),
        format!("{raw}{}", " ".repeat(1 << 20)),
        format!("{raw}{{}}"),
    ] {
        assert!(replay(bad.as_bytes()).is_none());
    }
    let mut capture = fixture();
    *capture.get_mut("ready").ok_or("ready")? = json!([200, "application/json", "{}"]);
    assert!(replay(&serde_json::to_vec(&capture)?).is_none());
    Ok(())
}
