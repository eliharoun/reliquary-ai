use fluent::{FluentArgs, FluentBundle, FluentResource, fluent_args};
const EN: &str = include_str!("../../../locales/en/bootstrap.ftl");
const XA: &str = include_str!("../../../locales/en-XA/bootstrap.ftl");
fn render(source: &str, tag: &str, key: &str, args: &FluentArgs<'_>) -> Option<String> {
    let mut bundle = FluentBundle::new(vec![tag.parse().ok()?]);
    bundle.set_use_isolating(false);
    bundle
        .add_resource(FluentResource::try_new(source.to_owned()).ok()?)
        .ok()?;
    let pattern = bundle.get_message(key)?.value()?;
    let mut errors = vec![];
    let text = bundle.format_pattern(pattern, Some(args), &mut errors);
    errors.is_empty().then(|| text.into_owned())
}
fn language() -> String {
    std::env::var("RELIQUARY_LANGUAGE").unwrap_or_default()
}
fn message(lang: &str, key: &str, args: &FluentArgs<'_>) -> Option<String> {
    let fallback = || render(EN, "en", key, args);
    match lang {
        "en-XA" => {
            let value = render(XA, "en", key, args).or_else(fallback)?;
            Some(
                value
                    .lines()
                    .map(|line| {
                        if line.trim().is_empty() {
                            String::new()
                        } else {
                            format!("⟦{line}{}⟧", "·".repeat(line.chars().count() / 4))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        _ => fallback(),
    }
}
pub fn translate(key: &str) -> Option<String> {
    message(
        &language(),
        key,
        &fluent_args!["version"=>env!("CARGO_PKG_VERSION")],
    )
}
pub(super) fn fixed_english(key: &str) -> Option<String> {
    message(
        "en",
        key,
        &fluent_args!["version"=>env!("CARGO_PKG_VERSION")],
    )
}
pub fn model_count(count: usize) -> Option<String> {
    message(
        &language(),
        "model-count",
        &fluent_args!["count"=>u32::try_from(count).ok()?],
    )
}
pub fn history_date(raw: &str) -> Option<String> {
    let time = raw.parse::<jiff::Timestamp>().ok()?.to_string();
    let date = time.strip_suffix('Z')?.replace('T', " ");
    message(&language(), "history-utc", &fluent_args!["date"=>date])
}
#[test]
fn fallback_plural_dates() {
    let count = |lang, n: u32| message(lang, "model-count", &fluent_args!["count"=>n]);
    assert_eq!(count("fr-unknown", 1).as_deref(), Some("One model"));
    assert_eq!(count("en", 2).as_deref(), Some("2 models"));
    assert!(count("en-XA", 2).is_some_and(|s| s.contains("mōdēls")));
    assert!(message("en-XA", "help", &fluent_args![]).is_some_and(|s| s.contains("⟦")));
    assert!(history_date("2025-01-01T00:30:00+01:00").is_some_and(|s| s.contains("2024-12-31")));
    assert!(history_date("bad\u{1b}").is_none());
}
