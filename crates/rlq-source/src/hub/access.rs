//! Inspect bounded response prefixes before staging or restarting a file.
//! Replay inspected bytes exactly once through the normal digest path.
use super::{Error, Result};
use std::io::{Chain, Cursor, Read};

pub(super) const LIMIT: usize = 4096;
pub(super) type Screened<R> = Chain<Cursor<Vec<u8>>, R>;

pub(super) fn check(bytes: &[u8], direct_start: bool) -> Result<()> {
    let prefix = bytes.get(..LIMIT).unwrap_or(bytes);
    let text = String::from_utf8_lossy(prefix).to_ascii_lowercase();
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    // Preserve the direct binary source's stricter first-byte contract.
    // A later range may legitimately start with an arbitrary byte.
    if direct_start
        && (text.starts_with('<')
            || text.contains("sign in to continue")
            || text.contains("accept the terms"))
    {
        return Err(Error::Restricted);
    }
    let page = [
        "<!doctype html",
        "<html",
        "<head>",
        "<body",
        "<form",
        "<title>",
    ]
    .iter()
    .any(|s| text.starts_with(s));
    let message = text
        .strip_prefix('{')
        .map(str::trim_start)
        .is_some_and(|s| {
            [
                "\"error\"",
                "\"message\"",
                "\"detail\"",
                "\"error_description\"",
            ]
            .iter()
            .any(|name| s.starts_with(name))
        });
    let prompts = [
        "sign in to continue",
        "sign in to access",
        "log in to continue",
        "log in to access",
        "please sign in",
        "please log in",
        "authentication required",
        "access denied",
        "you must be authenticated",
        "you must accept the terms",
        "accept the terms to access",
        "accept the license to access",
        "accept the licence to access",
        "access to this model is restricted",
        "access to this repository is restricted",
        "gatedrepo",
    ];
    if page
        || prompts
            .iter()
            .any(|prompt| text.starts_with(prompt) || (message && text.contains(prompt)))
    {
        return Err(Error::Restricted);
    }
    Ok(())
}

pub(super) fn inspect<R: Read>(mut body: R, size: u64, direct_start: bool) -> Result<Screened<R>> {
    let wanted = size.min(LIMIT as u64);
    let mut bytes = Vec::with_capacity(wanted as usize);
    let result = body.by_ref().take(wanted).read_to_end(&mut bytes);
    // A server can close early after sending a challenge. Never convert
    // observed access restrictions into a retry on a short read.
    check(&bytes, direct_start)?;
    if result.is_err() || bytes.len() as u64 != wanted {
        return Err(Error::Interrupted);
    }
    Ok(Cursor::new(bytes).chain(body))
}

// An ignored range is never appended. Check the available prefix even
// when the connection closes before the declared length is received.
pub(super) fn ignored_range(body: impl Read) -> Error {
    match inspect(body, LIMIT as u64, false) {
        Err(Error::Restricted) => Error::Restricted,
        _ => Error::Restart,
    }
}

#[test]
fn split_or_truncated_access_prompts_are_terminal() -> Result<()> {
    for page in [
        b"\xef\xbb\xbf  <HTML>login</HTML>".as_slice(),
        br#"{ "error": "Sign in to continue" }"#,
        b"Authentication required",
        b"Please log in to access the model",
    ] {
        for i in 0..=page.len() {
            let (a, b) = page.split_at(i);
            assert!(matches!(
                inspect(a.chain(b), 8192, false),
                Err(Error::Restricted)
            ));
        }
    }
    for data in [
        b"<\x00\xff".as_slice(),
        b"<s>[INST]",
        b"# Terms\nPlease sign in to access the publisher portal.",
        br#"{"license":"custom","notes":"accept the terms"}"#,
        &vec![42; LIMIT + 31],
    ] {
        let mut output = vec![];
        inspect(data, data.len() as u64, false)?
            .read_to_end(&mut output)
            .map_err(|_| Error::Invalid)?;
        assert_eq!(output, data);
    }
    assert!(matches!(
        inspect(&b"GGUF"[..], 8, false),
        Err(Error::Interrupted)
    ));
    Ok(())
}
