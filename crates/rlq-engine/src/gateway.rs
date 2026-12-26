//! Validate decoded HTTP requests before dispatch. Never forward client headers.
use std::net::{Ipv4Addr, SocketAddrV4};
use subtle::ConstantTimeEq;

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    BadRequest,
    Forbidden,
    Unsupported,
    Limit,
    Entropy,
}
use Denied::*;
pub struct Gateway {
    port: u16,
    key: Option<String>,
    upstream: String,
    model: String,
}
pub(crate) fn secret() -> Result<String, Denied> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Entropy)?;
    Ok(rlq_vault::records::digest(&bytes))
}
pub struct Dispatch<'a> {
    pub route: &'static str,
    pub body: Option<serde_json::Value>,
    pub upstream_key: &'a str,
}
impl Gateway {
    pub fn new(port: u16, model: &str) -> Result<Self, Denied> {
        if port == 0
            || model.is_empty()
            || model.len() > 128
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(BadRequest);
        }
        let key = secret()?;
        let upstream = secret()?;
        if key == upstream {
            return Err(Entropy);
        }
        Ok(Self {
            port,
            key: Some(key),
            upstream,
            model: model.into(),
        })
    }
    pub fn bind_address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port)
    }
    pub fn revoke(&mut self) {
        self.key = None
    }
    pub fn private_key(&self) -> Option<&str> {
        self.key.as_deref()
    }
    pub fn validate(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        supported: &[&str],
    ) -> Result<Dispatch<'_>, Denied> {
        if body.len() > 4 * 1024 * 1024 || headers.len() > 64 || path.len() > 64 {
            return Err(Limit);
        }
        let (mut host, mut auth, mut origin, mut mime) = (None, None, None, None);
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
            || !bool::from(
                self.key
                    .as_ref()
                    .ok_or(Forbidden)?
                    .as_bytes()
                    .ct_eq(auth.ok_or(Forbidden)?.as_bytes()),
            )
        {
            return Err(Forbidden);
        }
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
        if !supported.contains(&route) {
            return Err(Unsupported);
        }
        let body = if route == "/v1/models" {
            if method != "GET" || !body.is_empty() {
                return Err(BadRequest);
            }
            None
        } else {
            if method != "POST" || mime != Some("application/json") {
                return Err(BadRequest);
            }
            let data = rlq_vault::records::parse(body).map_err(|_| BadRequest)?;
            if data.get("model").and_then(serde_json::Value::as_str) != Some(self.model.as_str()) {
                return Err(Forbidden);
            }
            validate_text(route, &data)?;
            Some(data)
        };
        Ok(Dispatch {
            route,
            body,
            upstream_key: &self.upstream,
        })
    }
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
fn validate_text(route: &str, data: &serde_json::Value) -> Result<(), Denied> {
    let field = match route {
        "/v1/completions" => "prompt",
        "/v1/embeddings" | "/v1/responses" => "input",
        _ => "messages",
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
