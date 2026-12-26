//! Editorial notes are local and never determine access or selection.
use crate::{Fault, LicenceReview, Result, locale::fixed_english};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guide {
    format: u32,
    reviewed_utc: String,
    labels: BTreeMap<String, Note>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    note: String,
    reference: String,
}

pub(super) fn review(label: Option<&str>) -> Result<LicenceReview> {
    let guide: Guide =
        toml::from_str(include_str!("../../../data/licences.toml")).map_err(|_| Fault::Invalid)?;
    if guide.format != 1 || guide.reviewed_utc.parse::<jiff::civil::Date>().is_err() {
        return Err(Fault::Invalid);
    }
    let note = label.and_then(|label| guide.labels.get(&label.to_ascii_lowercase()));
    let key = note.map_or("unknown-licence", |n| n.note.as_str());
    Ok(LicenceReview {
        summary: fixed_english(key).ok_or(Fault::Invalid)?,
        reference: note.map(|n| n.reference.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_labels_select_bundled_references() -> Result<()> {
        for label in [
            None,
            Some("mit-other"),
            Some("MIT OR Apache-2.0"),
            Some("https://example.org"),
            Some("custom"),
        ] {
            let item = review(label)?;
            assert!(item.reference.is_none());
            assert_eq!(
                item.summary,
                fixed_english("unknown-licence").ok_or(Fault::Invalid)?
            );
        }
        for (label, link) in [
            ("Apache-2.0", "https://www.apache.org/licenses/LICENSE-2.0"),
            ("MIT", "https://opensource.org/license/mit"),
            ("cc-by-4.0", "https://creativecommons.org/licenses/by/4.0/"),
        ] {
            let item = review(Some(label))?;
            assert_eq!(item.reference.as_deref(), Some(link));
            assert!(!item.summary.is_empty());
        }
        Ok(())
    }
}
