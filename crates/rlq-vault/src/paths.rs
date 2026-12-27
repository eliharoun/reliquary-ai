use caseless::Caseless;
use unicode_normalization::UnicodeNormalization;

fn portable(s: &str) -> bool {
    !s.is_empty() && !s.ends_with([' ','.']) &&
 !s.chars().any(|c|c.is_control() || matches!(c,'/'|'\\'|':'|'<'|'>'|'|'|'?'|'*'|'"'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}'))
}
/// Compatibility and case comparison only. Never use the folded text as an identifier.
pub fn comparison_key(s: &str) -> String {
    s.nfkc().default_case_fold().nfkc().collect()
}

pub fn component(s: &str) -> bool {
    if s.len() > 255 || !portable(s) {
        return false;
    }
    let normalized = comparison_key(s);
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

// A flat ordering avoids recursively dropping one tree node per hostile
// component. NUL sorts before all valid name bytes, keeping descendants
// adjacent to their parent even when another path starts with "parent-".
pub fn distinct<'a>(paths: impl IntoIterator<Item = &'a str>) -> bool {
    let mut names = Vec::new();
    for path in paths {
        if !valid(path) || names.try_reserve(1).is_err() {
            return false;
        }
        let key: String = path
            .nfkc()
            .default_case_fold()
            .nfkc()
            .map(|c| if c == '/' { '\0' } else { c })
            .collect();
        names.push((key, path));
    }
    names.sort_unstable();
    for pair in names.windows(2) {
        let [(left, a), (right, b)] = pair else {
            return false;
        };
        let mut separate = false;
        for ((x, y), (original, other)) in left
            .split('\0')
            .zip(right.split('\0'))
            .zip(a.split('/').zip(b.split('/')))
        {
            if x != y {
                separate = true;
                break;
            }
            if original != other {
                return false;
            }
        }
        if !separate {
            // Identical paths, or a file in place of a directory.
            return false;
        }
    }
    true
}

pub(crate) const PAYLOAD_DEPTH: usize = 64;

/// Apply writer limits only to selected payloads. The portable reader can
/// still validate deeper paths, including names excluded from a download.
pub fn payload_set<'a>(paths: impl IntoIterator<Item = &'a str>) -> bool {
    let mut names = Vec::new();
    let mut space = 16usize << 20;
    for path in paths {
        if names.len() >= 65536
            || path.len() > 4096 - "files/".len()
            || path.split('/').count() > PAYLOAD_DEPTH
            || names.try_reserve(1).is_err()
        {
            return false;
        }
        // One SHA-256 line includes the two spaces, archive prefix and LF.
        let Some(left) = space.checked_sub(64 + 2 + "files/".len() + path.len() + 1) else {
            return false;
        };
        space = left;
        names.push(path);
    }
    !names.is_empty() && distinct(names)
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
