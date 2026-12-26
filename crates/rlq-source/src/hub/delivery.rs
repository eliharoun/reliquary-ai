//! Only refresh an already expired delivery redirect from the pinned origin.
//! Never interpret a delivery error, challenge or denial as expiry.
use super::*;

// Classify bounded decoding layers without changing the signed request.
// Reject ambiguous deeper encodings instead of dispatching them.
fn decoded(value: &str) -> Result<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    let mut text = Cow::Borrowed(value);
    for _ in 0..3 {
        let next = percent_encoding::percent_decode_str(&text)
            .decode_utf8()
            .map_err(|_| Error::Restricted)?;
        match next {
            Cow::Borrowed(_) => break,
            Cow::Owned(value) => text = Cow::Owned(value),
        }
    }
    if text.chars().any(char::is_control)
        || text
            .as_bytes()
            .windows(3)
            .any(|part| matches!(part,[b'%',a,b] if a.is_ascii_hexdigit() && b.is_ascii_hexdigit()))
    {
        return Err(Error::Restricted);
    }
    Ok(text)
}

fn gate(segment: &str) -> bool {
    let name = segment.trim().to_ascii_lowercase().replace('_', "-");
    let stem = name
        .strip_suffix(".html")
        .or_else(|| name.strip_suffix(".htm"))
        .unwrap_or(&name);
    matches!(
        stem,
        "login"
            | "log-in"
            | "signup"
            | "sign-up"
            | "terms"
            | "authorize"
            | "signin"
            | "sign-in"
            | "consent"
            | "accept-terms"
            | "terms-acceptance"
            | "accept-license"
            | "accept-licence"
            | "license-acceptance"
            | "licence-acceptance"
            | "verify-identity"
            | "identity-verification"
            | "identity-check"
            | "authentication-required"
            | "access-denied"
            | "login-required"
            | "consent-required"
            | "interaction-required"
    )
}

pub(super) fn challenge(next: &Url) -> Result<bool> {
    if decoded(next.path())?
        .split(['/', '\\', '?', '#', ';'])
        .any(gate)
    {
        return Ok(true);
    }
    for (name, value) in next.query_pairs() {
        let name = decoded(&name)?;
        if gate(&name) {
            return Ok(true);
        }
        // Opaque signatures and ordinary file names are not UI instructions.
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "prompt" | "action" | "step" | "error" | "challenge" | "screen" | "flow" | "mode"
        ) && decoded(&value)?
            .split([' ', '+', '/', '\\', ';', ',', '?', '#'])
            .any(gate)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn check(next: &Url, origin_date: Option<&str>, now: SystemTime) -> Result<bool> {
    target(next)?;
    if challenge(next)? {
        return Err(Error::Restricted);
    }
    if next.host_str() == Some(HOST) {
        return Ok(false);
    }
    let mut expires = None;
    let mut signature = false;
    let mut key = false;
    let mut other = false;
    for (name, value) in next.query_pairs() {
        match name.as_ref() {
            "Expires"
                if expires.is_none()
                    && value.len() <= 12
                    && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                expires = Some(value.parse::<u64>().map_err(|_| Error::Restricted)?);
            }
            "Signature" if !signature && !value.is_empty() => signature = true,
            "Key-Pair-Id" if !key && !value.is_empty() => key = true,
            "Expires" | "Signature" | "Key-Pair-Id" => return Err(Error::Restricted),
            _ => other = true,
        }
    }
    let Some(end) = expires else { return Ok(false) };
    let time = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .map_err(|_| Error::Restricted)
    };
    if end > time(now)? {
        return Ok(false);
    }
    let origin = origin_date
        .and_then(|d| httpdate::parse_http_date(d).ok())
        .ok_or(Error::Restricted)?;
    if other || !signature || !key || end > time(origin)? {
        return Err(Error::Restricted);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_needs_agreement_and_an_unambiguous_delivery_link() -> Result<()> {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let date = httpdate::fmt_http_date(now);
        let early = httpdate::fmt_http_date(now - Duration::from_secs(120));
        let url=Url::parse("https://cdn-lfs.huggingface.co/blob?Expires=1699999999&Signature=test&Key-Pair-Id=test").map_err(|_|Error::Invalid)?;
        assert!(check(&url, Some(&date), now)?);
        for missing in [None, Some(early.as_str()), Some("invalid")] {
            assert_eq!(check(&url, missing, now), Err(Error::Restricted));
        }
        for suffix in [
            "&Expires=1699999000",
            "&Signature=second",
            "&terms=accept",
            "&Key-Pair-Id=second",
        ] {
            let bad = Url::parse(&format!("{url}{suffix}")).map_err(|_| Error::Invalid)?;
            assert_eq!(check(&bad, Some(&date), now), Err(Error::Restricted));
        }
        Ok(())
    }
}

#[test]
fn gate_detection_precedes_host_and_expiry_shortcuts() -> Result<()> {
    for host in [HOST, "cdn-lfs.huggingface.co"] {
        for item in [
            "login",
            "%256cogin",
            "%2525256cogin",
            "lo%00gin",
            "file?step=consent%0a",
            "file?mode=preview&mode=sign-up",
            "SIGN_IN",
            "sign-in.html",
            "authorize;source=hub",
            "file?terms=accept",
            "file?%2574erms=accept",
            "file?prompt=login",
            "file?action=accept%2Dlicense",
            "file?step=verify_identity",
            "file?error=access_denied",
            "file?license_acceptance=required",
            "file?Expires=4102444800&prompt=consent",
            "file?prompt=select_account+login",
        ] {
            let url = Url::parse(&format!("https://{host}/{item}")).map_err(|_| Error::Invalid)?;
            assert_eq!(
                check(&url, None, SystemTime::UNIX_EPOCH),
                Err(Error::Restricted),
                "{item}"
            );
        }
        for item in [
            "file?license=custom",
            "terms-of-use.md",
            "login-model.gguf",
            "blob?Expires=4102444800&Signature=login&Key-Pair-Id=example",
            "blob?response-content-disposition=attachment%3Bfilename%3Dterms.txt",
        ] {
            let url = Url::parse(&format!("https://{host}/{item}")).map_err(|_| Error::Invalid)?;
            assert_eq!(check(&url, None, SystemTime::UNIX_EPOCH), Ok(false));
        }
    }
    Ok(())
}
