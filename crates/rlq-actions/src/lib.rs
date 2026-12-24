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
