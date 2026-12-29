//! Explicit, anonymous HTTPS file requests. Only the URL digest is durable.
use super::{Body, Client, Duration, Error, Response, Result, Runtime, Url, h, header, web};
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};

mod dns;

fn public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || a == 100 && (64..=127).contains(&b)
        || a == 192 && (b == 0 && c == 0 || b == 88 && c == 99)
        || a == 198 && (b == 18 || b == 19))
}
fn parse(raw: &str) -> Result<Url> {
    if raw.len() > 4096
        || !raw.is_ascii()
        || raw.bytes().any(|c| c <= 32 || c == 127)
        || raw.contains(['@', '%', '?', '#', '\\'])
    {
        return Err(Error::Invalid);
    }
    let url = Url::parse(raw).map_err(|_| Error::Invalid)?;
    let host = url.domain().ok_or(Error::Invalid)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || url.as_str() != raw
        || !host.contains('.')
        || host.split('.').any(|s| {
            s.is_empty()
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || [
            "localhost",
            "local",
            "internal",
            "home.arpa",
            "huggingface.co",
            "hf.co",
        ]
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
    {
        return Err(Error::Restricted);
    }
    for part in url.path_segments().ok_or(Error::Invalid)? {
        if !rlq_vault::paths::component(part)
            || matches!(
                part.to_ascii_lowercase().as_str(),
                "login" | "signup" | "authorize" | "terms" | "signin"
            )
        {
            return Err(Error::Restricted);
        }
    }
    Ok(url)
}
pub fn filename(raw: &str) -> Result<String> {
    parse(raw)?
        .path_segments()
        .and_then(|mut s| s.next_back())
        .map(str::to_owned)
        .ok_or(Error::Invalid)
}
pub struct FileSource<'a> {
    permitted: &'a dyn Fn() -> bool,
    traffic: Option<super::traffic::Traffic>,
    client: Client,
    runtime: Arc<Runtime>,
    url: Url,
    size: u64,
    etag: Option<String>,
    ranges: bool,
}
fn gate(r: &reqwest::Response) -> Result<()> {
    let status = r.status().as_u16();
    if super::challenged(r)
        || matches!(status, 301..=308)
        || ["x-error-code", "x-error-message", "location"]
            .iter()
            .any(|k| r.headers().contains_key(*k))
    {
        return Err(Error::Restricted);
    }
    Ok(())
}
fn validate(r: &reqwest::Response) -> Result<(u64, Option<String>)> {
    gate(r)?;
    let status = r.status().as_u16();
    if matches!(status, 412 | 416) {
        return Err(Error::Replan);
    }
    if status == 429 {
        return Err(Error::Throttled);
    }
    if status != 200 {
        return Err(Error::Unavailable);
    }
    if r.headers().contains_key(h::CONTENT_RANGE) {
        return Err(Error::Invalid);
    }
    representation(r)
}
fn representation(r: &reqwest::Response) -> Result<(u64, Option<String>)> {
    if r.headers().contains_key(h::TRANSFER_ENCODING)
        || header(r, h::CONTENT_ENCODING)?.is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err(Error::Invalid);
    }
    let mime = header(r, h::CONTENT_TYPE)?
        .ok_or(Error::Invalid)?
        .to_ascii_lowercase();
    if !matches!(
        mime.split(';').next().map(str::trim),
        Some(
            "application/octet-stream"
                | "application/x-gguf"
                | "application/x-safetensors"
                | "binary/octet-stream"
        )
    ) {
        return Err(Error::Restricted);
    }
    let size = header(r, h::CONTENT_LENGTH)?
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or(Error::Invalid)?;
    let etag = header(r, h::ETAG)?.map(single_tag).transpose()?;
    Ok((size, etag))
}
// An If-Match list could admit a representation other than the reviewed one.
fn single_tag(raw: String) -> Result<String> {
    let tag = raw.strip_prefix("W/").unwrap_or(&raw);
    let opaque = tag
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(Error::Invalid)?;
    if raw.len() > 256 || !opaque.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
        return Err(Error::Invalid);
    }
    Ok(raw)
}
// A changed weak tag invalidates a review. A matching one never proves byte identity.
fn strong_tag(tag: Option<&str>) -> Option<&str> {
    tag.filter(|tag| !tag.starts_with("W/"))
}
fn screened(body: impl Read, size: u64) -> Result<impl Read> {
    super::access::inspect(body, size, true)
}
fn send(
    runtime: &Runtime,
    request: reqwest::RequestBuilder,
    permitted: &dyn Fn() -> bool,
) -> Result<reqwest::Response> {
    let mut attempts = web::Attempts::default();
    loop {
        let mut delay = None;
        let next = request.try_clone().ok_or(Error::Invalid)?;
        match send_once(runtime, next, &mut delay, None, permitted) {
            Err(Error::Interrupted) => wait_retry(&mut attempts, delay, permitted)?,
            result => return result,
        }
    }
}
fn wait_retry(
    attempts: &mut web::Attempts,
    delay: Option<u64>,
    permitted: &dyn Fn() -> bool,
) -> Result<()> {
    match attempts.decide(0, false, false, delay, super::jitter()) {
        web::Decision::WaitMillis(ms) => super::backoff(ms, permitted),
        _ => Err(Error::Interrupted),
    }
}
fn send_once(
    runtime: &Runtime,
    request: reqwest::RequestBuilder,
    delay: &mut Option<u64>,
    traffic: Option<&super::traffic::Traffic>,
    permitted: &dyn Fn() -> bool,
) -> Result<reqwest::Response> {
    if !permitted() {
        return Err(Error::Replan);
    }
    let mut r = super::drive_payload(runtime, traffic, permitted, async {
        request.send().await.map_err(|e| {
            if e.is_timeout() || e.is_connect() {
                Error::Interrupted
            } else {
                Error::Unavailable
            }
        })
    })?;
    screen_response(runtime, &mut r, delay, traffic, permitted)?;
    Ok(r)
}

