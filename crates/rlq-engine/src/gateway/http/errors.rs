//! Render only fixed messages. Never interpolate a route, model, body, key or backend failure.
use super::{Body, Denied, StatusCode};
use fluent::{FluentBundle, FluentResource};
use std::sync::OnceLock;

fn render(code: &str) -> Option<String> {
    let mut bundle = FluentBundle::new(vec!["en".parse().ok()?]);
    let messages = include_str!("../../../../../locales/en/gateway.ftl");
    bundle
        .add_resource(FluentResource::try_new(messages.to_owned()).ok()?)
        .ok()?;
    let pattern = bundle.get_message(&code.replace('_', "-"))?.value()?;
    let mut errors = vec![];
    let text = bundle.format_pattern(pattern, None, &mut errors);
    errors.is_empty().then(|| text.into_owned())
}

pub(super) fn response(error: Denied) -> (StatusCode, &'static str, Body) {
    use StatusCode as S;
    static UNAVAILABLE: OnceLock<String> = OnceLock::new();
    static FORBIDDEN: OnceLock<String> = OnceLock::new();
    static LIMIT: OnceLock<String> = OnceLock::new();
    static UNSUPPORTED: OnceLock<String> = OnceLock::new();
    static INTERNAL: OnceLock<String> = OnceLock::new();
    static INVALID: OnceLock<String> = OnceLock::new();
    let (status, code, cache) = match error {
        Denied::Unavailable => (S::SERVICE_UNAVAILABLE, "service_unavailable", &UNAVAILABLE),
        Denied::Forbidden => (S::FORBIDDEN, "access_denied", &FORBIDDEN),
        Denied::Limit => (S::PAYLOAD_TOO_LARGE, "request_limit", &LIMIT),
        Denied::Unsupported => (S::NOT_IMPLEMENTED, "unsupported_operation", &UNSUPPORTED),
        Denied::Entropy => (S::INTERNAL_SERVER_ERROR, "internal_error", &INTERNAL),
        Denied::BadRequest => (S::BAD_REQUEST, "invalid_request", &INVALID),
    };
    let body = cache.get_or_init(|| {
        let message = render(code).unwrap_or_else(|| code.to_owned());
        serde_json::json!({"error":{"code":code,"message":message}}).to_string()
    });
    (status, "application/json", Body::from(body.as_str()))
}

#[test]
fn all_denials_have_bounded_plain_messages() -> std::io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let mut seen = std::collections::BTreeSet::new();
            for (error, expected) in [
                (Denied::Unavailable, 503),
                (Denied::Forbidden, 403),
                (Denied::Limit, 413),
                (Denied::Unsupported, 501),
                (Denied::Entropy, 500),
                (Denied::BadRequest, 400),
            ] {
                let (status, mime, body) = response(error);
                assert_eq!(status.as_u16(), expected);
                assert_eq!(mime, "application/json");
                let bytes = axum::body::to_bytes(body, 512)
                    .await
                    .map_err(std::io::Error::other)?;
                let json: serde_json::Value = serde_json::from_slice(&bytes)?;
                let field = |key| json.get("error")?.get(key)?.as_str();
                let code = field("code").ok_or(std::io::ErrorKind::InvalidData)?;
                let text = field("message").ok_or(std::io::ErrorKind::InvalidData)?;
                assert!(seen.insert(code.to_string()));
                assert_ne!(code, text);
                assert!(text.ends_with('.') && !text.chars().any(char::is_control));
            }
            Ok(())
        })
}
