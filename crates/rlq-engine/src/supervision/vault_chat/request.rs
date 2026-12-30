//! Only the terminal and browser Gateway::chat_request text envelope is valid.
use crate::gateway::Denied;
use serde_json::{Value, json};
use zeroize::Zeroizing;

const OUTPUT_TOKENS: u32 = 512;
const HISTORY_BYTES: usize = 524_288;

fn content<'a>(message: &'a Value, role: &str) -> Result<&'a str, Denied> {
    let fields = message.as_object().ok_or(Denied::BadRequest)?;
    if fields.len() != 2 || fields.get("role").and_then(Value::as_str) != Some(role) {
        return Err(Denied::Unsupported);
    }
    let text = fields
        .get("content")
        .and_then(Value::as_str)
        .ok_or(Denied::BadRequest)?;
    if text.len() > HISTORY_BYTES || (role == "user" && text.encode_utf16().count() > 16_384) {
        return Err(Denied::Limit);
    }
    if text.trim().is_empty()
        || text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(Denied::BadRequest);
    }
    Ok(text)
}

pub(super) fn request(mut body: Value, model: &str, key: &str) -> Result<(Value, u32), Denied> {
    let fields = body.as_object_mut().ok_or(Denied::BadRequest)?;
    if model.is_empty()
        || model.len() > 128
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || fields.get("model").and_then(Value::as_str) != Some(model)
        || key.is_empty()
        || model.contains(key)
    {
        return Err(Denied::Forbidden);
    }
    if fields.len() != 3 || fields.get("stream") != Some(&Value::Bool(true)) {
        return Err(Denied::Unsupported);
    }
    let messages = fields
        .get("messages")
        .and_then(Value::as_array)
        .ok_or(Denied::BadRequest)?;
    if messages.len() > 31 {
        return Err(Denied::Limit);
    }
    let (last, previous) = messages.split_last().ok_or(Denied::BadRequest)?;
    let mut turns = Vec::new();
    let mut joined = Zeroizing::new(String::new());
    for pair in previous.chunks(2) {
        let [user, assistant] = pair else {
            return Err(Denied::BadRequest);
        };
        let question = content(user, "user")?;
        let answer = content(assistant, "assistant")?;
        if joined.len() + question.len() + answer.len() > HISTORY_BYTES {
            return Err(Denied::Limit);
        }
        joined.push_str(question);
        joined.push_str(answer);
        turns.push([question, answer]);
    }
    // Apply the same encoded limit as Prompt::parse and terminal_chat, including
    // quotes, escaping and array delimiters. The new question is separate.
    if Zeroizing::new(serde_json::to_vec(&turns).map_err(|_| Denied::BadRequest)?).len()
        > HISTORY_BYTES
    {
        return Err(Denied::Limit);
    }
    joined.push_str(content(last, "user")?);
    if joined.contains(key) {
        return Err(Denied::Forbidden);
    }
    // The exact three validated fields are retained. None of these additional
    // upstream accounting settings can be supplied by the caller.
    fields.insert("max_tokens".into(), OUTPUT_TOKENS.into());
    fields.insert("stream_options".into(), json!({"include_usage":true}));
    fields.insert("logprobs".into(), Value::Bool(true));
    Ok((body, OUTPUT_TOKENS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::Gateway;

    const KEY: &str = "test-private-key";
    fn body(messages: Value) -> Value {
        json!({"model":"sample","stream":true,"messages":messages})
    }

    #[test]
    fn normalize_gateway_text_only() -> Result<(), Denied> {
        let gateway = Gateway::new(8642, "sample")?;
        let turns = [["first".to_owned(), "one\nline".to_owned()]];
        for history in [turns.as_slice(), &[]] {
            let dispatch = gateway.chat_request("next\n\tquestion", history)?;
            let original = dispatch.body.ok_or(Denied::BadRequest)?;
            let (normalized, limit) = request(original.clone(), "sample", dispatch.upstream_key)?;
            assert_eq!(limit, 512);
            assert_eq!(
                normalized,
                json!({
                    "model":"sample","stream":true,"messages":original.get("messages"),
                    "stream_options":{"include_usage":true},"logprobs":true,"max_tokens":512
                })
            );
            assert!(!normalized.to_string().contains(dispatch.upstream_key));
        }
        Ok(())
    }

    #[test]
    fn reject_overrides_and_non_dialogue() -> Result<(), Denied> {
        let user = json!({"role":"user","content":"hello"});
        let assistant = json!({"role":"assistant","content":"reply"});
        let base = body(json!([user]));
        for (name, value) in [
            ("model", json!("other")),
            ("stream", json!(false)),
            ("stream", json!(1)),
            ("max_tokens", json!(512)),
            ("stream_options", json!({"include_usage":true})),
            ("logprobs", json!(true)),
            ("temperature", json!(0)),
            ("system", Value::Null),
            ("tools", json!([])),
            ("tool_choice", json!("auto")),
        ] {
            let mut altered = base.clone();
            altered
                .as_object_mut()
                .ok_or(Denied::BadRequest)?
                .insert(name.into(), value);
            assert!(request(altered, "sample", KEY).is_err(), "{name}");
        }
        for messages in [
            Value::Null,
            json!([]),
            json!([assistant]),
            json!([user, assistant]),
            json!([user, user, user]),
            json!([assistant, user, user]),
            json!([{"role":"system","content":"text"},assistant,user]),
            json!([{"role":"tool","content":"text"}]),
            json!([{"role":"user","content":[{"type":"text","text":"hello"}]}]),
            json!([{"role":"user","content":"hello","name":"guest"}]),
            json!([user,{"role":"assistant","content":"a","tool_calls":null},user]),
        ] {
            assert!(request(body(messages), "sample", KEY).is_err());
        }
        Ok(())
    }

    #[test]
    fn private_key_and_controls_never_pass_in_history_or_prompt() {
        for bad in [
            "",
            " \t\n",
            "x\r",
            "a\0",
            "a\u{1b}",
            "a\u{85}",
            "a\u{202e}",
            "a\u{2066}",
            KEY,
        ] {
            for [question, answer] in [[bad, "reply"], ["first", bad]] {
                let history = json!([{"role":"user","content":question},
                    {"role":"assistant","content":answer},{"role":"user","content":"now"}]);
                assert!(request(body(history), "sample", KEY).is_err());
            }
            assert!(request(body(json!([{"role":"user","content":bad}])), "sample", KEY).is_err());
        }
        let split = json!([{"role":"user","content":"a test-"},
            {"role":"assistant","content":"private-"},{"role":"user","content":"key here"}]);
        assert_eq!(request(body(split), "sample", KEY), Err(Denied::Forbidden));
    }

    #[test]
    fn exact_browser_and_terminal_limits() -> Result<(), Denied> {
        let gateway = Gateway::new(8642, "sample")?;
        let send = |text: &str, pairs: &[[String; 2]]| {
            let call = gateway.chat_request(text, pairs)?;
            request(
                call.body.ok_or(Denied::BadRequest)?,
                "sample",
                call.upstream_key,
            )
        };
        let full = "🍐".repeat(8192);
        let pairs = vec![["q".to_owned(), "a".to_owned()]; 15];
        send(&full, &pairs)?;
        assert_eq!(send(&(full + "x"), &pairs), Err(Denied::Limit));
        assert_eq!(
            send("q", &vec![["q".to_owned(), "a".to_owned()]; 16]),
            Err(Denied::Limit)
        );
        let overhead = serde_json::to_vec(&[["q", ""]])
            .map_err(|_| Denied::BadRequest)?
            .len();
        let answer = "a".repeat(HISTORY_BYTES - overhead);
        send("q", &[["q".into(), answer.clone()]])?;
        assert_eq!(
            send("q", &[["q".into(), answer + "\""]]),
            Err(Denied::Limit)
        );
        Ok(())
    }
}
