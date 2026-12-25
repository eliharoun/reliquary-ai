//! Only refresh an already expired delivery redirect from the pinned origin.
//! Never interpret a delivery error, challenge or denial as expiry.
use super::*;

fn gate(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "login" | "signup" | "terms" | "authorize" | "signin" | "sign-in"
    )
}

pub(super) fn check(next: &Url, origin_date: Option<&str>, now: SystemTime) -> Result<bool> {
    target(next)?;
    // Decode only for classification. Never rewrite a signed URL.
    let text = percent_encoding::percent_decode_str(next.path())
        .decode_utf8()
        .map_err(|_| Error::Restricted)?;
    if text.split(['/', '\\', '?', '#']).any(gate) {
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
