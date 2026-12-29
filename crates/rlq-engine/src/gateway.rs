//! Validate decoded HTTP requests before dispatch. Never forward client headers.
#[cfg(unix)]
mod access;
mod claude;
mod codex;
mod turns;
use std::net::{Ipv4Addr, SocketAddrV4};
use subtle::ConstantTimeEq;
pub use turns::TurnKey;

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    BadRequest,
    Forbidden,
    Unsupported,
    Limit,
    Entropy,
    Unavailable,
}
use Denied::*;
use zeroize::Zeroizing;
const BODY_LIMIT: usize = 4 * 1024 * 1024;
struct Authorized<'a> {
    gateway: &'a Gateway,
    route: &'static str,
    length: Option<usize>,
    claude_text: bool,
    turn: Option<usize>,
}
/// Restrict an entire listener to one reviewed text protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextClient {
    Codex,
    ClaudeCode,
}
impl TextClient {
    pub(crate) fn route(self) -> &'static str {
        match self {
            Self::ClaudeCode => "/v1/messages",
            Self::Codex => "/v1/responses",
        }
    }
}
pub struct Gateway {
    turns: Option<turns::Turns>,
    text_client: Option<TextClient>,
    #[cfg(unix)]
    access: Option<access::Access>,
    port: u16,
    key: Option<Zeroizing<String>>,
    upstream: std::collections::BTreeMap<String, Zeroizing<String>>,
}
pub(crate) fn secret() -> Result<String, Denied> {
    let mut bytes = Zeroizing::new([0; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| Entropy)?;
    Ok(rlq_vault::records::digest(bytes.as_ref()))
}
pub struct Dispatch<'a> {
    pub route: &'static str,
    pub body: Option<serde_json::Value>,
    pub upstream_key: &'a str,
}
impl Gateway {
    pub fn new(port: u16, model: &str) -> Result<Self, Denied> {
        Self::scoped(port, &[model])
    }
    fn scoped(port: u16, models: &[&str]) -> Result<Self, Denied> {
        if port == 0 || models.is_empty() || models.len() > 128 {
            return Err(BadRequest);
        }
        let key = Zeroizing::new(secret()?);
        let mut upstream = std::collections::BTreeMap::new();
        for &model in models {
            if model.is_empty()
                || model.len() > 128
                || !model
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || upstream.contains_key(model)
            {
                return Err(BadRequest);
            }
            let private = Zeroizing::new(secret()?);
            if private == key || upstream.values().any(|other| other == &private) {
                return Err(Entropy);
            }
            upstream.insert(model.to_owned(), private);
        }
        Ok(Self {
            turns: None,
            text_client: None,
            #[cfg(unix)]
            access: None,
            port,
            key: Some(key),
            upstream,
        })
    }
    pub fn bind_address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port)
    }
    pub fn revoke(&mut self) {
        self.key = None;
        self.upstream.clear();
        #[cfg(unix)]
        {
            self.access = None;
        }
    }
    pub fn private_key(&self) -> Option<&str> {
        let key = self.key.as_deref()?.as_str();
        #[cfg(unix)]
        if self.access.as_ref().is_some_and(|file| !file.current(key)) {
            return None;
        }
        Some(key)
    }
    pub fn validate(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        supported: &[&str],
    ) -> Result<Dispatch<'_>, Denied> {
        self.authorize(method, path, headers, supported)?
            .finish(body)
    }
    fn authorize(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        supported: &[&str],
    ) -> Result<Authorized<'_>, Denied> {
        if headers.len() > 64 || path.len() > 64 {
            return Err(Limit);
        }
        let (mut host, mut auth, mut origin, mut mime) = (None, None, None, None);
        let mut length = None;
        for &(key, value) in headers {
            if key.len() > 128
                || value.len() > 4096
                || !value.bytes().all(|b| b.is_ascii_graphic() || b == 32)
            {
                return Err(BadRequest);
            }
            let (slot, value) = match key.to_ascii_lowercase().as_str() {
                "host" => (&mut host, value),
                "origin" => (&mut origin, value),
                "authorization" => (&mut auth, value.strip_prefix("Bearer ").ok_or(Forbidden)?),
                "x-api-key" => (&mut auth, value),
                "content-length" => (&mut length, value),
                "content-type" => (&mut mime, value),
                "transfer-encoding" | "content-encoding" | "upgrade" => return Err(BadRequest),
                _ => continue,
            };
            if slot.replace(value).is_some() {
                return Err(BadRequest);
            }
        }
        let host = host.ok_or(Forbidden)?;
        if !(host == format!("localhost:{}", self.port)
            || host == format!("127.0.0.1:{}", self.port))
            || origin.is_some_and(|o| o != format!("http://{host}"))
        {
            return Err(Forbidden);
        }
        let turn = self.authenticate(auth.ok_or(Forbidden)?)?;
        self.private_key().ok_or(Forbidden)?;
        let claude_text = path == "/v1/messages?beta=true";
        let path = if claude_text {
            "/v1/messages"
        } else if path.contains('?') {
            return Err(BadRequest);
        } else {
            path
        };
        let route = [
            "/v1/models",
            "/v1/chat/completions",
            "/v1/completions",
            "/v1/embeddings",
            "/v1/responses",
            "/v1/messages",
            "/v1/messages/count_tokens",
        ]
        .into_iter()
        .find(|p| *p == path)
        .ok_or(Unsupported)?;
        // The beta query selects the strict Claude input and output filters.
        // A plain messages request has the same backend route but no filters.
        let permitted = match self.text_client {
            Some(client @ TextClient::Codex) => route == client.route(),
            Some(TextClient::ClaudeCode) => claude_text,
            None => true,
        };
        if !permitted || !supported.contains(&route) {
            return Err(Unsupported);
        }
        let length = length
            .map(|s| {
                if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(BadRequest);
                }
                let n = s.parse::<usize>().map_err(|_| Limit)?;
                if n > BODY_LIMIT {
                    return Err(Limit);
                }
                Ok(n)
            })
            .transpose()?;
        if route == "/v1/models" {
            if method != "GET" || length.is_some_and(|n| n != 0) {
                return Err(BadRequest);
            }
        } else if method != "POST" || mime != Some("application/json") || length == Some(0) {
            return Err(BadRequest);
        }
        Ok(Authorized {
            gateway: self,
            turn,
            claude_text,
            route,
            length,
        })
    }
}
impl<'a> Authorized<'a> {
    fn finish(self, body: &[u8]) -> Result<Dispatch<'a>, Denied> {
        self.gateway.private_key().ok_or(Forbidden)?;
        if body.len() > BODY_LIMIT {
            return Err(Limit);
        }
        if self.length.is_some_and(|n| n != body.len()) {
            return Err(BadRequest);
        }
        let route = self.route;
        let (body, upstream_key) = if route == "/v1/models" {
            if !body.is_empty() {
                return Err(BadRequest);
            }
            (None, "")
        } else {
            let mut data = rlq_vault::records::parse(body).map_err(|_| BadRequest)?;
            let model = data
                .get("model")
                .and_then(serde_json::Value::as_str)
                .ok_or(Forbidden)?;
            let private = self.gateway.upstream.get(model).ok_or(Forbidden)?;
            if self.claude_text {
                claude::normalize(&mut data)?;
            }
            if self.gateway.text_client == Some(TextClient::Codex) {
                codex::normalize(&mut data)?;
            } else {
                validate_plain_text(route, &data)?;
            }
            if let Some(index) = self.turn {
                let selected = data
                    .get("model")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(Forbidden)?;
                self.gateway
                    .turns
                    .as_ref()
                    .ok_or(Forbidden)?
                    .consume(index, selected)?;
            }
            (Some(data), private.as_str())
        };
        Ok(Dispatch {
            route,
            body,
            upstream_key,
        })
    }
}
#[test]
fn text_clients_restrict_routes_before_body_decoding() -> Result<(), Denied> {
    let mut gateway = Gateway::new(8642, "demo")?;
    let key = gateway.private_key().ok_or(Entropy)?.to_owned();
    let headers = [
        ("host", "localhost:8642"),
        ("X-Api-Key", key.as_str()),
        ("Content-Type", "application/json"),
    ];
    let routes = [
        "/v1/models",
        "/v1/chat/completions",
        "/v1/completions",
        "/v1/embeddings",
        "/v1/responses",
        "/v1/messages",
        "/v1/messages/count_tokens",
    ];
    let beta = "/v1/messages?beta=true";
    let plain = br#"{"model":"demo","messages":[{"role":"user","content":"hello"}]}"#;
    gateway.validate("POST", "/v1/messages", &headers, plain, &routes)?;
    for (mode, allowed) in [
        (TextClient::Codex, "/v1/responses"),
        (TextClient::ClaudeCode, beta),
    ] {
        gateway.text_client = Some(mode);
        for path in routes.into_iter().chain([
            beta,
            "/v1/messages?beta=true&x=1",
            "/v1/messages?beta=%74rue",
            "/v1/responses?beta=true",
        ]) {
            let method = if path == "/v1/models" { "GET" } else { "POST" };
            assert_eq!(
                gateway.authorize(method, path, &headers, &routes).is_ok(),
                path == allowed,
                "{mode:?} {path}"
            );
        }
        assert!(gateway.authorize("POST", allowed, &headers, &[]).is_err());
        assert!(gateway.authorize("POST", allowed, &[], &routes).is_err());
        assert!(
            gateway
                .validate("POST", "/v1/messages", &headers, plain, &routes)
                .is_err()
        );
        assert!(
            gateway
                .validate("POST", beta, &headers, plain, &routes)
                .is_err()
        );
    }
    let body = br#"{"model":"demo","tools":[],"metadata":{"user_id":"private"},"max_tokens":16,
        "stream":true,"system":[{"type":"text","text":"sys"}],
        "messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]}"#;
    let dispatch = gateway.validate("POST", beta, &headers, body, &routes)?;
    assert_eq!(dispatch.route, "/v1/messages");
    assert_eq!(
        dispatch.body,
        Some(
            serde_json::json!({"model":"demo","max_tokens":16,"stream":true,
            "system":"sys","messages":[{"role":"user","content":"hello"}]})
        )
    );
    Ok(())
}
#[test]
fn gateway_rejects_rebinding_and_ambiguous_authority() -> Result<(), Denied> {
    let mut gateway = Gateway::new(8642, "demo")?;
    let key = gateway.private_key().ok_or(Entropy)?.to_owned();
    let mut headers = vec![
        ("host", "localhost:8642"),
        ("X-Api-Key", &key),
        ("Content-Type", "application/json"),
    ];
    let route = "/v1/messages";
    let body = br#"{"model":"demo","messages":[{"role":"user","content":"hello"}]}"#;
    let call = |h: &[(&str, &str)], b: &[u8]| gateway.validate("POST", route, h, b, &[route]);
    assert_ne!(call(&headers, body)?.upstream_key, key);
    assert!(call(&headers, br#"{"model":"other","model":"demo"}"#).is_err());
    assert!(call(&headers, br#"{"model":"other"}"#).is_err());
    assert!(
        gateway
            .validate("POST", route, &headers, body, &[])
            .is_err()
    );
    for evil in [
        r#"{"model":"demo","messages":[{"role":"user","content":[{"image_url":"http://example.org"}]}]}"#,
        r#"{"model":"demo","messages":[{"role":"user","content":"ok"}],"tools":[]}"#,
        r#"{"model":"demo","messages":[{"role":"user","content":"ok","file":"local"}]}"#,
        r#"{"model":"demo","input":"wrong route"}"#,
    ] {
        assert!(call(&headers, evil.as_bytes()).is_err());
    }
    for header in [
        ("Origin", "null"),
        ("Origin", "http://localhost:8642.evil"),
        ("Host", "localhost:8642"),
        ("Authorization", "Bearer second"),
    ] {
        headers.push(header);
        assert!(call(&headers, body).is_err());
        headers.pop();
    }
    gateway.revoke();
    assert!(
        gateway
            .validate("POST", route, &headers, body, &[route])
            .is_err()
    );
    Ok(())
}

/// Pull another chunk only after the preceding one has drained.
/// Transport owners must additionally bound blocking read and write calls.
pub fn relay(
    mut source: impl std::io::Read,
    mut sink: impl std::io::Write,
    deadline: std::time::Instant,
    cancelled: impl Fn() -> bool,
) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let check = || -> std::io::Result<()> {
        if cancelled() {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        if std::time::Instant::now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    };
    let mut buf = [0; 16384];
    loop {
        check()?;
        let n = source.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let mut tail = buf.get(..n).ok_or(ErrorKind::InvalidData)?;
        while !tail.is_empty() {
            check()?;
            let sent = sink.write(tail)?;
            if sent == 0 {
                return Err(ErrorKind::WriteZero.into());
            }
            tail = tail.get(sent..).ok_or(ErrorKind::InvalidData)?;
        }
        sink.flush()?;
    }
}
#[test]
fn bounded_stream_cancel() -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    let mut output = Vec::new();
    let input = vec![1; 65536];
    let until = Instant::now() + Duration::from_secs(10);
    let mut reader = input.as_slice();
    let calls = std::cell::Cell::new(0);
    assert!(
        relay(&mut reader, &mut output, until, || {
            calls.set(calls.get() + 1);
            calls.get() > 2
        })
        .is_err()
    );
    assert_eq!(output.len(), 16384);
    assert_eq!(reader.len(), 49152);
    relay(&mut reader, &mut output, until, || false)?;
    assert_eq!(output, input);
    Ok(())
}

#[cfg(feature = "gateway-http")]
pub mod http;

// Only the text subset has a defined mapping. In particular, never pass
// engine-specific file readers, media fetches or tool definitions through.
#[cfg(all(
    feature = "gateway-http",
    any(target_os = "macos", target_os = "linux")
))]
pub(crate) fn validate_text(route: &str, data: &serde_json::Value) -> Result<(), Denied> {
    if route == "/v1/responses" && data.get("input").is_some_and(serde_json::Value::is_array) {
        return codex::validate(data);
    }
    validate_plain_text(route, data)
}

