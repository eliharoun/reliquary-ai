use caseless::Caseless;
use std::collections::BTreeMap;
use unicode_normalization::UnicodeNormalization;

fn portable(s: &str) -> bool {
    !s.is_empty() && !s.ends_with([' ','.']) &&
 !s.chars().any(|c|c.is_control() || matches!(c,'/'|'\\'|':'|'<'|'>'|'|'|'?'|'*'|'"'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}'))
}
pub fn component(s: &str) -> bool {
    if s.len() > 255 || !portable(s) {
        return false;
    }
    let normalized = s.nfkc().default_case_fold().nfkc().collect::<String>();
    if !portable(&normalized) {
        return false;
    }
    let base = normalized.split('.').next().unwrap_or_default().trim_end();
    !matches!(
        base,
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
    ) && !["com", "lpt"].iter().any(|p| {
        base.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && ("1"..="9").contains(&n))
    })
}
pub fn valid(path: &str) -> bool {
    path.len() <= 4096 && path.split('/').all(component)
}

#[derive(Default)]
struct Node<'a> {
    spelling: &'a str,
    file: bool,
    children: BTreeMap<String, Node<'a>>,
}
pub fn distinct<'a>(paths: impl IntoIterator<Item = &'a str>) -> bool {
    let mut root = Node::default();
    for path in paths {
        if !valid(path) {
            return false;
        }
        let mut node = &mut root;
        for part in path.split('/') {
            if node.file {
                return false;
            }
            let key = part.nfkc().default_case_fold().nfkc().collect();
            node = node.children.entry(key).or_insert_with(|| Node {
                spelling: part,
                ..Node::default()
            });
            if node.spelling != part {
                return false;
            }
        }
        if node.file || !node.children.is_empty() {
            return false;
        }
        node.file = true;
    }
    true
}

pub fn slug(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let mut base = lower
        .strip_suffix("-gguf")
        .unwrap_or(&lower)
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    base.truncate(base.trim_end_matches('.').len());
    if !component(&base) {
        base.truncate(58);
        base = format!("model-{}", base.trim_end_matches('.'));
    }
    base
}

/// Deterministic candidate paths, shortest first. A matching authenticated
/// existing seal is handled by the caller before trying any longer suffix.
pub fn locations(
    repository: &str,
    publisher: Option<&str>,
    revision: &str,
    variant: &str,
    record: &str,
) -> Option<Vec<String>> {
    let lower_hex = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    if !matches!(revision.len(), 40 | 64)
        || !lower_hex(revision)
        || record.len() != 64
        || !lower_hex(record)
    {
        return None;
    }
    let mut name = slug(repository);
    if let Some(publisher) = publisher {
        let suffix = slug(publisher);
        let suffix = suffix.get(..suffix.len().min(30))?;
        name.truncate(63 - suffix.len());
        name.push('-');
        name.push_str(suffix);
    }
    let base = format!("models/{name}/{}-{}", revision.get(..12)?, slug(variant));
    let mut options = vec![base.clone()];
    for n in (12..=64).step_by(4) {
        options.push(format!("{base}-{}", record.get(..n)?));
    }
    options.iter().all(|p| valid(p)).then_some(options)
}
