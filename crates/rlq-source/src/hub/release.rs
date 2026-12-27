//! Cross-check official release metadata against the named Git reference.
//! The API responses provide consistency evidence only, never executable trust.
use super::*;

/// An explicit release metadata probe. No credentials, redirects, proxy,
/// executable downloads or fallback to a prerelease.
pub fn llama_release(offline: bool) -> Result<Vec<u8>> {
    metadata(offline, "releases/latest")
}

fn metadata(offline: bool, path: &str) -> Result<Vec<u8>> {
    poll()?;
    if offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
        return Err(Error::Unavailable);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    let client = release_client()?
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| Error::Unavailable)?;
    let url = Url::parse(&format!(
        "https://api.github.com/repos/ggml-org/llama.cpp/{path}"
    ))
    .map_err(|_| Error::Invalid)?;
    drive(&rt, async {
        let mut r = client
            .get(endpoint(url)?)
            .header(h::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        if challenged(&r) {
            return Err(Error::Restricted);
        }
        match r.status().as_u16() {
            200 => (),
            301..=308 => return Err(Error::Restricted),
            429 => return Err(Error::Throttled),
            _ => return Err(Error::Unavailable),
        }
        if header(&r, h::CONTENT_TYPE)?
            .is_none_or(|v| v.split(';').next() != Some("application/json"))
        {
            return Err(Error::Restricted);
        }
        const MAX: usize = 4 << 20;
        if header(&r, h::CONTENT_ENCODING)?.is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
            || header(&r, h::CONTENT_RANGE)?.is_some()
            || r.content_length().is_some_and(|n| n > MAX as u64)
        {
            return Err(Error::Invalid);
        }
        let mut data = Vec::new();
        while let Some(bytes) = r.chunk().await.map_err(|_| Error::Interrupted)? {
            if bytes.len() > MAX.saturating_sub(data.len()) {
                return Err(Error::Invalid);
            }
            data.extend_from_slice(&bytes);
        }
        Ok(data)
    })
}

/// Return the annotation object ID when present. The commit is mandatory
/// even for lightweight tags. Never follow URLs supplied by an API response.
pub fn llama_tag(offline: bool, tag: &str, commit: &str) -> Result<Option<String>> {
    llama_tag_guarded(offline, tag, commit, || true)
}

pub fn llama_tag_guarded(
    offline: bool,
    tag: &str,
    commit: &str,
    valid: impl Fn() -> bool,
) -> Result<Option<String>> {
    check_tag(tag, commit, |path| {
        if !valid() {
            return Err(Error::Cancelled);
        }
        metadata(offline, path)
    })
}

fn check_tag(
    tag: &str,
    commit: &str,
    read: impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<Option<String>> {
    if !crate::hex(commit, 40)
        || tag.len() > 33
        || !tag.strip_prefix('v').is_some_and(|v| {
            v.split('.').count() == 3
                && v.split('.')
                    .all(|n| n.parse::<u32>().is_ok_and(|i| i.to_string() == n))
        })
    {
        return Err(Error::Invalid);
    }
    let fetch = |path: &str| records::parse(&read(path)?).map_err(|_| Error::Mismatch);
    let reference = fetch(&format!("git/ref/tags/{tag}"))?;
    if reference.get("ref").and_then(|v| v.as_str()) != Some(format!("refs/tags/{tag}").as_str()) {
        return Err(Error::Mismatch);
    }
    let id = reference
        .pointer("/object/sha")
        .and_then(|v| v.as_str())
        .filter(|s| crate::hex(s, 40))
        .ok_or(Error::Mismatch)?;
    match reference.pointer("/object/type").and_then(|v| v.as_str()) {
        Some("commit") if id == commit => Ok(None),
        Some("tag") => {
            let annotation = fetch(&format!("git/tags/{id}"))?;
            for (path, expected) in [
                ("/sha", id),
                ("/tag", tag),
                ("/object/type", "commit"),
                ("/object/sha", commit),
            ] {
                if annotation.pointer(path).and_then(|v| v.as_str()) != Some(expected) {
                    return Err(Error::Mismatch);
                }
            }
            Ok(Some(id.to_owned()))
        }
        _ => Err(Error::Mismatch),
    }
}

fn release_client() -> Result<reqwest::ClientBuilder> {
    let builder = Client::builder()
        .https_only(true)
        .no_proxy()
        .referer(false)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(45))
        .user_agent("Reliquary-ai/0.1.0");
    #[cfg(all(debug_assertions, feature = "fixture-hub"))]
    if std::env::var_os("RLQ_FIXTURE_PORT").is_some() {
        let pem = std::env::var("RLQ_FIXTURE_CA").map_err(|_| Error::Invalid)?;
        let cert = reqwest::Certificate::from_pem(pem.as_bytes()).map_err(|_| Error::Invalid)?;
        return Ok(builder.tls_certs_only([cert]));
    }
    Ok(builder)
}

