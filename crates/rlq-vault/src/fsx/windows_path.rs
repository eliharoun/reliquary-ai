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
