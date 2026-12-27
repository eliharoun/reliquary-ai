//! Inspect bounded response prefixes before staging or restarting a file.
//! Replay inspected bytes exactly once through the normal digest path.
use super::{Error, Result};
use std::io::{Chain, Cursor, Read};

pub(super) const LIMIT: usize = 4096;
pub(super) type Screened<R> = Chain<Cursor<Vec<u8>>, R>;

const PROMPTS: &[&str] = &[
    "sign in to continue",
    "sign in to access",
    "log in to continue",
    "log in to access",
    "please sign in",
    "please log in",
    "authentication required",
    "access denied",
    "you must be authenticated",
    "you must accept the terms",
    "accept the terms to access",
    "accept the license to access",
    "accept the licence to access",
    "access to this model is restricted",
    "access to this repository is restricted",
    "gatedrepo",
];

// An HTTP error is never model content. Inspect explicit denials anywhere
// in its bounded prefix, including a JSON envelope with fields in any order.
// Ordinary proxy maintenance pages remain retryable.
fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}
fn denial(text: &str) -> bool {
    let normalized = normalized(text);
    PROMPTS.iter().any(|prompt| normalized.contains(prompt))
}

// Record each denial as its string arrives. Building a JSON object first
// would lose both duplicate keys and evidence preceding a truncated field.
#[derive(Clone, Copy)]
struct Screen<'a> {
    denied: &'a std::cell::Cell<bool>,
    message: bool,
}
impl<'de> serde::de::DeserializeSeed<'de> for Screen<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> serde::de::Visitor<'de> for Screen<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            let message = self.message
                || matches!(
                    key.to_ascii_lowercase().as_str(),
                    "error" | "message" | "detail" | "error_description"
                );
            if message {
                map.next_value_seed(Self { message, ..self })?;
            } else {
                map.next_value::<serde::de::IgnoredAny>()?;
            }
        }
        Ok(())
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<(), A::Error> {
        while seq.next_element_seed(self)?.is_some() {}
        Ok(())
    }
    fn visit_str<E>(self, value: &str) -> std::result::Result<(), E> {
        if self.message && denial(value) {
            self.denied.set(true);
        }
        Ok(())
    }
    fn visit_unit<E>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<(), E> {
        Ok(())
    }
}

fn json_denial(text: &str, error_response: bool) -> bool {
    use serde::de::DeserializeSeed;
    let denied = std::cell::Cell::new(false);
    let screen = Screen {
        denied: &denied,
        message: error_response,
    };
    // A final quote lets the visitor inspect a cut string. This copy is
    // only a denial signal, never input to the actual response parser.
    let prefix = format!("{text}\"");
    let _ = screen.deserialize(&mut serde_json::Deserializer::from_str(&prefix));
    denied.get()
}
fn error_prefix(bytes: &[u8]) -> Result<()> {
    let text = String::from_utf8_lossy(bytes);
    if denial(&text)
        || json_denial(
            text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}'),
            true,
        )
    {
        return Err(Error::Restricted);
    }
    Ok(())
}

// A negative pin observation changes the saved baseline, so an incomplete
// or conflicting body must leave it uncertain even with a typed header.
fn missing_revision(prefix: &[u8], complete: bool) -> Result<()> {
    if !complete {
        return Err(Error::Invalid);
    }
    if prefix.is_empty() {
        return Ok(());
    }
    let data = rlq_vault::records::parse(prefix).map_err(|_| Error::Invalid)?;
    if data.as_object().is_some_and(|fields| fields.len() == 1)
        && data.get("error").and_then(|v| v.as_str()).is_some_and(|s| {
            s.eq_ignore_ascii_case("RevisionNotFound")
                || s.eq_ignore_ascii_case("Revision not found")
        })
    {
        Ok(())
    } else {
        Err(Error::Invalid)
    }
}

pub(super) async fn error_body(response: &mut reqwest::Response, pin: bool) -> Result<()> {
    let mut prefix = Vec::with_capacity(LIMIT);
    let read = async {
        while prefix.len() < LIMIT {
            super::poll()?;
            // A transient response may close without a length or TLS shutdown.
            // Retain its status and Retry-After even when the body is cut.
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => return Ok(true),
                Err(_) => return Ok(false),
            };
            let n = chunk.len().min(LIMIT - prefix.len());
            prefix.extend_from_slice(chunk.get(..n).ok_or(Error::Invalid)?);
        }
        Ok::<bool, Error>(false)
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(5), read).await;
    // An observed denial takes precedence over truncation and timeouts.
    error_prefix(&prefix)?;
    let complete = result.map_err(|_| Error::Throttled)??;
    if pin {
        missing_revision(&prefix, complete)?;
    }
    Ok(())
}

#[test]
fn error_pages_preserve_denial_precedence() -> Result<()> {
    for body in [
        br#"{"code":503,"detail":"sign\u0020in to continue"}"#.as_slice(),
        b"<p>ACCESS\nDenied</p>",
        b"upstream: authentication required",
    ] {
        assert_eq!(error_prefix(body), Err(Error::Restricted));
    }
    error_prefix(b"<html>Maintenance, please retry later.</html>")?;
    error_prefix(b"")?;
    Ok(())
}

