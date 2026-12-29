//! Validate original spelling before Windows path parsing can discard components.
use crate::paths;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalPath<'a> {
    pub drive: char,
    pub parts: Vec<&'a str>,
}

pub(crate) fn parse(path: &str) -> Option<LocalPath<'_>> {
    let mut characters = path.chars();
    let drive = characters.next()?.to_ascii_uppercase();
    if !drive.is_ascii_uppercase() || characters.next()? != ':' || characters.next()? != '\\' {
        return None;
    }
    let mut parts = Vec::new();
    if !characters.as_str().is_empty() {
        for component in characters.as_str().split('\\') {
            if parts.len() == 64 || !paths::component(component) {
                return None;
            }
            parts.push(component);
        }
    }
    Some(LocalPath { drive, parts })
}

#[cfg(test)]
#[test]
fn absolute_drive_spelling_is_checked_before_normalization() {
    assert_eq!(
        parse(r"d:\Vault 1\Café"),
        Some(LocalPath {
            drive: 'D',
            parts: vec!["Vault 1", "Café"]
        })
    );
    assert_eq!(
        parse(r"D:\"),
        Some(LocalPath {
            drive: 'D',
            parts: vec![]
        })
    );
    for path in [
        r"\vault",
        r"\\host\share",
        r"\\?\D:\vault",
        r"\\.\PhysicalDrive0",
        r"D:relative",
        r"D:/vault",
        r"D:\a/b",
        r"d:\x\..\y",
        r"D:\.\x",
        r"d:\x\\z",
        r"d:\foo\",
        r"C:\foo:alternate",
        r"C:\LPT².bin",
        r"D:\name.",
        r"C:\x ",
        r"1:\bad",
        "C:\\x\u{202e}",
    ] {
        assert!(parse(path).is_none(), "{path:?}");
    }
    assert!(parse(&format!(r"C:\{}", vec!["a"; 65].join("\\"))).is_none());
}

/// Distinguish a genuine missing entry from another spelling of the same
/// name. Windows can resolve short names and fold case during an open.
pub(super) struct ExactName<'a> {
    expected: &'a str,
    folded: String,
    found: bool,
}

impl<'a> ExactName<'a> {
    pub(super) fn new(expected: &'a str) -> Self {
        Self {
            expected,
            folded: paths::comparison_key(expected),
            found: false,
        }
    }

    pub(super) fn observe(&mut self, name: &str) -> Result<(), super::Failure> {
        if name == self.expected && !self.found {
            self.found = true;
            return Ok(());
        }
        // Repeated ancestor checks encounter the same large sets of ASCII
        // names. Fold these without allocating a fresh Unicode string.
        let collision = if name.is_ascii() {
            name.eq_ignore_ascii_case(&self.folded)
        } else {
            paths::comparison_key(name) == self.folded
        };
        if collision {
            return Err(super::Failure::io(std::io::ErrorKind::InvalidData));
        }
        Ok(())
    }

    pub(super) fn found(&self) -> bool {
        self.found
    }
}

#[cfg(test)]
#[test]
fn exact_windows_directory_membership() -> Result<(), super::Failure> {
    let mut name = ExactName::new("Café");
    name.observe("other")?;
    assert!(!name.found());
    name.observe("Café")?;
    assert!(name.found());
    for spelling in ["Café", "CAFÉ", "Cafe\u{301}"] {
        assert!(name.observe(spelling).is_err());
    }
    assert!(ExactName::new("Vault").observe("vault").is_err());
    assert!(ExactName::new("Straße").observe("STRASSE").is_err());
    assert!(ExactName::new("STRASSE").observe("Straße").is_err());
    let mut short = ExactName::new("RELIQU~1");
    short.observe("ReliquaryModels")?;
    assert!(!short.found());
    Ok(())
}
