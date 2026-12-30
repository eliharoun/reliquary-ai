//! Ephemeral browser session. Never serialise a ticket or transcript.
use crate::gateway::{Denied, secret};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const HEADERS: [(&str, &str); 4] = [
    (
        "content-security-policy",
        "default-src 'self'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'; form-action 'none'",
    ),
    ("referrer-policy", "no-referrer"),
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
];
pub struct Session {
    origin: String,
    ticket: Option<Zeroizing<String>>,
    cookie: Option<Zeroizing<String>>,
    page: Option<Zeroizing<String>>,
    cookie_name: String,
    created: Instant,
}
impl Session {
    pub fn new(port: u16, now: Instant) -> Result<Self, Denied> {
        if port == 0 {
            return Err(Denied::BadRequest);
        }
        Ok(Self {
            origin: format!("http://127.0.0.1:{port}"),
            ticket: Some(Zeroizing::new(secret()?)),
            cookie: None,
            page: None,
            cookie_name: format!("rlq-{port}"),
            created: now,
        })
    }
    pub fn private_link(&self) -> Option<String> {
        Some(format!(
            "{}/#{}",
            self.origin,
            self.ticket.as_ref()?.as_str()
        ))
    }
    pub fn exchange(&mut self, origin: &str, token: &str, now: Instant) -> Result<String, Denied> {
        if origin != self.origin
            || now
                .checked_duration_since(self.created)
                .is_none_or(|age| age >= Duration::from_secs(60))
            || !bool::from(
                self.ticket
                    .as_ref()
                    .ok_or(Denied::Forbidden)?
                    .as_bytes()
                    .ct_eq(token.as_bytes()),
            )
        {
            return Err(Denied::Forbidden);
        }
        self.ticket = None;
        let key = Zeroizing::new(secret()?);
        let page = Zeroizing::new(secret()?);
        if key == page || key.as_str() == token || page.as_str() == token {
            return Err(Denied::Entropy);
        }
        let header = format!(
            "{}={}; HttpOnly; SameSite=Strict; Path=/chat",
            self.cookie_name,
            key.as_str()
        );
        self.cookie = Some(key);
        self.page = Some(page);
        Ok(header)
    }
    pub fn allows(&self, origin: &str, cookies: &str, page: &str) -> bool {
        let mut values = cookies.split(';').filter_map(|part| {
            let (name, value) = part.trim_start().split_once('=')?;
            (name == self.cookie_name).then_some(value)
        });
        let Some(cookie) = values.next() else {
            return false;
        };
        if values.next().is_some() {
            return false;
        }
        origin == self.origin
            && self
                .page
                .as_ref()
                .is_some_and(|key| bool::from(key.as_bytes().ct_eq(page.as_bytes())))
            && self
                .cookie
                .as_ref()
                .is_some_and(|key| bool::from(key.as_bytes().ct_eq(cookie.as_bytes())))
    }
    pub fn close(&mut self) {
        self.cookie = None;
        self.page = None;
        self.ticket = None
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Input<'a> {
    Help,
    New,
    Save,
    Quit,
    HistoryDisabled,
    Prompt(&'a str),
}
pub fn terminal(line: &str, history: bool) -> Input<'_> {
    match line.trim() {
        "/help" => Input::Help,
        "/new" => Input::New,
        "/save" if history => Input::Save,
        "/save" => Input::HistoryDisabled,
        "/quit" => Input::Quit,
        _ => Input::Prompt(line),
    }
}
/// Shared bounds apply before display or adding generated text to later turns.
#[derive(Default)]
pub struct ResponseBudget {
    frames: usize,
    bytes: usize,
    stopped: bool,
    visible: bool,
}
impl ResponseBudget {
    pub fn finish(&self) -> Result<(), Denied> {
        if self.stopped && self.visible {
            Ok(())
        } else {
            Err(Denied::BadRequest)
        }
    }
    pub fn consume(&mut self, event: &serde_json::Value) -> Result<String, Denied> {
        self.frames = self.frames.checked_add(1).ok_or(Denied::Limit)?;
        if self.frames > 65536 {
            return Err(Denied::Limit);
        }
        if event.get("error").is_some() {
            return Err(Denied::Unavailable);
        }
        if self.stopped
            || event
                .get("choices")
                .and_then(serde_json::Value::as_array)
                .is_none_or(|rows| rows.len() != 1)
            || event.pointer("/choices/0/delta").is_none_or(|delta| {
                !delta.is_object()
                    || delta.get("role").is_some_and(|role| role != "assistant")
                    || ["tool_calls", "function_call", "refusal"]
                        .iter()
                        .any(|key| delta.get(key).is_some_and(|v| !v.is_null()))
            })
        {
            return Err(Denied::BadRequest);
        }
        if let Some(reason) = event
            .pointer("/choices/0/finish_reason")
            .filter(|v| !v.is_null())
        {
            if reason != "stop" {
                return Err(Denied::BadRequest);
            }
            self.stopped = true;
        }
        if let Some(value) = event
            .pointer("/choices/0/delta/content")
            .filter(|v| !v.is_null())
            && value.as_str().ok_or(Denied::BadRequest)?.len() > 65536
        {
            return Err(Denied::Limit);
        }
        let text = visible_delta(event).unwrap_or_default();
        self.visible |= !text.trim().is_empty();
        self.bytes = self.bytes.checked_add(text.len()).ok_or(Denied::Limit)?;
        if self.bytes > 1 << 20 {
            return Err(Denied::Limit);
        }
        Ok(text)
    }
}
/// Check only complete, decoded model text. A closing marker can identify
/// private output even when a template supplied the opener.
pub fn has_reasoning_marker(reply: &str) -> bool {
    reply.split('<').skip(1).any(|suffix| {
        let name = suffix.trim_start().trim_start_matches('/').trim_start();
        ["think", "reasoning", "analysis"].iter().any(|marker| {
            name.get(..marker.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(marker))
        })
    })
}

// Preserve the downstream per-frame limit even if control-character
// replacement expanded the original text. Split only between code points.
pub fn reply_chunks(reply: &str) -> impl Iterator<Item = &str> {
    let mut remaining = reply;
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let (text, rest) = remaining.split_at(remaining.floor_char_boundary(65536));
        remaining = rest;
        Some(text)
    })
}