fn endpoint(url: Url) -> Result<Url> {
    #[cfg(all(debug_assertions, feature = "fixture-hub"))]
    if let Ok(port) = std::env::var("RLQ_FIXTURE_PORT") {
        let mut local = url;
        local
            .set_host(Some("127.0.0.1"))
            .map_err(|_| Error::Invalid)?;
        local
            .set_port(Some(port.parse().map_err(|_| Error::Invalid)?))
            .map_err(|_| Error::Invalid)?;
        return Ok(local);
    }
    Ok(url)
}

fn delivery(raw: &str) -> Result<Url> {
    if raw.len() > 16384
        || !raw.starts_with(
            "https://release-assets.githubusercontent.com/github-production-release-asset/",
        )
        || raw.bytes().any(|b| !b.is_ascii_graphic() || b == b'\\')
    {
        return Err(Error::Restricted);
    }
    let url = Url::parse(raw).map_err(|_| Error::Restricted)?;
    if super::delivery::challenge(&url)?
        || url.fragment().is_some()
        || !url.path().starts_with("/github-production-release-asset/")
        || url.path().contains('%')
        || url.path().split('/').skip(2).any(|s| !identifier(s))
    {
        return Err(Error::Restricted);
    }
    Ok(url)
}

/// Anonymous transfer with one fixed GitHub asset redirect, or the direct
/// commit-addressed source archive. No response URL is logged or persisted.
pub fn llama_archive(
    offline: bool,
    tag: &str,
    commit: &str,
    name: &str,
    size: u64,
    digest: &str,
    write: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<()> {
    llama_archive_guarded(offline, tag, commit, name, (size, digest), || true, write)
}

pub fn llama_archive_guarded(
    offline: bool,
    tag: &str,
    commit: &str,
    name: &str,
    (size, digest): (u64, &str),
    valid: impl Fn() -> bool,
    mut write: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    poll()?;
    if offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
        return Err(Error::Unavailable);
    }
    if !crate::hex(commit, 40)
        || !crate::hex(digest, 64)
        || size == 0
        || size > 8 << 30
        || !identifier(tag)
        || !identifier(name)
    {
        return Err(Error::Invalid);
    }
    let source = name == "source.tar.gz";
    let origin = if source {
        format!("https://codeload.github.com/ggml-org/llama.cpp/tar.gz/{commit}")
    } else {
        format!("https://github.com/ggml-org/llama.cpp/releases/download/{tag}/{name}")
    };
    let url = Url::parse(&origin).map_err(|_| Error::Invalid)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    let client = release_client()?.build().map_err(|_| Error::Unavailable)?;
    drive(&rt, async {
        let get = |url| {
            client
                .get(url)
                .header(h::ACCEPT_ENCODING, "identity")
                .send()
        };
        if !valid() {
            return Err(Error::Cancelled);
        }
        let mut response = get(endpoint(url)?).await.map_err(|_| Error::Unavailable)?;
        if challenged(&response) {
            return Err(Error::Restricted);
        }
        if !source && matches!(response.status().as_u16(), 302 | 307) {
            let location = header(&response, h::LOCATION)?.ok_or(Error::Restricted)?;
            let next = delivery(&location)?;
            drop(response);
            poll()?;
            if !valid() {
                return Err(Error::Cancelled);
            }
            response = get(endpoint(next)?).await.map_err(|_| Error::Unavailable)?;
        }
        if challenged(&response) || response.status().is_redirection() {
            return Err(Error::Restricted);
        }
        match response.status().as_u16() {
            200 => (),
            429 => return Err(Error::Throttled),
            _ => return Err(Error::Unavailable),
        }
        if header(&response, h::CONTENT_ENCODING)?
            .is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
            || header(&response, h::CONTENT_RANGE)?.is_some()
            || header(&response, h::CONTENT_LENGTH)?.is_some_and(|s| s != size.to_string())
            || header(&response, h::CONTENT_TYPE)?.is_none_or(|s| {
                !matches!(
                    s.split(';').next(),
                    Some(
                        "application/octet-stream"
                            | "application/zip"
                            | "application/gzip"
                            | "application/x-gzip"
                    )
                )
            })
        {
            return Err(Error::Mismatch);
        }
        let mut sha = Sha256::new();
        let mut offset = 0u64;
        let wanted = size.min(access::LIMIT as u64) as usize;
        let mut prefix = Vec::with_capacity(wanted);
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Interrupted)? {
            poll()?;
            if chunk.len() as u64 > size - offset - prefix.len() as u64 {
                return Err(Error::Mismatch);
            }
            sha.update(&chunk);
            let mut rest = chunk.as_ref();
            if offset == 0 {
                let (head, tail) = rest.split_at(rest.len().min(wanted - prefix.len()));
                prefix.extend_from_slice(head);
                if prefix.len() < wanted {
                    continue;
                }
                access::check(&prefix, true)?;
                write(0, &prefix)?;
                offset = prefix.len() as u64;
                prefix.clear();
                rest = tail;
            }
            if !rest.is_empty() {
                write(offset, rest)?;
                offset += rest.len() as u64;
            }
        }
        if offset != size || crate::hex_digest(sha.finalize().into()) != digest {
            return Err(Error::Mismatch);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binds_lightweight_and_annotated_tags_to_the_exact_commit() -> Result<()> {
        let commit = "a".repeat(40);
        let tag = "b".repeat(40);
        let reference = |kind: &str, id: &str| {
            json!({"ref":"refs/tags/v1.2.0",
            "object":{"type":kind,"sha":id,"url":"https://untrusted.invalid"}})
            .to_string()
            .into_bytes()
        };
        let annotation = json!({"sha":tag,"tag":"v1.2.0","object":{"type":"commit","sha":commit}});
        let verify = |first: Vec<u8>, second: Vec<u8>| {
            check_tag("v1.2.0", &commit, |path| {
                if path == "git/ref/tags/v1.2.0" {
                    Ok(first.clone())
                } else if path == format!("git/tags/{tag}") {
                    Ok(second.clone())
                } else {
                    Err(Error::Invalid)
                }
            })
        };
        assert_eq!(verify(reference("commit", &commit), vec![])?, None);
        assert_eq!(
            verify(reference("tag", &tag), annotation.to_string().into_bytes())?,
            Some(tag.clone())
        );
        for (key, value) in [
            ("tag", json!("v1.2.1")),
            ("sha", json!(commit)),
            ("object", json!({"type":"tag","sha":commit})),
            ("object", json!({"type":"commit","sha":tag})),
        ] {
            let mut bad = annotation.clone();
            *bad.get_mut(key).ok_or(Error::Invalid)? = value;
            assert!(verify(reference("tag", &tag), bad.to_string().into_bytes()).is_err());
        }
        for invalid in [
            reference("commit", &tag),
            reference("tree", &commit),
            reference("tag", "../bad"),
            json!({"ref":"refs/heads/v1.2.0","object":{"type":"commit","sha":commit}})
                .to_string()
                .into_bytes(),
            br#"{"ref":"refs/tags/v1.2.0","ref":"refs/tags/v1.2.0"}"#.to_vec(),
        ] {
            assert!(verify(invalid, vec![]).is_err());
        }
        for bad in ["../tags", "v1.2.3?token=x", "v1.2.0/other", "v1.2.0#"] {
            assert_eq!(
                check_tag(bad, &commit, |_| Err(Error::Unavailable)),
                Err(Error::Invalid)
            );
        }
        assert_eq!(llama_tag(true, "v1.2.0", &commit), Err(Error::Unavailable));
        Ok(())
    }
}