pub(super) fn check(bytes: &[u8], direct_start: bool) -> Result<()> {
    let prefix = bytes.get(..LIMIT).unwrap_or(bytes);
    let text = String::from_utf8_lossy(prefix).to_ascii_lowercase();
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    // Preserve the direct binary source's stricter first-byte contract.
    // A later range may legitimately start with an arbitrary byte.
    if direct_start
        && (text.starts_with('<')
            || text.contains("sign in to continue")
            || text.contains("accept the terms"))
    {
        return Err(Error::Restricted);
    }
    if text.starts_with(['{', '[']) && json_denial(text, false) {
        return Err(Error::Restricted);
    }
    let text = normalized(text);
    let page = [
        "<!doctype html",
        "<html",
        "<head>",
        "<body",
        "<form",
        "<title>",
    ]
    .iter()
    .any(|s| text.starts_with(s));
    let message = text
        .strip_prefix('{')
        .map(str::trim_start)
        .is_some_and(|s| {
            [
                "\"error\"",
                "\"message\"",
                "\"detail\"",
                "\"error_description\"",
            ]
            .iter()
            .any(|name| s.starts_with(name))
        });
    if page
        || PROMPTS
            .iter()
            .any(|prompt| text.starts_with(prompt) || (message && text.contains(prompt)))
    {
        return Err(Error::Restricted);
    }
    Ok(())
}

pub(super) fn inspect<R: Read>(mut body: R, size: u64, direct_start: bool) -> Result<Screened<R>> {
    let wanted = size.min(LIMIT as u64);
    let mut bytes = Vec::with_capacity(wanted as usize);
    let result = body.by_ref().take(wanted).read_to_end(&mut bytes);
    // A server can close early after sending a challenge. Never convert
    // observed access restrictions into a retry on a short read.
    check(&bytes, direct_start)?;
    if result.is_err() || bytes.len() as u64 != wanted {
        return Err(Error::Interrupted);
    }
    Ok(Cursor::new(bytes).chain(body))
}

// An ignored range is never appended. Check the available prefix even
// when the connection closes before the declared length is received.
pub(super) fn ignored_range(body: impl Read) -> Error {
    match inspect(body, LIMIT as u64, false) {
        Err(Error::Restricted) => Error::Restricted,
        _ => Error::Restart,
    }
}

#[test]
fn split_or_truncated_access_prompts_are_terminal() -> Result<()> {
    for page in [
        b"\xef\xbb\xbf  <HTML>login</HTML>".as_slice(),
        br#"{ "error": "Sign in to continue" }"#,
        br#"{"status":403,"error":{"message":"Sign\u0020in to continue"}}"#,
        b"Authentication required",
        b"Please log in to access the model",
    ] {
        for i in 0..=page.len() {
            let (a, b) = page.split_at(i);
            assert!(matches!(
                inspect(a.chain(b), 8192, false),
                Err(Error::Restricted)
            ));
        }
    }
    for data in [
        b"<\x00\xff".as_slice(),
        b"<s>[INST]",
        b"# Terms\nPlease sign in to access the publisher portal.",
        br#"{"license":"custom","notes":"accept the terms"}"#,
        &vec![42; LIMIT + 31],
    ] {
        let mut output = vec![];
        inspect(data, data.len() as u64, false)?
            .read_to_end(&mut output)
            .map_err(|_| Error::Invalid)?;
        assert_eq!(output, data);
    }
    assert!(matches!(
        inspect(&b"GGUF"[..], 8, false),
        Err(Error::Interrupted)
    ));
    Ok(())
}

#[test]
fn incomplete_and_duplicate_denials_are_terminal() -> Result<()> {
    for response in [
        br#"{"request_id":42,"error":"Access\u0020denied"#.as_slice(),
        br#"{"request_id":42,"message":"Authentication required","retry":"#,
        br#"{"status":503,"error":[{"reason":"Please\tlog in"}],"error":false}"#,
        br#"{"id":1,"\u0064etail":"Sign\nin to continue","retry":true}"#,
        b" \tAccess  \n denied",
    ] {
        assert_eq!(check(response, false), Err(Error::Restricted));
        assert_eq!(ignored_range(response), Error::Restricted);
        assert_eq!(error_prefix(response), Err(Error::Restricted));
    }
    // Keep the existing conservative rule for a malformed message envelope.
    assert_eq!(
        check(
            br#"{"message":"available","notes":"authentication required"#,
            false
        ),
        Err(Error::Restricted)
    );
    let prefix = br#"{"id":1,"message":"Access\u0020denied"#;
    let mut padded = prefix.to_vec();
    padded.resize(LIMIT + 1024, b' ');
    assert_eq!(check(&padded, true), Err(Error::Restricted));
    for safe in [
        br#"{"license":"access denied","message":"ok"}"#.as_slice(),
        br#"{"details":"sign in to continue","code":42}"#,
        br#"{"id":1,"message":"available","notes":"authentication required"#,
        br#"{"notes":"\"error\":\"access denied\""}"#,
    ] {
        check(safe, false)?;
    }
    Ok(())
}