fn validate_plain_text(route: &str, data: &serde_json::Value) -> Result<(), Denied> {
    let field = match route {
        "/v1/completions" => "prompt",
        "/v1/embeddings" | "/v1/responses" => "input",
        "/v1/chat/completions" | "/v1/messages" | "/v1/messages/count_tokens" => "messages",
        _ => return Err(Unsupported),
    };
    let object = data.as_object().ok_or(BadRequest)?;
    for (k, v) in object {
        let allowed = match k.as_str() {
            "model" => true,
            k if k == field => {
                if field == "messages" {
                    v.as_array().is_some_and(|a| {
                        !a.is_empty()
                            && a.len() <= 1024
                            && a.iter().all(|m| {
                                m.as_object().is_some_and(|o| o.len() == 2)
                                    && matches!(
                                        m.get("role").and_then(|r| r.as_str()),
                                        Some("system" | "assistant" | "user")
                                    )
                                    && m.get("content").is_some_and(|c| c.is_string())
                            })
                    })
                } else {
                    v.is_string()
                }
            }
            _ if matches!(route, "/v1/embeddings" | "/v1/messages/count_tokens") => false,
            "stream" => v.is_boolean(),
            "temperature" => v.as_f64().is_some_and(|n| (0.0..=2.0).contains(&n)),
            "top_p" => v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
            "max_tokens" if route != "/v1/responses" => {
                v.as_u64().is_some_and(|n| (1..=65536).contains(&n))
            }
            "max_output_tokens" if route == "/v1/responses" => {
                v.as_u64().is_some_and(|n| (1..=65536).contains(&n))
            }
            "system" if route == "/v1/messages" => v.is_string(),
            _ => false,
        };
        if !allowed {
            return Err(Unsupported);
        }
    }
    if !object.contains_key(field) {
        return Err(BadRequest);
    }
    Ok(())
}