fn screen_response(
    runtime: &Runtime,
    r: &mut reqwest::Response,
    delay: &mut Option<u64>,
    traffic: Option<&super::traffic::Traffic>,
    permitted: &dyn Fn() -> bool,
) -> Result<()> {
    gate(r)?;
    if r.status().is_client_error() || r.status().is_server_error() {
        super::drive_payload(
            runtime,
            traffic,
            permitted,
            super::access::error_body(r, false),
        )?;
    }
    if matches!(r.status().as_u16(), 408 | 429 | 500..=599) {
        *delay = header(r, h::RETRY_AFTER)?
            .and_then(|v| web::retry_after(&v, std::time::SystemTime::now()));
        return Err(Error::Interrupted);
    }
    Ok(())
}
/// One reviewed transfer across all ranges and full streams. Even a short prefix consumed by
/// access screening counts toward the cumulative payload allowance.
pub struct Transfer {
    // Only the Unix pinned writer persists a job ID in checkpoint metadata.
    #[cfg(unix)]
    job: uuid::Uuid,
    attempts: web::Attempts,
    delay: Option<u64>,
    budget: super::PayloadBudget,
    traffic: Option<super::traffic::Traffic>,
    size: u64,
}
impl Transfer {
    pub fn new(_job: uuid::Uuid, size: u64, allowance: u64) -> Result<Self> {
        if size == 0 || allowance > size {
            return Err(Error::Invalid);
        }
        Ok(Self {
            #[cfg(unix)]
            job: _job,
            attempts: Default::default(),
            delay: None,
            budget: super::PayloadBudget {
                max: size.checked_add(allowance).ok_or(Error::Invalid)?,
                received: Default::default(),
            },
            traffic: None,
            size,
        })
    }
    pub fn permits_restart(&self) -> bool {
        self.budget.permits(self.size)
    }
    pub fn interrupted(&mut self) -> Result<()> {
        self.interrupted_guarded(&|| true)
    }
    pub fn interrupted_guarded(&mut self, permitted: &dyn Fn() -> bool) -> Result<()> {
        super::poll()?;
        if !self.permits_restart() {
            return Err(Error::Interrupted);
        }
        wait_retry(&mut self.attempts, self.delay.take(), permitted)
    }
}
impl<'a> FileSource<'a> {
    pub fn probe(raw: &str, offline: bool) -> Result<Self> {
        Self::limited(raw, offline, None)
    }
    pub fn limited(raw: &str, offline: bool, limit: Option<&str>) -> Result<Self> {
        Self::scheduled(raw, offline, limit, None)
    }
    pub fn scheduled(
        raw: &str,
        offline: bool,
        limit: Option<&str>,
        between: Option<&str>,
    ) -> Result<Self> {
        Self::scheduled_guarded(raw, offline, limit, between, &|| true)
    }
    pub fn scheduled_guarded(
        raw: &str,
        offline: bool,
        limit: Option<&str>,
        between: Option<&str>,
        permitted: &'a dyn Fn() -> bool,
    ) -> Result<Self> {
        let traffic = super::traffic::Traffic::new(limit, between)?;
        if offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|s| s == "1") {
            return Err(Error::Unavailable);
        }
        let url = parse(raw)?;
        let host = url.domain().ok_or(Error::Invalid)?;
        let builder = Client::builder()
            .https_only(true)
            .retry(reqwest::retry::never())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(45));
        #[cfg(all(debug_assertions, feature = "fixture-hub"))]
        let (url, builder, fixture) = if host == "fixture.invalid" {
            let port = std::env::var("RLQ_FIXTURE_PORT")
                .map_err(|_| Error::Invalid)?
                .parse::<u16>()
                .map_err(|_| Error::Invalid)?;
            let ca = std::env::var("RLQ_FIXTURE_CA").map_err(|_| Error::Invalid)?;
            let mut local = url.clone();
            local
                .set_host(Some("127.0.0.1"))
                .map_err(|_| Error::Invalid)?;
            local.set_port(Some(port)).map_err(|_| Error::Invalid)?;
            (
                local,
                builder
                    .tls_certs_only([reqwest::Certificate::from_pem(ca.as_bytes())
                        .map_err(|_| Error::Invalid)?]),
                true,
            )
        } else {
            (url.clone(), builder, false)
        };
        #[cfg(not(all(debug_assertions, feature = "fixture-hub")))]
        let fixture = false;
        let builder = if fixture {
            builder
        } else {
            // Pin the checked address so connection setup cannot re-resolve it.
            if !permitted() {
                return Err(Error::Replan);
            }
            let addresses = dns::resolve(host, permitted)?;
            builder.resolve_to_addrs(host, &addresses)
        };
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| Error::Unavailable)?,
        );
        let client = builder.build().map_err(|_| Error::Unavailable)?;
        let head = send(
            &runtime,
            client
                .head(url.clone())
                .header(h::ACCEPT_ENCODING, "identity"),
            permitted,
        )?;
        let (size, etag) = validate(&head)?;
        let ranges = strong_tag(etag.as_deref()).is_some()
            && header(&head, h::ACCEPT_RANGES)?.is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
        if between.is_some() && !ranges {
            return Err(Error::Invalid);
        }
        Ok(Self {
            permitted,
            traffic,
            client,
            runtime,
            url,
            size,
            ranges,
            etag,
        })
    }
    pub fn ranges(&self) -> bool {
        self.ranges
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn validator(&self) -> Option<String> {
        self.etag
            .as_ref()
            .map(|s| rlq_vault::records::digest(s.as_bytes()))
    }
    pub fn save(
        self,
        name: &str,
        reference: Option<String>,
        transfer: &mut Transfer,
        write: impl FnMut(u64, &[u8]) -> Result<()>,
    ) -> Result<String> {
        if transfer.size != self.size || !transfer.permits_restart() {
            return Err(Error::Replan);
        }
        if transfer.traffic.is_none() {
            transfer.traffic = self.traffic;
        }
        let spec = web::Direct::new(name, self.size, self.size, reference)?;
        let mut request = self
            .client
            .get(self.url)
            .header(h::ACCEPT_ENCODING, "identity");
        if let Some(tag) = strong_tag(self.etag.as_deref()) {
            request = request.header(h::IF_MATCH, tag);
        }
        let r = send_once(
            &self.runtime,
            request,
            &mut transfer.delay,
            transfer.traffic.as_ref(),
            self.permitted,
        )?;
        if validate(&r)? != (self.size, self.etag) {
            return Err(Error::Replan);
        }
        let body = Body {
            budget: Some(transfer.budget.clone()),
            traffic: transfer.traffic.clone(),
            runtime: self.runtime,
            response: r,
            pending: Default::default(),
        };
        let body = screened(body.guarded(self.permitted), self.size)?;
        spec.receive(
            Response {
                status: 200,
                encoding: None,
                range: None,
                restriction: false,
                body: Box::new(body),
            },
            write,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_challenges_and_short_binaries() -> Result<()> {
        for i in 0..20 {
            let page = b"   sign in to continue";
            let (a, b) = page.split_at(i);
            assert!(matches!(
                screened(a.chain(b), page.len() as u64),
                Err(Error::Restricted)
            ));
        }
        assert!(matches!(screened(&b"abc"[..], 4), Err(Error::Interrupted)));
        let mut bytes = Vec::new();
        screened(&b"GGUF"[..], 4)?
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Invalid)?;
        assert_eq!(bytes, b"GGUF");
        Ok(())
    }
    #[test]
    fn private_or_ambiguous_links_fail_before_network() {
        for url in [
            "http://models.example/a",
            "https://127.0.0.1/a",
            "https://user@models.example/a",
            "https://models.example/a?token=x",
            "https://models.example/../a",
            "https://models.example/%2e%2e/a",
            "https://models.example/login/file",
            "https://huggingface.co/a/b",
            "https://test.local/x",
        ] {
            assert!(parse(url).is_err())
        }
        assert_eq!(
            filename("https://models.example/files/model.gguf"),
            Ok("model.gguf".into())
        );
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "10.0.0.1",
            "192.168.0.5",
            "100.64.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "0.0.0.0",
        ] {
            assert!(ip.parse().is_ok_and(|x| !public(x)))
        }
        assert!(matches!(
            FileSource::probe("https://models.example/files/a", true),
            Err(Error::Unavailable)
        ));
    }
}

#[cfg(unix)]
mod pinned;
