//! Text terminal adapter for a host-authorised, single-model gateway.
//! Backend iterators must enforce their own transport deadlines and cancel on drop.
use crate::{Fault, Result, translate};
use rlq_engine::{
    chat::{Input, ResponseBudget, terminal},
    gateway::{Denied, Dispatch, Gateway},
};
use serde_json::Value;
use std::io::{BufRead, Read, Write};

pub type SaveTranscript<'a> = dyn FnMut(&[[String; 2]]) -> Result<()> + 'a;

fn display(out: &mut impl Write, text: &str) -> Result<()> {
    out.write_all(text.as_bytes())
        .and_then(|_| out.flush())
        .map_err(|_| Fault::Cancelled)
}
fn message(out: &mut impl Write, key: &str) -> Result<()> {
    let text = translate(key).ok_or(Fault::Invalid)?;
    display(out, &format!("{text}\n"))
}

/// The host supplies a reviewed save action only when history is enabled.
/// Never pass command lines back through the application command parser.
pub fn terminal_chat<S>(
    gateway: &Gateway,
    mut input: impl BufRead,
    mut out: impl Write,
    mut backend: impl FnMut(Dispatch<'_>) -> Result<S>,
    mut save: Option<&mut SaveTranscript<'_>>,
    cancelled: impl Fn() -> bool,
) -> Result<()>
where
    S: Iterator<Item = std::result::Result<Value, Denied>>,
{
    let mut turns = Vec::<[String; 2]>::new();
    message(&mut out, "terminal-chat-help")?;
    if save.is_none() {
        message(&mut out, "terminal-no-history")?;
    }
    loop {
        if cancelled() {
            return Err(Fault::Cancelled);
        }
        display(&mut out, "> ")?;
        let mut line = String::new();
        if input
            .by_ref()
            .take(65538)
            .read_line(&mut line)
            .map_err(|_| Fault::Invalid)?
            == 0
        {
            return Ok(());
        }
        if !line.ends_with('\n') || cancelled() {
            return Err(Fault::Cancelled);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        let prompt = match terminal(line, save.is_some()) {
            Input::Quit => return Ok(()),
            Input::Help => {
                message(&mut out, "terminal-chat-help")?;
                continue;
            }
            Input::New => {
                turns.clear();
                message(&mut out, "terminal-new")?;
                continue;
            }
            Input::HistoryDisabled => {
                message(&mut out, "terminal-no-history")?;
                continue;
            }
            Input::Save => {
                if turns.is_empty() {
                    message(&mut out, "terminal-empty")?;
                } else {
                    save.as_mut().ok_or(Fault::Restricted)?(&turns)?;
                    message(&mut out, "terminal-saved")?;
                }
                continue;
            }
            Input::Prompt(p) if p.trim().is_empty() => continue,
            Input::Prompt(p) => p,
        };
        if prompt.chars().any(char::is_control) || prompt.encode_utf16().count() > 16384 {
            return Err(Fault::Invalid);
        }
        if turns.len() >= 16
            || serde_json::to_vec(&turns)
                .map_err(|_| Fault::Invalid)?
                .len()
                > 524288
        {
            message(&mut out, "terminal-limit")?;
            continue;
        }
        let request = gateway
            .chat_request(prompt, &turns)
            .map_err(|_| Fault::Restricted)?;
        let mut events = backend(request)?;
        let mut budget = ResponseBudget::default();
        let mut reply = String::new();
        let mut finished = false;
        loop {
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            let Some(event) = events.next() else { break };
            let event = event.map_err(|_| Fault::Storage)?;
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            if finished
                || event
                    .get("choices")
                    .and_then(Value::as_array)
                    .is_none_or(|rows| rows.len() != 1)
                || event.pointer("/choices/0/delta").is_none_or(|delta| {
                    !delta.is_object()
                        || ["tool_calls", "function_call", "refusal"]
                            .iter()
                            .any(|key| delta.get(key).is_some_and(|v| !v.is_null()))
                })
            {
                return Err(Fault::Invalid);
            }
            let text = budget.consume(&event).map_err(|_| Fault::Invalid)?;
            if !text.is_empty() {
                display(&mut out, &text)?;
                reply.push_str(&text);
            }
            if let Some(end) = event
                .pointer("/choices/0/finish_reason")
                .filter(|v| !v.is_null())
            {
                if end != "stop" {
                    return Err(Fault::Invalid);
                }
                finished = true;
            }
        }
        display(&mut out, "\n")?;
        if !finished || reply.trim().is_empty() {
            return Err(Fault::Invalid);
        }
        turns.push([prompt.into(), reply]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn commands_and_isolation() -> Result<()> {
        let gate = Gateway::new(8642, "sample").map_err(|_| Fault::Invalid)?;
        let mut prompts = vec![];
        let mut output = vec![];
        let mut saved = vec![];
        let mut backend = |call: Dispatch<'_>| {
            assert_eq!(call.route, "/v1/chat/completions");
            prompts.push(call.body.ok_or(Fault::Invalid)?);
            Ok(vec![
                Ok(json!({"choices":[{"delta":{"reasoning_content":"private"}}]})),
                Ok(json!({"choices":[{"delta":{"content":"hi\u{1b}"}}]})),
                Ok(json!({"choices":[{"delta":{"content":"\u{202e}!"},"finish_reason":"stop"}]})),
            ]
            .into_iter())
        };
        terminal_chat(
            &gate,
            b"/help\n/save\none\ntwo\n/save\n/new\nthree\n/quit\nignored\n".as_slice(),
            &mut output,
            &mut backend,
            Some(&mut |turns| {
                saved.extend_from_slice(turns);
                Ok(())
            }),
            || false,
        )?;
        terminal_chat(
            &gate,
            b"four\n/save\n/quit\n".as_slice(),
            &mut output,
            &mut backend,
            None,
            || false,
        )?;
        let text = String::from_utf8(output).map_err(|_| Fault::Invalid)?;
        assert!(text.contains("hi��!") && text.contains("History is off"));
        assert!(!text.contains("private") && !text.contains('\u{1b}'));
        assert_eq!(saved.len(), 2);
        assert_eq!(
            prompts
                .iter()
                .map(|p| p.get("messages").and_then(Value::as_array).map(Vec::len))
                .collect::<Vec<_>>(),
            [Some(1), Some(3), Some(1), Some(1)]
        );
        assert!(
            !serde_json::to_string(&prompts)
                .map_err(|_| Fault::Invalid)?
                .contains("private")
        );
        Ok(())
    }

    #[test]
    fn interrupted_or_invalid_stream_never_saves() -> Result<()> {
        let gate = Gateway::new(8642, "sample").map_err(|_| Fault::Invalid)?;
        for event in [
            json!({"content":"partial"}),
            json!({"content":"a".repeat(65537)}),
        ] {
            let mut output = vec![];
            let result = terminal_chat(
                &gate,
                b"one\n/save\n".as_slice(),
                &mut output,
                |_| Ok(std::iter::once(Ok(json!({"choices":[{"delta":event}]})))),
                Some(&mut |_| panic!()),
                || false,
            );
            assert_eq!(result, Err(Fault::Invalid));
        }
        let seen = std::cell::Cell::new(false);
        let mut output = vec![];
        let result = terminal_chat(
            &gate,
            b"one\n/save\n".as_slice(),
            &mut output,
            |_| {
                Ok(std::iter::from_fn(|| {
                    assert!(!seen.replace(true));
                    Some(Ok(json!({"choices":[{"delta":{"content":"hidden"}}]})))
                }))
            },
            Some(&mut |_| panic!()),
            || seen.get(),
        );
        assert_eq!(result, Err(Fault::Cancelled));
        assert!(!String::from_utf8_lossy(&output).contains("hidden"));
        Ok(())
    }
}

#[test]
fn revoked_gateway_and_response_controls() -> Result<()> {
    use serde_json::json;
    let mut gateway = Gateway::new(8642, "demo").map_err(|_| Fault::Invalid)?;
    for choice in [
        json!({"delta":{"content":"hello","tool_calls":[{}]},"finish_reason":"stop"}),
        json!({"delta":{"content":"partial"},"finish_reason":"length"}),
        json!({"delta":{"content":true},"finish_reason":"stop"}),
        json!({"delta":{"reasoning_content":"private"},"finish_reason":"stop"}),
    ] {
        let result = terminal_chat(
            &gateway,
            b"prompt\n/save\n".as_slice(),
            Vec::new(),
            |_| Ok(std::iter::once(Ok(json!({"choices":[choice]})))),
            Some(&mut |_| panic!()),
            || false,
        );
        assert_eq!(result, Err(Fault::Invalid));
    }
    gateway.revoke();
    assert_eq!(
        terminal_chat(
            &gateway,
            b"prompt\n".as_slice(),
            Vec::new(),
            |_| -> Result<std::iter::Empty<_>> { panic!() },
            None,
            || false
        ),
        Err(Fault::Restricted)
    );
    Ok(())
}
