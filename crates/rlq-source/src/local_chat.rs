//! Loopback only. Never accept a URL, credentials, redirects or an ambient proxy.
use super::{Error, Result};
use reqwest::{Client, header};
use serde_json::Value;
use std::time::Duration;

pub fn exchange(endpoint: &str, body: Option<&Value>) -> Result<Vec<u8>> {
    match (endpoint, body.is_some()) {
        ("http://127.0.0.1:11434/api/ps" | "http://127.0.0.1:1234/api/v1/models", false)
        | ("http://127.0.0.1:11434/api/chat" | "http://127.0.0.1:1234/v1/chat/completions", true) =>
            {}
        _ => return Err(Error::Restricted),
    }
    request(endpoint, body)
}

pub fn ollama_port() -> u16 {
    #[cfg(all(debug_assertions, feature = "fixture-hub"))]
    if let Ok(value) = std::env::var("RLQ_FIXTURE_OLLAMA") {
        return value.parse().ok().filter(|n| *n >= 49152).unwrap_or(0);
    }
    11434
}

pub fn ollama_import_check(tags: bool) -> Result<Vec<u8>> {
    let route = if tags { "tags" } else { "version" };
    request(
        &format!("http://127.0.0.1:{}/api/{route}", ollama_port()),
        None,
    )
}

fn request(endpoint: &str, body: Option<&Value>) -> Result<Vec<u8>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    rt.block_on(async {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .http1_only()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|_| Error::Unavailable)?;
        let request = match body {
            Some(doc) => client.post(endpoint).json(doc),
            None => client.get(endpoint),
        };
        let mut response = request.send().await.map_err(|_| Error::Unavailable)?;
        let limit = if body.is_some() { 65536 } else { 1 << 20 };
        if response.status() != reqwest::StatusCode::OK
            || response.headers().contains_key(header::CONTENT_ENCODING)
            || response.content_length().is_some_and(|n| n > limit as u64)
            || !response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(';').next())
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        {
            return Err(Error::Unavailable);
        }
        let mut out = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Unavailable)? {
            if chunk.len() > limit - out.len() {
                return Err(Error::Unavailable);
            }
            out.extend_from_slice(&chunk)
        }
        Ok(out)
    })
}

/// Ask only about a locally generated probe. Never follow a redirect.
pub fn ollama_blob_visible(hash: &str) -> Result<bool> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(Error::Invalid);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    runtime.block_on(async {
        let response = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .http1_only()
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| Error::Unavailable)?
            .head(format!(
                "http://127.0.0.1:{}/api/blobs/sha256:{hash}",
                ollama_port()
            ))
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        match response.status() {
            reqwest::StatusCode::OK => Ok(true),
            reqwest::StatusCode::NOT_FOUND => Ok(false),
            _ => Err(Error::Unavailable),
        }
    })
}