#[test]
fn declared_and_received_lengths_must_agree() -> Result<(), Denied> {
    let g = Gateway::new(8642, "demo")?;
    let path = "/v1/completions";
    let payload = br#"{"model":"demo","prompt":"hi"}"#;
    let key = g.private_key().ok_or(Entropy)?;
    let token = format!("Bearer {key}");
    let mut h = vec![
        ("host", "localhost:8642"),
        ("authorization", token.as_str()),
        ("content-type", "application/json"),
    ];
    for n in ["0", "1", "+30", "4194305", "18446744073709551616", "1,1"] {
        h.push(("content-length", n));
        assert!(g.validate("POST", path, &h, payload, &[path]).is_err());
        h.pop();
    }
    let n = payload.len().to_string();
    h.push(("content-length", &n));
    assert!(g.validate("POST", path, &h, payload, &[path]).is_ok());
    h.push(("Content-Length", &n));
    assert!(g.validate("POST", path, &h, payload, &[path]).is_err());
    Ok(())
}

impl Gateway {
    pub fn chat_request(
        &self,
        prompt: &str,
        turns: &[[String; 2]],
    ) -> Result<Dispatch<'_>, Denied> {
        if self.upstream.len() != 1 {
            return Err(Forbidden);
        }
        let model = self.upstream.keys().next().ok_or(Forbidden)?;
        let path = "/v1/chat/completions";
        let mut messages = Vec::new();
        for [question, answer] in turns {
            messages.push(serde_json::json!({"role":"user","content":question}));
            messages.push(serde_json::json!({"role":"assistant","content":answer}));
        }
        messages.push(serde_json::json!({"role":"user","content":prompt}));
        let body = serde_json::to_vec(
            &serde_json::json!({"model":model,"stream":true,"messages":messages}),
        )
        .map_err(|_| Denied::BadRequest)?;
        self.validate(
            "POST",
            path,
            &[
                ("host", &self.bind_address().to_string()),
                ("x-api-key", self.private_key().ok_or(Denied::Forbidden)?),
                ("content-type", "application/json"),
            ],
            &body,
            &[path],
        )
    }
}
