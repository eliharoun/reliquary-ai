#![forbid(unsafe_code)]
use fluent::{FluentBundle, FluentResource, fluent_args};
pub enum Message {
    Start,
    Help,
    Invalid,
    Version,
}
pub fn english(message: Message) -> Option<String> {
    translate(match message {
        Message::Start => "start",
        Message::Help => "help",
        Message::Invalid => "invalid",
        Message::Version => "version",
    })
}
pub fn translate(key: &str) -> Option<String> {
    let mut bundle = FluentBundle::new(vec!["en".parse().ok()?]);
    bundle.set_use_isolating(false);
    bundle
        .add_resource(
            FluentResource::try_new(include_str!("../../../locales/en/bootstrap.ftl").to_owned())
                .ok()?,
        )
        .ok()?;
    let pattern = bundle.get_message(key)?.value()?;
    let args = fluent_args!["version"=>env!("CARGO_PKG_VERSION")];
    let mut errors = Vec::new();
    let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
    errors.is_empty().then(|| text.into_owned())
}

mod contract;
pub use contract::*;
#[cfg(unix)]
mod local;
#[cfg(unix)]
pub use local::*;

pub fn archive_name(path: &str) -> Result<String> {
    Ok(rlq_vault::paths::slug(
        std::path::Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Fault::Invalid)?,
    ))
}
pub fn default_home() -> Result<std::path::PathBuf> {
    Ok(directories::BaseDirs::new()
        .ok_or(Fault::Invalid)?
        .config_dir()
        .join("reliquary-ai"))
}

#[cfg(all(unix, feature = "https"))]
mod remote;

#[cfg(feature = "https")]
pub fn transfer_cancellation() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    rlq_source::hub::cancellation()
}

/// Bind one credential source to an approval. Never fall back on invalid input.
pub fn select_cached_token(allowed: bool) -> bool {
    allowed && std::env::var_os("HF_TOKEN").is_none()
}

pub fn display_time(seconds: i64) -> Option<String> {
    jiff::Timestamp::from_second(seconds)
        .ok()
        .map(|stamp| stamp.to_string())
}

/// Fixed route map for the private chat transport. No file lookup.
pub fn chat_asset(route: &str) -> Option<(&'static str, String)> {
    match route {
        "/chat.js" => Some((
            "text/javascript; charset=utf-8",
            include_str!("../chat/chat.js").into(),
        )),
        "/chat.css" => Some((
            "text/css; charset=utf-8",
            include_str!("../chat/chat.css").into(),
        )),
        "/" => {
            let mut page = include_str!("../chat/index.html").to_owned();
            for key in [
                "chat-title",
                "chat-input",
                "chat-send",
                "chat-clear",
                "chat-failure",
            ] {
                let escaped = translate(key)?
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                page = page.replace(&format!("{{{{{key}}}}}"), &escaped);
            }
            Some(("text/html; charset=utf-8", page))
        }
        _ => None,
    }
}
#[test]
fn f24_fixed_assets() {
    assert!(
        chat_asset("/").is_some_and(|(_, html)| !html.contains("{{") && !html.contains("https:"))
    );
    assert!(chat_asset("/../chat.js").is_none());
}