pub fn visible_delta(event: &serde_json::Value) -> Option<String> {
    let text = event.pointer("/choices/0/delta/content")?.as_str()?;
    Some(display_text(text))
}
/// Terminal control codes, explicit directional formatting and line separators.
/// Callers render escapes for display, strip prose or reject changed arguments.
pub fn is_display_control(c: char) -> bool {
    c.is_control()
        || matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' |
        '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Preserve multilingual text and the two line editing characters allowed
/// in multiline prompts. Never rewrite a request before disclosure.
pub fn valid_chat_text(text: &str) -> bool {
    !text.trim().is_empty()
        && !text
            .chars()
            .any(|c| is_display_control(c) && !matches!(c, '\n' | '\t'))
}

#[test]
fn display_controls_are_replaced_before_output_and_rejected_in_requests() {
    for c in [
        '\0', '\r', '\u{85}', '\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}',
        '\u{202e}', '\u{2066}', '\u{2069}',
    ] {
        let text = format!("a{c}b");
        assert!(!valid_chat_text(&text));
        assert_eq!(display_text(&text), "a�b");
    }
    assert!(valid_chat_text("مرحبا\tשלום\nこんにちは"));
    assert_eq!(display_text("مرحبا\nשלום"), "مرحبا\nשלום");
}

pub(crate) fn display_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_display_control(c) && c != '\n' {
                '�'
            } else {
                c
            }
        })
        .collect()
}
#[test]
fn f24_private_session() -> Result<(), Denied> {
    let now = Instant::now();
    let mut session = Session::new(8642, now)?;
    let origin = "http://127.0.0.1:8642";
    let link = session.private_link().ok_or(Denied::Forbidden)?;
    let token = link.split_once('#').ok_or(Denied::Forbidden)?.1;
    assert!(session.exchange("null", token, now).is_err());
    let header = session.exchange(origin, token, now)?;
    assert!(header.ends_with("; HttpOnly; SameSite=Strict; Path=/chat"));
    assert!(session.exchange(origin, token, now).is_err());
    let key = header.split(';').next().ok_or(Denied::Forbidden)?;
    let page = session.page.clone().ok_or(Denied::Forbidden)?;
    assert!(!session.allows(origin, key, token));
    assert!(session.allows(origin, key, &page));
    assert!(!session.allows("null", key, &page));
    session.close();
    assert!(!session.allows(origin, key, &page));
    let mut s = Session::new(8642, now)?;
    let ticket = s.ticket.clone().ok_or(Denied::Forbidden)?;
    assert!(
        s.exchange(origin, &ticket, now + Duration::from_secs(60))
            .is_err()
    );
    assert_eq!(terminal("/save", false), Input::HistoryDisabled);
    let e = serde_json::json!({"choices":[{"delta":{"reasoning_content":"private","content":"\u{1b}hello"}}]});
    assert_eq!(visible_delta(&e).as_deref(), Some("�hello"));
    Ok(())
}

#[cfg(feature = "gateway-http")]
pub mod http;
