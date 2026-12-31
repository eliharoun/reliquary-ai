//! Text terminal adapter for a host-authorised, single-model gateway.
//! Backend iterators must enforce their own transport deadlines and cancel on drop.
use crate::{Fault, Result, translate};
use rlq_engine::{
    chat::{Input, ResponseBudget, terminal},
    gateway::{Denied, Dispatch, Gateway},
};
use serde_json::Value;
use std::io::{BufRead, Read, Write};

pub type SaveTranscript<'a> = dyn FnMut(&[[String; 2]]) -> Result<()> + Send + 'a;

pub(crate) const TRANSCRIPT_LIMIT: u64 = 2 << 20;

pub(crate) fn transcript_bytes(turns: &[[String; 2]]) -> Result<Vec<u8>> {
    serde_json::to_vec(&serde_json::json!({"version":1,"turns":turns})).map_err(|_| Fault::Invalid)
}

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
    let mut full = false;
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
                full = false;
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
                } else if full && transcript_bytes(&turns)?.len() as u64 > TRANSCRIPT_LIMIT {
                    message(&mut out, "terminal-save-limit")?;
                } else {
                    save.as_mut().ok_or(Fault::Restricted)?(&turns)?;
                    message(&mut out, "terminal-saved")?;
                }
                continue;
            }
            Input::Prompt(p) if p.trim().is_empty() => continue,
            Input::Prompt(p) => p,
        };
        if prompt.chars().any(crate::is_display_control) || prompt.encode_utf16().count() > 16384 {
            return Err(Fault::Invalid);
        }
        if full {
            message(&mut out, "terminal-limit")?;
            continue;
        }
        let request = gateway
            .chat_request(prompt, &turns)
            .map_err(|_| Fault::Restricted)?;
        let mut events = backend(request)?;
        let mut budget = ResponseBudget::default();
        let mut reply = String::new();
        loop {
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            let Some(event) = events.next() else { break };
            let event = event.map_err(|_| Fault::Storage)?;
            if cancelled() {
                return Err(Fault::Cancelled);
            }
            let text = budget.consume(&event).map_err(|_| Fault::Invalid)?;
            if !text.is_empty() {
                display(&mut out, &text)?;
                reply.push_str(&text);
            }
        }
        display(&mut out, "\n")?;
        budget.finish().map_err(|_| Fault::Invalid)?;
        turns.push([prompt.into(), reply]);
        full = turns.len() >= 16
            || serde_json::to_vec(&turns)
                .map_err(|_| Fault::Invalid)?
                .len()
                > 524288;
        if full {
            message(&mut out, "terminal-limit")?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn warns_before_the_next_prompt_and_keeps_commands_available() -> Result<()> {
        let gate = Gateway::new(8642, "sample").map_err(|_| Fault::Invalid)?;
        for (count, chunk, pieces) in [(16, "a", 1), (1, "é", 9)] {
            let mut output = Vec::new();
            let mut calls = 0;
            let mut saved = 0;
            let input = format!(
                "{}ignored\n/save\n/new\nfresh\n/quit\n",
                "q\n".repeat(count)
            );
            terminal_chat(
                &gate,
                input.as_bytes(),
                &mut output,
                |request| {
                    calls += 1;
                    if calls > count {
                        let body = request.body.ok_or(Fault::Invalid)?;
                        assert_eq!(
                            body.get("messages"),
                            Some(&json!([{"role":"user","content":"fresh"}]))
                        );
                    }
                    let text = if calls <= count && pieces > 1 {
                        chunk.repeat(30000)
                    } else {
                        "done".into()
                    };
                    Ok((0..pieces).map(move |i| {
                        let finish = (i + 1 == pieces).then_some("stop");
                        Ok(json!({"choices":[{"delta":{"content":text},"finish_reason":finish}]}))
                    }))
                },
                Some(&mut |turns| {
                    saved = turns.len();
                    Ok(())
                }),
                || false,
            )?;
            assert_eq!((calls, saved), (count + 1, count));
            let output = String::from_utf8(output).map_err(|_| Fault::Invalid)?;
            let warning = translate("terminal-limit").ok_or(Fault::Invalid)?;
            assert!(output.contains(&format!(
                "{}\n{warning}\n> ",
                if pieces > 1 { "é" } else { "done" }
            )));
        }
        Ok(())
    }

    #[test]
    fn oversized_save_does_not_end_chat_or_request_approval() -> Result<()> {
        let gate = Gateway::new(8642, "sample").map_err(|_| Fault::Invalid)?;
        let mut calls = 0;
        let mut saved = vec![];
        let mut output = Vec::new();
        terminal_chat(
            &gate,
            b"large\n/save\n/new\nsmall\n/save\n/quit\n".as_slice(),
            &mut output,
            |_| {
                calls += 1;
                let (chunks, text) = if calls == 1 {
                    (16, "\"".repeat(65536))
                } else {
                    (1, "ok".into())
                };
                Ok((0..chunks).map(move |i| {
                    let finish = (i + 1 == chunks).then_some("stop");
                    Ok(json!({"choices":[{"delta":{"content":text},"finish_reason":finish}]}))
                }))
            },
            Some(&mut |turns| {
                saved.push(turns.first().ok_or(Fault::Invalid)?.clone());
                Ok(())
            }),
            || false,
        )?;
        assert_eq!(calls, 2);
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved.first(),
            Some(&["small".to_string(), "ok".to_string()])
        );
        assert!(String::from_utf8_lossy(&output).contains("too large to save"));
        Ok(())
    }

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
        for prompt in ["x\u{2028}y\n", "x\u{200f}\n", "x\u{061c}\n", "x\u{202e}\n"] {
            assert!(matches!(
                terminal_chat(
                    &gate,
                    prompt.as_bytes(),
                    &mut output,
                    &mut backend,
                    None,
                    || false
                ),
                Err(Fault::Invalid)
            ));
        }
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
