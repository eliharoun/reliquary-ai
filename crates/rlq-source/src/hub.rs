//! Hub requests with explicit, origin-scoped authentication. Redirects are checked before any subsequent I/O.
//! URL-bearing transport errors are discarded at this boundary.
use super::{Error, RangeSource, RemoteFile, Response, Result, records, resolve, validate, web};
use reqwest::{Client, Url, header as h};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io::{self, Read},
    ops::Range,
    time::{Duration, Instant, SystemTime},
};
use tokio::runtime::Runtime;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
thread_local! {
    static CANCELLED: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
}
/// The flag belongs to the current synchronous transfer thread.
pub fn cancellation() -> Arc<AtomicBool> {
    CANCELLED.with(Arc::clone)
}
pub fn poll() -> Result<()> {
    if CANCELLED.with(|c| c.load(Ordering::SeqCst)) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

fn before_dispatch(permitted: &dyn Fn() -> bool) -> Result<()> {
    if !permitted() {
        return Err(Error::Cancelled);
    }
    // A stop can arrive while rechecking the signed records after backoff.
    poll()
}

fn drive<T>(runtime: &Runtime, task: impl Future<Output = Result<T>>) -> Result<T> {
    drive_payload(runtime, None, &|| true, task)
}

// A server may stop sending before the headers or between body fragments.
// Check the civil window while waiting, even if no bytes arrive to meter.
fn drive_payload<T>(
    runtime: &Runtime,
    traffic: Option<&traffic::Traffic>,
    permitted: &dyn Fn() -> bool,
    task: impl Future<Output = Result<T>>,
) -> Result<T> {
    runtime.block_on(async {
        let mut task = std::pin::pin!(task);
        loop {
            poll()?;
            if let Some(t) = traffic {
                t.charge(0)?;
            }
            // Keep polling the same future. No duplicate HTTP requests.
            if let Ok(value) = tokio::time::timeout(Duration::from_millis(100), &mut task).await {
                poll()?;
                return value;
            }
            if !permitted() {
                return Err(Error::Replan);
            }
        }
    })
}
fn backoff(ms: u64, permitted: &dyn Fn() -> bool) -> Result<()> {
    let mut left = ms;
    while left > 0 {
        poll()?;
        if !permitted() {
            return Err(Error::Replan);
        }
        let step = left.min(100);
        std::thread::sleep(Duration::from_millis(step));
        left -= step;
    }
    poll()?;
    if !permitted() {
        return Err(Error::Replan);
    }
    Ok(())
}
fn jitter() -> u16 {
    // Per-call random state avoids synchronising clients after a shared outage.
    use std::hash::BuildHasher;
    (std::collections::hash_map::RandomState::new().hash_one(()) % 1000) as u16
}

mod access;
mod delivery;
pub mod direct;
const HOST: &str = "huggingface.co";
const LIMIT: u64 = 16 << 20;
fn target(u: &Url) -> Result<()> {
    if u.scheme() != "https"
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
        || !matches!(
            u.host_str(),
            Some(
                "huggingface.co"
                    | "cas-bridge.xethub.hf.co"
                    | "cdn-lfs.huggingface.co"
                    | "cdn-lfs-us-1.hf.co"
                    | "cdn-lfs-eu-1.hf.co"
                    | "us.aws.cdn.hf.co"
                    | "eu.aws.cdn.hf.co"
            )
        )
    {
        return Err(Error::Restricted);
    }
    Ok(())
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}
pub fn valid_repo(repo: &str) -> bool {
    repo.split_once('/')
        .is_some_and(|(a, b)| identifier(a) && identifier(b))
}
// A challenge takes precedence over success, retry, redirect and absence
// signals. Never forward credentials or resolve another source in response.
fn challenged(r: &reqwest::Response) -> bool {
    matches!(r.status().as_u16(), 401 | 403 | 407 | 451)
        || r.headers().contains_key(h::WWW_AUTHENTICATE)
        || r.headers().contains_key(h::PROXY_AUTHENTICATE)
}
fn header(r: &reqwest::Response, name: h::HeaderName) -> Result<Option<String>> {
    let mut all = r.headers().get_all(name).iter();
    let first = all
        .next()
        .map(|s| s.to_str().map(str::to_owned).map_err(|_| Error::Invalid))
        .transpose()?;
    if all.next().is_some() {
        return Err(Error::Invalid);
    }
    Ok(first)
}
mod traffic;
/// Shared across every reopened suffix and isolated retry of one snapshot.
/// Metadata and checkpoint reads are outside the payload budget.
#[derive(Clone)]
pub struct PayloadBudget {
    max: u64,
    received: Arc<std::sync::atomic::AtomicU64>,
}
impl PayloadBudget {
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }
    fn permits(&self, n: u64) -> bool {
        n <= self.max.saturating_sub(self.received())
    }
    fn account(&self, n: u64) -> io::Result<()> {
        if !self.permits(n) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.received.fetch_add(n, Ordering::Relaxed);
        Ok(())
    }
}
struct Body {
    budget: Option<PayloadBudget>,
    traffic: Option<traffic::Traffic>,
    runtime: std::sync::Arc<Runtime>,
    response: reqwest::Response,
    pending: bytes::Bytes,
}
// Store only response state between chunks. The permission callback is
// borrowed afresh from the caller and cannot be retained by the Hub client.
struct Reading<'a, B> {
    checked_at: Instant,
    body: B,
    permitted: &'a dyn Fn() -> bool,
}
impl Body {
    fn guarded(self, permitted: &dyn Fn() -> bool) -> Reading<'_, Self> {
        Reading {
            checked_at: Instant::now(),
            body: self,
            permitted,
        }
    }
}
struct Stream {
    prefix: io::Cursor<Vec<u8>>,
    body: Body,
}
impl<B: std::borrow::BorrowMut<Body>> Read for Reading<'_, B> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let body = self.body.borrow_mut();
        if out.is_empty() {
            return Ok(0);
        }
        if let Some(t) = &body.traffic {
            t.charge(0).map_err(|_| io::ErrorKind::ConnectionAborted)?;
        }
        while body.pending.is_empty() {
            // A trickle of small chunks can keep every individual future
            // below the timeout while the overall read remains blocked.
            if self.checked_at.elapsed() >= Duration::from_millis(100) {
                if !(self.permitted)() {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                self.checked_at = Instant::now();
            }
            let Some(chunk) = drive_payload(
                &body.runtime,
                body.traffic.as_ref(),
                self.permitted,
                async { body.response.chunk().await.map_err(|_| Error::Unavailable) },
            )
            .map_err(|_| io::ErrorKind::ConnectionAborted)?
            else {
                return Ok(0);
            };
            if let Some(budget) = &body.budget {
                budget.account(chunk.len() as u64)?
            }
            body.pending = chunk;
        }
        let n = out.len().min(body.pending.len()).min(65536);
        if let Some(t) = &body.traffic {
            t.charge(n as u64)
                .map_err(|_| io::ErrorKind::ConnectionAborted)?;
        }
        out.get_mut(..n)
            .ok_or(io::ErrorKind::InvalidData)?
            .copy_from_slice(&body.pending.split_to(n));
        Ok(n)
    }
}

fn bearer(value: &str) -> Result<h::HeaderValue> {
    if value.is_empty()
        || value.len() > 1024
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err(Error::Restricted);
    }
    let mut header =
        h::HeaderValue::from_str(&format!("Bearer {value}")).map_err(|_| Error::Restricted)?;
    header.set_sensitive(true);
    Ok(header)
}
fn authorised_origin(url: &Url, hops: u8) -> bool {
    hops == 0 && target(url).is_ok() && url.host_str() == Some(HOST)
}
/// Test-only TLS settings must also bind detached fixture workers.
/// Production workers never inherit alternate origins or trust bundles.
pub fn configure_worker(_command: &mut std::process::Command) {
    #[cfg(all(debug_assertions, feature = "fixture-hub"))]
    for key in ["RLQ_FIXTURE_PORT", "RLQ_FIXTURE_CA"] {
        if let Some(value) = std::env::var_os(key) {
            _command.env(key, value);
        }
    }
}
// One Hub drives its requests on a single-thread runtime. A sibling
// response can extend the wait or pause the transfer while we sleep.
#[derive(Clone, Copy, Default)]
enum RetryWindow {
    #[default]
    Ready,
    After(Instant),
    Paused,
}
impl RetryWindow {
    fn extend(self, ms: u64) -> Self {
        let Some(until) = Instant::now().checked_add(Duration::from_millis(ms)) else {
            return Self::Paused;
        };
        match self {
            Self::Paused => Self::Paused,
            Self::After(previous) => Self::After(previous.max(until)),
            Self::Ready => Self::After(until),
        }
    }
}
// A sibling range cannot dispatch a retry while an error body is being
// screened. Dropping a cancelled future must also release its reservation.
struct Screening<'a>(&'a Cell<usize>);
impl Drop for Screening<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

pub struct Listing {
    pub repo: String,
    pub downloads: Option<u64>,
    pub restricted: bool,
}

pub struct Hub {
    screening: Cell<usize>,
    retry_window: Cell<RetryWindow>,
    budget: Option<PayloadBudget>,
    fixed_metadata_origin: bool,
    traffic: Option<traffic::Traffic>,
    refreshed: std::collections::BTreeSet<String>,
    attempts: RefCell<web::Attempts>,
    batch: VecDeque<(Range<u64>, Vec<u8>)>,
    batched_file: Option<RemoteFile>,
    serial: Option<String>,
    authorization: Option<h::HeaderValue>,
    runtime: std::sync::Arc<Runtime>,
    client: Client,
    stream: Option<(String, u64, Stream)>,
}
#[derive(Debug, serde::Serialize)]
pub struct Snapshot {
    pub files: Vec<RemoteFile>,
    pub licence: Option<String>,
}
pub fn snapshot(repo: &str, revision: &str, raw: &[u8]) -> Result<Snapshot> {
    let doc = records::parse(raw).map_err(|_| Error::Invalid)?;
    if doc.get("private").and_then(|v| v.as_bool()) != Some(false)
        || doc.get("gated").and_then(|v| v.as_bool()) != Some(false)
    {
        return Err(Error::Restricted);
    }
    if doc.get("id").and_then(|s| s.as_str()) != Some(repo) {
        return Err(Error::Replan);
    }
    let files = resolve(repo, raw)?;
    if super::hex(revision, 40) && files.iter().any(|f| f.revision != revision) {
        return Err(Error::Replan);
    }
    let licence = doc
        .pointer("/cardData/license")
        .and_then(|v| v.as_str())
        .filter(|v| identifier(v))
        .map(str::to_owned);
    Ok(Snapshot { files, licence })
}
impl Hub {
    /// Only called for an explicit CLI opt-in, after offline and endpoint checks.
    pub fn set_schedule(&mut self, limit: Option<&str>, between: Option<&str>) -> Result<()> {
        self.traffic = traffic::Traffic::new(limit, between)?;
        Ok(())
    }
    pub fn with_env_token(self) -> Result<Self> {
        let value = std::env::var("HF_TOKEN").map_err(|_| Error::Restricted)?;
        self.authorize(&value)
    }
    #[cfg(unix)]
    pub fn with_cached_token(self) -> Result<Self> {
        if std::env::var_os("HF_TOKEN").is_some() {
            return Err(Error::Replan);
        }
        let home = std::env::var_os("HOME").ok_or(Error::Restricted)?;
        let value = rlq_vault::fsx::Directory::absolute(std::path::Path::new(&home))
            .and_then(|dir| dir.hub_token())
            .map_err(|_| Error::Restricted)?;
        let token = value
            .strip_suffix("\r\n")
            .or_else(|| value.strip_suffix('\n'))
            .unwrap_or(&value);
        self.authorize(token)
    }
    fn authorize(mut self, value: &str) -> Result<Self> {
        #[cfg(all(debug_assertions, feature = "fixture-hub"))]
        if std::env::var_os("RLQ_FIXTURE_PORT").is_some() && value != "synthetic-sentinel" {
            return Err(Error::Restricted);
        }
        self.authorization = Some(bearer(value)?);
        Ok(self)
    }

    /// Anonymous metadata must not be forwarded beyond the reviewed origin.
    pub fn scoped(offline: bool) -> Result<Self> {
        let mut hub = Self::new(offline)?;
        hub.fixed_metadata_origin = true;
        Ok(hub)
    }
    pub fn limit_payload(&mut self, max: u64) -> Result<PayloadBudget> {
        if self.budget.is_some()
            || self.stream.is_some()
            || !self.batch.is_empty()
            || self.authorization.is_some()
            || !self.fixed_metadata_origin
        {
            return Err(Error::Restricted);
        }
        let budget = PayloadBudget {
            max,
            received: Default::default(),
        };
        self.budget = Some(budget.clone());
        Ok(budget)
    }
    pub fn valid_search(term: &str) -> bool {
        identifier(term)
    }
    pub fn new(offline: bool) -> Result<Self> {
        if offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
            return Err(Error::Unavailable);
        }
        if std::env::var_os("HF_ENDPOINT").is_some_and(|v| v != "https://huggingface.co") {
            return Err(Error::Invalid);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| Error::Unavailable)?;
        let builder = Client::builder();
        #[cfg(all(debug_assertions, feature = "fixture-hub"))]
        let builder = if std::env::var_os("RLQ_FIXTURE_PORT").is_some() {
            let pem = std::env::var("RLQ_FIXTURE_CA").map_err(|_| Error::Invalid)?;
            let cert =
                reqwest::Certificate::from_pem(pem.as_bytes()).map_err(|_| Error::Invalid)?;
            builder.tls_certs_only([cert])
        } else {
            builder
        };
        let client = builder
            .https_only(true)
            .retry(reqwest::retry::never())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .user_agent("Reliquary-ai/0.1.0")
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(45))
            .build()
            .map_err(|_| Error::Unavailable)?;
        Ok(Self {
            budget: None,
            fixed_metadata_origin: false,
            authorization: None,
            runtime: std::sync::Arc::new(runtime),
            client,
            stream: None,
            attempts: Default::default(),
            screening: Cell::default(),
            retry_window: Cell::default(),
            refreshed: Default::default(),
            traffic: None,
            batch: VecDeque::new(),
            batched_file: None,
            serial: None,
        })
    }
    fn destination(&self, url: &Url, _hops: u8) -> Result<Url> {
        let dest = url.clone();
        #[cfg(all(debug_assertions, feature = "fixture-hub"))]
        let dest = if let Ok(port) = std::env::var("RLQ_FIXTURE_PORT") {
            if !matches!(
                (dest.host_str(), _hops),
                (Some(HOST), 0) | (Some("cdn-lfs.huggingface.co"), 1)
            ) {
                return Err(Error::Restricted);
            }
            let port = port.parse::<u16>().map_err(|_| Error::Invalid)?;
            let mut local = dest;
            local
                .set_host(Some("127.0.0.1"))
                .map_err(|_| Error::Invalid)?;
            local.set_port(Some(port)).map_err(|_| Error::Invalid)?;
            local
        } else {
            dest
        };

        Ok(dest)
    }
    /// Only a public pinned file with an independently comparable digest and
    /// an unambiguous missing-object response permits an alternate origin.
    pub fn missing_object(
        &self,
        repo: &str,
        revision: &str,
        path: &str,
        digest: &str,
    ) -> Result<u64> {
        self.missing_object_guarded(repo, revision, path, digest, &|| true)
    }
    pub fn missing_object_guarded(
        &self,
        repo: &str,
        revision: &str,
        path: &str,
        digest: &str,
        permitted: &dyn Fn() -> bool,
    ) -> Result<u64> {
        if self.authorization.is_some()
            || !super::hex(revision, 40)
            || !super::hex(digest, 64)
            || !rlq_vault::paths::valid(path)
        {
            return Err(Error::Invalid);
        }
        let snapshot = self.resolve_guarded(repo, revision, permitted)?;
        let file = snapshot
            .files
            .iter()
            .find(|f| f.path == path)
            .ok_or(Error::Replan)?;
        if !matches!(&file.hash,Some(super::Evidence::Sha256(value)) if value==digest) {
            return Err(Error::Replan);
        }
        let url = Url::parse(&format!("https://{HOST}{}", file.request()?))
            .map_err(|_| Error::Invalid)?;
        target(&url)?;
        let request = self
            .client
            .head(self.destination(&url, 0)?)
            .header(h::ACCEPT_ENCODING, "identity");
        if !permitted() {
            return Err(Error::Replan);
        }
        let r = drive_payload(&self.runtime, None, permitted, async {
            request.send().await.map_err(|_| Error::Unavailable)
        })?;
        if challenged(&r)
            || r.headers().contains_key(h::LOCATION)
            || r.headers().contains_key("x-error-message")
            || matches!(r.status().as_u16(), 301..=308)
            || header(&r, h::HeaderName::from_static("x-error-code"))?
                .is_some_and(|v| v != "EntryNotFound")
            || header(&r, h::CONTENT_TYPE)?.is_some_and(|v| v.to_ascii_lowercase().contains("html"))
        {
            return Err(Error::Restricted);
        }
        match r.status().as_u16() {
            404 if !r.headers().contains_key("x-error-code") => Err(Error::Restricted),
            404 | 410 => Ok(file.size),
            429 => Err(Error::Throttled),
            500..=599 => Err(Error::Unavailable),
            _ => Err(Error::Replan),
        }
    }
    async fn wait_for_window(&self, permitted: &dyn Fn() -> bool) -> Result<()> {
        loop {
            poll()?;
            if self.screening.get() != 0 {
                if !permitted() {
                    return Err(Error::Cancelled);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
                continue;
            }
            match self.retry_window.get() {
                RetryWindow::Ready => return Ok(()),
                RetryWindow::Paused => return Err(Error::Throttled),
                RetryWindow::After(until) => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        self.retry_window.set(RetryWindow::Ready);
                        return Ok(());
                    }
                    if !permitted() {
                        return Err(Error::Cancelled);
                    }
                    tokio::time::sleep(left.min(Duration::from_millis(100))).await;
                }
            }
        }
    }

    async fn fetch_inner(
        &self,
        path: &str,
        range: Option<Range<u64>>,
        attempts: &RefCell<web::Attempts>,
        pinned_probe: bool,
        permitted: &dyn Fn() -> bool,
    ) -> Result<Option<reqwest::Response>> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err(Error::Invalid);
        }
        let mut url = Url::parse(&format!("https://{HOST}{path}")).map_err(|_| Error::Invalid)?;
        let mut hops = 0u8;

        loop {
            self.wait_for_window(permitted).await?;
            // Backoff and redirect resolution may cross the window boundary.
            if range.is_some()
                && let Some(t) = &self.traffic
            {
                t.charge(0)?;
            }
            target(&url)?;
            let dest = self.destination(&url, hops)?;
            let mut request = self.client.get(dest).header(h::ACCEPT_ENCODING, "identity");
            if authorised_origin(&url, hops)
                && let Some(value) = &self.authorization
            {
                request = request.header(h::AUTHORIZATION, value.clone());
            }
            if let Some(r) = &range {
                if r.end <= r.start {
                    return Err(Error::Invalid);
                }
                request = request.header(h::RANGE, format!("bytes={}-{}", r.start, r.end - 1));
            }
            // The profile or consent can change while waiting for backoff.
            before_dispatch(permitted)?;
            let mut response = request.send().await;
            poll()?;
            let (code, restricted, retry) = match &mut response {
                Ok(r) => {
                    let code = r.status().as_u16();
                    let restricted = challenged(r)
                        || r.headers().contains_key("x-error-code")
                            && header(r, h::HeaderName::from_static("x-error-code"))?.is_some_and(
                                |c| {
                                    !matches!(
                                        c.as_str(),
                                        "EntryNotFound" | "RepoNotFound" | "RevisionNotFound"
                                    )
                                },
                            )
                        || r.headers().contains_key("x-error-message");
                    if restricted {
                        return Err(Error::Restricted);
                    }
                    if (400..=599).contains(&code) {
                        self.screening
                            .set(self.screening.get().checked_add(1).ok_or(Error::Invalid)?);
                        let _guard = Screening(&self.screening);
                        if let Err(error) = access::error_body(r, pinned_probe && code == 404).await
                        {
                            self.retry_window.set(RetryWindow::Paused);
                            return Err(error);
                        }
                    }
                    // Only the anonymous, fixed-origin pin probe may consume a
                    // typed negative. Acquisition and retry decisions stay unchanged.
                    if pinned_probe
                        && code == 404
                        && hops == 0
                        && header(r, h::HeaderName::from_static("x-error-code"))?.as_deref()
                            == Some("RevisionNotFound")
                        && !r.headers().contains_key(h::LOCATION)
                        && !r.headers().contains_key(h::RETRY_AFTER)
                        && header(r, h::CONTENT_TYPE)?.is_none_or(|t| {
                            t.split(';')
                                .next()
                                .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
                        })
                        && header(r, h::CONTENT_ENCODING)?
                            .is_none_or(|v| v.eq_ignore_ascii_case("identity"))
                    {
                        return response.map(Some).map_err(|_| Error::Unavailable);
                    }
                    if pinned_probe && code == 200 && r.headers().contains_key("x-error-code") {
                        return Err(Error::Invalid);
                    }
                    if matches!(code, 301 | 302 | 303 | 307 | 308) {
                        if self.fixed_metadata_origin && range.is_none() {
                            return Err(Error::Restricted);
                        }
                        hops += 1;
                        if hops > 5 {
                            return Err(Error::Restricted);
                        }
                        let next = url
                            .join(&header(r, h::LOCATION)?.ok_or(Error::Invalid)?)
                            .map_err(|_| Error::Invalid)?;
                        if delivery::check(
                            &next,
                            header(r, h::DATE)?.as_deref(),
                            SystemTime::now(),
                        )? {
                            if hops != 1
                                || range.is_none()
                                || r.headers().contains_key("x-error-code")
                            {
                                return Err(Error::Restricted);
                            }
                            return Ok(None);
                        }
                        url = next;
                        continue;
                    }
                    (
                        code,
                        restricted,
                        header(r, h::RETRY_AFTER)?
                            .and_then(|v| web::retry_after(&v, SystemTime::now())),
                    )
                }
                Err(_) => (0, false, None),
            };
            let decision = attempts
                .borrow_mut()
                .decide(code, restricted, false, retry, jitter());
            match decision {
                web::Decision::Stream => {
                    let r = response.map_err(|_| Error::Unavailable)?;
                    if header(&r, h::CONTENT_ENCODING)?
                        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
                        || header(&r, h::CONTENT_TYPE)?
                            .is_some_and(|v| v.to_ascii_lowercase().contains("text/html"))
                    {
                        return Err(Error::Restricted);
                    }
                    return Ok(Some(r));
                }
                web::Decision::WaitMillis(ms) => {
                    drop(response);
                    self.retry_window.set(self.retry_window.get().extend(ms));
                }
                web::Decision::Pause => {
                    self.retry_window.set(RetryWindow::Paused);
                    return Err(Error::Throttled);
                }
                web::Decision::Denied => return Err(Error::Restricted),
                web::Decision::Resolve => return Err(Error::Replan),
                _ => {
                    return Err(if code == 429 {
                        Error::Throttled
                    } else {
                        Error::Unavailable
                    });
                }
            }
        }
    }
    async fn section(
        &self,
        path: &str,
        range: Range<u64>,
        size: u64,
        permitted: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<u8>>> {
        let Some(mut r) = self
            .fetch_inner(path, Some(range.clone()), &self.attempts, false, permitted)
            .await?
        else {
            return Ok(None);
        };
        let length = range.end - range.start;
        let status = r.status().as_u16();
        let headers = validate(
            &Response {
                status,
                encoding: None,
                range: header(&r, h::CONTENT_RANGE)?,
                restriction: false,
                body: Box::new(io::empty()),
            },
            range,
            size,
        )
        .and_then(|_| {
            if r.content_length().is_some_and(|n| n != length) {
                Err(Error::Invalid)
            } else {
                Ok(())
            }
        });
        // Even an ignored range can carry a challenge. Inspect before the
        // caller can decide to retry with a full stream.
        let mut data = Vec::with_capacity(if headers.is_ok() {
            length as usize
        } else {
            access::LIMIT
        });
        loop {
            poll()?;
            let chunk = match r.chunk().await {
                Ok(Some(chunk)) => chunk,
                result => {
                    if data.len() < access::LIMIT {
                        access::check(&data, false)?;
                    }
                    headers?;
                    result.map_err(|_| Error::Interrupted)?;
                    break;
                }
            };
            if headers.is_err() {
                data.extend(chunk.iter().take(access::LIMIT.saturating_sub(data.len())));
                if data.len() == access::LIMIT {
                    access::check(&data, false)?;
                    headers?;
                }
                continue;
            }
            if chunk.len() > (length as usize).saturating_sub(data.len()) {
                data.extend(chunk.iter().take(access::LIMIT.saturating_sub(data.len())));
                access::check(&data, false)?;
                return Err(Error::Invalid);
            }
            let before = data.len();
            data.extend_from_slice(&chunk);
            if before < access::LIMIT && data.len() >= access::LIMIT {
                access::check(&data, false)?;
            }
        }
        if data.len() != length as usize {
            return Err(Error::Interrupted);
        }
        Ok(Some(data))
    }

    fn refresh(&mut self, path: &str) -> Result<()> {
        if !self.refreshed.insert(path.to_owned()) {
            return Err(Error::Restricted);
        }
        poll()
    }

    // The runtime owns at most four requests for the one active file. Dropping
    // the future cancels every sibling. Only the caller can write checkpoints.
    fn parallel(
        &mut self,
        file: &RemoteFile,
        path: String,
        range: Range<u64>,
        permitted: &dyn Fn() -> bool,
    ) -> Result<Response<'_>> {
        if self.batched_file.as_ref() != Some(file)
            || self.batch.front().is_none_or(|(r, _)| r != &range)
        {
            self.batch.clear();
            self.batched_file = Some(file.clone());
            let ranges = (range.start..file.size)
                .step_by(super::CHUNK as usize)
                .take(4)
                .map(|n| n..n.saturating_add(super::CHUNK).min(file.size))
                .collect::<Vec<_>>();
            let mut ready = std::collections::BTreeMap::new();
            while ready.len() < ranges.len() {
                let result = {
                    let mut jobs = ranges
                        .iter()
                        .filter(|r| !ready.contains_key(&r.start))
                        .cloned()
                        .map(|r| {
                            let job =
                                Box::pin(self.section(&path, r.clone(), file.size, permitted));
                            (r, job, None)
                        })
                        .collect::<Vec<_>>();
                    drive_payload(
                        &self.runtime,
                        None,
                        permitted,
                        std::future::poll_fn(|cx| {
                            use std::task::Poll;
                            let mut waiting = false;
                            for (_, job, out) in &mut jobs {
                                if out.is_some() {
                                    continue;
                                }
                                match job.as_mut().poll(cx) {
                                    Poll::Pending => waiting = true,
                                    Poll::Ready(Err(e))
                                        if matches!(e, Error::Restricted | Error::Cancelled) =>
                                    {
                                        return Poll::Ready(Err(e));
                                    }
                                    Poll::Ready(value) => *out = Some(value),
                                }
                            }
                            if waiting {
                                return Poll::Pending;
                            }
                            // No transient retry or serial restart may mask a denial,
                            // changed representation, malformed header or exhausted budget.
                            for e in [
                                Error::Invalid,
                                Error::Replan,
                                Error::Throttled,
                                Error::Unavailable,
                                Error::Restart,
                            ] {
                                if jobs.iter().any(
                                    |(_, _, out)| matches!(out,Some(Err(actual)) if *actual==e),
                                ) {
                                    return Poll::Ready(Err(e));
                                }
                            }
                            Poll::Ready(
                                jobs.iter_mut()
                                    .map(|(r, _, out)| {
                                        Ok((r.clone(), out.take().ok_or(Error::Invalid)?))
                                    })
                                    .collect::<Result<VecDeque<_>>>(),
                            )
                        }),
                    )
                };
                // Keep complete siblings in this bounded wave only. A short
                // body retries its own range, without consuming a link refresh.
                // Never make this data available for commit on a partial wave.
                let mut expired = false;
                let mut interrupted = false;
                for (span, bytes) in result? {
                    match bytes {
                        Ok(Some(data)) => {
                            ready.insert(span.start, (span, data));
                        }
                        Ok(None) => expired = true,
                        Err(Error::Interrupted) => interrupted = true,
                        Err(error) => return Err(error),
                    }
                }
                if expired {
                    self.refresh(&path)?;
                }
                if interrupted {
                    self.interrupted_guarded(permitted)?;
                }
            }
            self.batch = ready.into_values().collect();
        }
        let (_, data) = self.batch.pop_front().ok_or(Error::Invalid)?;
        Ok(Response {
            status: 206,
            restriction: false,
            encoding: None,
            range: Some(format!(
                "bytes {}-{}/{}",
                range.start,
                range.end - 1,
                file.size
            )),
            body: Box::new(io::Cursor::new(data)),
        })
    }
    fn body(&self, response: reqwest::Response) -> Body {
        Body {
            budget: None,
            traffic: None,
            runtime: self.runtime.clone(),
            response,
            pending: bytes::Bytes::new(),
        }
    }
    /// Anonymous availability observation. Only a scoped Hub may probe a
    /// full commit, and ordinary missing pages remain inconclusive.
    pub fn pin_available(&self, repo: &str, pin: &str) -> Result<bool> {
        self.pin_available_guarded(repo, pin, || true)
    }
    pub fn pin_available_guarded(
        &self,
        repo: &str,
        pin: &str,
        permitted: impl Fn() -> bool,
    ) -> Result<bool> {
        if !self.fixed_metadata_origin
            || self.authorization.is_some()
            || !valid_repo(repo)
            || !super::hex(pin, 40)
        {
            return Err(Error::Invalid);
        }
        let path = format!("/api/models/{repo}/revision/{pin}?blobs=true");
        let r = drive_payload(
            &self.runtime,
            None,
            &permitted,
            self.fetch_inner(&path, None, &RefCell::default(), true, &permitted),
        )?
        .ok_or(Error::Restricted)?;
        if r.status().as_u16() == 404 {
            return Ok(false);
        }
        let observed = snapshot(repo, pin, &self.read_json(r, &permitted)?)?;
        if observed.files.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(true)
    }
    fn read_json(&self, r: reqwest::Response, permitted: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        if r.status().as_u16() != 200 || r.content_length().is_some_and(|n| n > LIMIT) {
            return Err(Error::Invalid);
        }
        Self::metadata_bytes(self.body(r).guarded(permitted))
    }
    fn metadata_bytes(body: impl Read) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        let result = body.take(LIMIT + 1).read_to_end(&mut bytes);
        // The Read adapter maps a stopped response to ConnectionAborted.
        // Preserve cancellation instead of recording a transient source failure.
        poll()?;
        result.map_err(|_| Error::Interrupted)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::Invalid);
        }
        access::check(&bytes, false)?;
        Ok(bytes)
    }
    pub fn resolve(&self, repo: &str, revision: &str) -> Result<Snapshot> {
        self.resolve_guarded(repo, revision, || true)
    }
    pub fn resolve_guarded(
        &self,
        repo: &str,
        revision: &str,
        permitted: impl Fn() -> bool,
    ) -> Result<Snapshot> {
        if !valid_repo(repo) || !identifier(revision) {
            return Err(Error::Invalid);
        }
        let path = format!("/api/models/{repo}/revision/{revision}?blobs=true");
        let response = drive_payload(
            &self.runtime,
            None,
            &permitted,
            self.fetch_inner(&path, None, &RefCell::default(), false, &permitted),
        )?
        .ok_or(Error::Restricted)?;
        snapshot(repo, revision, &self.read_json(response, &permitted)?)
    }
    pub fn search(&self, term: &str) -> Result<Vec<String>> {
        self.search_guarded(term, &|| true)
    }
    pub fn search_guarded(&self, term: &str, permitted: &dyn Fn() -> bool) -> Result<Vec<String>> {
        self.ranked_guarded(term, false, |_| false, permitted)
    }
    pub fn ranked_search(
        &self,
        term: &str,
        gguf: bool,
        preferred: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>> {
        self.ranked_guarded(term, gguf, preferred, &|| true)
    }
    /// Anonymous bounded Hub browsing. Only download file metadata on selection.
    pub fn browse(&self, term: Option<&str>, recent: bool) -> Result<Vec<Listing>> {
        let path = match term {
            Some(q) if identifier(q) && !recent => {
                format!("/api/models?search={q}&sort=downloads&limit=50")
            }
            Some(_) => return Err(Error::Invalid),
            None if recent => "/api/models?sort=lastModified&limit=50".into(),
            None => "/api/models?sort=downloads&limit=50".into(),
        };
        let rows = self.listings(&path, &|| true)?;
        let mut seen = std::collections::BTreeSet::new();
        Ok(rows
            .into_iter()
            .filter(|m| seen.insert(m.repo.to_ascii_lowercase()))
            .collect())
    }
    fn listings(&self, path: &str, permitted: &dyn Fn() -> bool) -> Result<Vec<Listing>> {
        let response = drive_payload(
            &self.runtime,
            None,
            permitted,
            self.fetch_inner(path, None, &RefCell::default(), false, permitted),
        )?
        .ok_or(Error::Restricted)?;
        let raw = self.read_json(response, permitted)?;
        let wrapper = [b"{\"results\":".as_slice(), &raw, b"}"].concat();
        let doc = records::parse(&wrapper).map_err(|_| Error::Invalid)?;
        let rows = doc
            .get("results")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() <= 50)
            .ok_or(Error::Invalid)?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let repo = row.get("id")?.as_str().filter(|id| valid_repo(id))?;
                Some(Listing {
                    repo: repo.to_owned(),
                    downloads: row.get("downloads").and_then(|n| n.as_u64()),
                    restricted: row
                        .get("private")
                        .is_some_and(|v| v.as_bool() != Some(false))
                        || row.get("gated").is_some_and(|v| v.as_bool() != Some(false)),
                })
            })
            .collect())
    }
    fn ranked_guarded(
        &self,
        term: &str,
        gguf: bool,
        preferred: impl Fn(&str) -> bool,
        permitted: &dyn Fn() -> bool,
    ) -> Result<Vec<String>> {
        if !identifier(term) {
            return Err(Error::Invalid);
        }
        let filter = if gguf { "&filter=gguf" } else { "" };
        let path = format!("/api/models?search={term}{filter}&sort=downloads&limit=50");
        let rows = self.listings(&path, permitted)?;
        let mut ranked = Vec::new();
        for row in &rows {
            let id = &row.repo;
            let Some((owner, name)) = id.split_once('/') else {
                continue;
            };
            let downloads = row.downloads.unwrap_or_default();
            ranked.push((
                !name.eq_ignore_ascii_case(term),
                !preferred(owner),
                std::cmp::Reverse(downloads),
                id,
            ));
        }
        ranked.sort_unstable();
        let mut seen = std::collections::BTreeSet::new();
        Ok(ranked
            .into_iter()
            .filter(|(_, _, _, id)| seen.insert(id.to_ascii_lowercase()))
            .map(|(_, _, _, id)| id.to_owned())
            .take(3)
            .collect())
    }
}
impl RangeSource for Hub {
    fn isolated_retry(&mut self, file: &RemoteFile) -> Result<()> {
        self.stream = None;
        self.batch.clear();
        self.serial = Some(file.request()?);
        Ok(())
    }
    fn revalidate(&mut self, file: &RemoteFile) -> Result<()> {
        self.recheck(file, &|| true)
    }
    fn interrupted(&mut self) -> Result<()> {
        self.interrupted_guarded(&|| true)
    }
    fn committed(&mut self) {
        self.attempts.borrow_mut().progress();
    }

    fn open(&mut self, file: &RemoteFile, range: Range<u64>) -> Result<Response<'_>> {
        self.open_permitted(file, range, &|| true, false)
    }
    fn replacement(&mut self, file: &RemoteFile, range: Range<u64>) -> Result<Response<'_>> {
        self.open_permitted(file, range, &|| true, true)
    }
}

// Borrow the live writer check for this transfer only. The reusable client
// must never carry a previous transaction's permission into the next job.
struct GuardedHub<'a> {
    hub: &'a mut Hub,
    permitted: &'a dyn Fn() -> bool,
}

impl Drop for GuardedHub<'_> {
    fn drop(&mut self) {
        self.hub.stream = None;
        self.hub.batch.clear();
    }
}

impl RangeSource for GuardedHub<'_> {
    fn isolated_retry(&mut self, file: &RemoteFile) -> Result<()> {
        self.hub.isolated_retry(file)
    }
    fn revalidate(&mut self, file: &RemoteFile) -> Result<()> {
        self.hub.recheck(file, self.permitted)
    }
    fn interrupted(&mut self) -> Result<()> {
        self.hub.interrupted_guarded(self.permitted)
    }
    fn committed(&mut self) {
        self.hub.committed()
    }
    fn open(&mut self, file: &RemoteFile, range: Range<u64>) -> Result<Response<'_>> {
        self.hub.open_permitted(file, range, self.permitted, false)
    }
    fn replacement(&mut self, file: &RemoteFile, range: Range<u64>) -> Result<Response<'_>> {
        self.hub.open_permitted(file, range, self.permitted, true)
    }
}

impl Hub {
    pub fn guarded<'a>(&'a mut self, permitted: &'a dyn Fn() -> bool) -> impl RangeSource + 'a {
        GuardedHub {
            hub: self,
            permitted,
        }
    }
    fn interrupted_guarded(&mut self, permitted: &dyn Fn() -> bool) -> Result<()> {
        self.stream = None;
        poll()?;
        if self.traffic.as_ref().is_some_and(traffic::Traffic::paused) {
            return Ok(());
        }
        match self
            .attempts
            .borrow_mut()
            .decide(0, false, false, None, jitter())
        {
            web::Decision::WaitMillis(ms) => backoff(ms, permitted),
            _ => Err(Error::Interrupted),
        }
    }
    fn recheck(&self, file: &RemoteFile, permitted: &dyn Fn() -> bool) -> Result<()> {
        let version = self.resolve_guarded(&file.repo, &file.revision, permitted)?;
        if !version.files.contains(file) {
            return Err(Error::Replan);
        }
        Ok(())
    }
    fn open_permitted<'a>(
        &'a mut self,
        file: &RemoteFile,
        range: Range<u64>,
        permitted: &'a dyn Fn() -> bool,
        exact: bool,
    ) -> Result<Response<'a>> {
        if range.end <= range.start || range.end > file.size || !valid_repo(&file.repo) {
            return Err(Error::Invalid);
        }
        if !permitted() {
            return Err(Error::Cancelled);
        }
        let path = file.request()?;
        if let Some(traffic) = &self.traffic
            && traffic.wait_after(&self.runtime, permitted, || self.stream = None)?
        {
            self.recheck(file, permitted)?;
        }
        // A delegated allowance covers one contiguous stream at a time.
        // Reassess the entire requested suffix before each new connection.
        if exact {
            self.stream = None;
        }
        if !exact
            && self.budget.is_none()
            && self.traffic.is_none()
            && file.size > 256 << 20
            && file.hash.is_some()
            && self.serial.as_ref() != Some(&path)
            && range.start.is_multiple_of(super::CHUNK)
            && range.end == range.start.saturating_add(super::CHUNK).min(file.size)
        {
            self.stream = None;
            return self.parallel(file, path, range, permitted);
        }
        self.batch.clear();
        // One bounded HTTP stream per contiguous suffix. The transfer engine
        // independently validates and commits each 8 MiB section in order.
        if !self
            .stream
            .as_ref()
            .is_some_and(|(p, n, _)| p == &path && *n == range.start)
        {
            self.stream = None;
            let whole = if exact {
                range.clone()
            } else {
                range.start..file.size
            };
            let requested = whole.end - whole.start;
            if self
                .budget
                .as_ref()
                .is_some_and(|b| !b.permits(whole.end - whole.start))
            {
                return Err(Error::Restricted);
            }
            let r = loop {
                match drive_payload(
                    &self.runtime,
                    self.traffic.as_ref(),
                    permitted,
                    self.fetch_inner(&path, Some(whole.clone()), &self.attempts, false, permitted),
                ) {
                    Ok(Some(response)) => break response,
                    Ok(None) => self.refresh(&path)?,
                    Err(Error::Interrupted)
                        if self.traffic.as_ref().is_some_and(traffic::Traffic::paused) =>
                    {
                        if let Some(t) = &self.traffic {
                            t.wait(&self.runtime, permitted)?;
                        }
                        self.recheck(file, permitted)?;
                    }
                    Err(error) => return Err(error),
                }
            };
            let code = r.status().as_u16();
            let actual = header(&r, h::CONTENT_RANGE)?;
            if code == 200 && (exact || range.start != 0 || actual.is_some()) {
                let mut body = self.body(r);
                body.budget = self.budget.clone();
                body.traffic = self.traffic.clone();
                return Err(access::ignored_range(body.guarded(permitted)));
            }
            if code == 200 {
                if r.content_length() != Some(file.size) {
                    return Err(Error::Invalid);
                }
            } else {
                validate(
                    &Response {
                        status: code,
                        encoding: None,
                        range: actual,
                        restriction: false,
                        body: Box::new(io::empty()),
                    },
                    whole,
                    file.size,
                )?;
            }
            if r.content_length().is_some_and(|n| n != requested) {
                return Err(Error::Invalid);
            }
            let mut body = self.body(r);
            if self.budget.is_some() && body.response.content_length() != Some(requested) {
                return Err(Error::Invalid);
            }
            body.budget = self.budget.clone();
            body.traffic = self.traffic.clone();
            let body = access::inspect(body.guarded(permitted), requested, false)?;
            if exact {
                // A replacement ends at the requested boundary. The missing
                // suffix, even if adjacent, needs a separate HTTP response.
                return Ok(Response {
                    status: code,
                    restriction: false,
                    encoding: None,
                    range: Some(format!(
                        "bytes {}-{}/{}",
                        range.start,
                        range.end - 1,
                        file.size
                    )),
                    body: Box::new(body),
                });
            }
            let (prefix, reader) = body.into_inner();
            self.stream = Some((
                path,
                range.start,
                Stream {
                    prefix,
                    body: reader.body,
                },
            ));
        }
        let (_, next, body) = self.stream.as_mut().ok_or(Error::Invalid)?;
        *next = range.end;
        let body = (&mut body.prefix).chain(Reading {
            checked_at: Instant::now(),
            body: &mut body.body,
            permitted,
        });
        let stream: Box<dyn Read + '_> = if range.end == file.size {
            Box::new(body)
        } else {
            Box::new(body.take(range.end - range.start))
        };
        Ok(Response {
            status: 206,
            restriction: false,
            encoding: None,
            range: Some(format!(
                "bytes {}-{}/{}",
                range.start,
                range.end - 1,
                file.size
            )),
            body: stream,
        })
    }
}
#[cfg(unix)]
pub struct Staged {
    pub checkpoints: std::collections::BTreeMap<String, rlq_vault::fsx::Stamp>,
    pub directory: rlq_vault::fsx::Directory,
    pub mapping: std::collections::BTreeMap<String, String>,
    pub digests: std::collections::BTreeMap<String, String>,
    pub reused: u64,
}

#[cfg(unix)]
impl Snapshot {
    /// The caller holds the destination writer guard. A changed commit, selection
    /// or evidence creates a different directory. No remote name is a part path.
    pub fn stage(
        &self,
        parent: &rlq_vault::fsx::Directory,
        source: &mut impl RangeSource,
        poll: impl FnMut() -> Result<()>,
    ) -> Result<Staged> {
        self.stage_reporting(uuid::Uuid::now_v7(), parent, source, poll, |_, _, _| {})
    }

    /// Report one-based file number, aggregate durable high water and file verification.
    pub fn stage_reporting(
        &self,
        job: uuid::Uuid,
        parent: &rlq_vault::fsx::Directory,
        source: &mut impl RangeSource,
        mut poll: impl FnMut() -> Result<()>,
        mut progress: impl FnMut(u64, u64, bool),
    ) -> Result<Staged> {
        use rlq_vault::fsx::{Directory, Failure};
        fn folder(parent: &Directory, name: &str) -> Result<Directory> {
            let dir = match parent.child(name) {
                Ok(d) => d,
                Err(Failure(io::ErrorKind::NotFound, ..)) => parent.mkdir(name)?,
                Err(e) => return Err(e.into()),
            };
            dir.require_vault_write()?;
            Ok(dir)
        }
        if !rlq_vault::paths::payload_set(self.files.iter().map(|file| file.path.as_str())) {
            return Err(Error::Invalid);
        }
        parent.require_vault_write()?;
        let raw = serde_json::to_vec(self).map_err(|_| Error::Invalid)?;
        let directory = folder(parent, &format!("transfer-{}", records::digest(&raw)))?;
        let mut result = Staged {
            checkpoints: Default::default(),
            directory,
            mapping: Default::default(),
            digests: Default::default(),
            reused: 0,
        };
        let mut base = 0u64;
        for (index, file) in self.files.iter().enumerate() {
            let ordinal = index as u64 + 1;
            let total = base.checked_add(file.size).ok_or(Error::Invalid)?;
            let mut high = 0;
            poll()?;
            let key = records::digest(&serde_json::to_vec(file).map_err(|_| Error::Invalid)?);
            // Keep the original part intact. A retry has a separate durable
            // identity, so a process restart cannot append to a failed stream.
            let retry = format!("{key}-retry");
            let retry_exists = match result.directory.child(&retry) {
                Ok(_) => true,
                Err(Failure(io::ErrorKind::NotFound, ..)) => false,
                Err(e) => return Err(e.into()),
            };
            let mut attempt = |name: &str| -> Result<(u64, String)> {
                poll()?;
                if name == retry {
                    source.isolated_retry(file)?;
                }
                let sub = folder(&result.directory, name)?;
                let mut sink = sub.part()?;
                let transfer =
                    super::transfer_reporting(job, file, source, &mut sink, &mut poll, |end| {
                        if end > high
                            && (high == 0 || end == file.size || end - high >= 64 * 1024 * 1024)
                        {
                            high = end;
                            progress(ordinal, base + end, false);
                        }
                    });
                if transfer.is_ok()
                    && let Some(stamp) = sink.checkpoint_stamp()?
                {
                    result.checkpoints.insert(file.path.clone(), stamp);
                }
                // A failed isolated retry is terminal for this approval.
                // Preserve its bytes under a non-resumable, no-clobber name.
                // Otherwise a new approval would replay the same corrupt tail.
                if name == retry && matches!(transfer, Err(Error::Mismatch | Error::Restart)) {
                    let object = sub.identity();
                    result.directory.promote(
                        name,
                        object,
                        &result.directory,
                        &format!("failed-{key}-{}", object.inode),
                    )?;
                }
                transfer
            };
            let (key, (previous, digest)) = if retry_exists {
                let verified = attempt(&retry)?;
                (retry, verified)
            } else {
                match attempt(&key) {
                    Ok(verified) => (key, verified),
                    Err(Error::Restart | Error::Mismatch) if file.hash.is_some() => {
                        let verified = attempt(&retry)?;
                        (retry, verified)
                    }
                    Err(e) => return Err(e),
                }
            };
            result.reused = result.reused.checked_add(previous).ok_or(Error::Invalid)?;
            result
                .mapping
                .insert(file.path.clone(), format!("{key}/data.part"));
            result.digests.insert(file.path.clone(), digest);
            base = total;
            progress(ordinal, base, true);
        }
        Ok(result)
    }
}

mod release;
pub use release::{
    llama_archive, llama_archive_guarded, llama_release, llama_tag, llama_tag_guarded,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_during_dispatch_guard_or_metadata_body_stops_the_check() {
        let flag = cancellation();
        let dispatch = before_dispatch(&|| {
            flag.store(true, Ordering::SeqCst);
            true
        });
        flag.store(false, Ordering::SeqCst);
        assert_eq!(dispatch, Err(Error::Cancelled));
        assert_eq!(before_dispatch(&|| false), Err(Error::Cancelled));

        struct Broken(bool);
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    cancellation().store(true, Ordering::SeqCst);
                }
                Err(io::ErrorKind::ConnectionAborted.into())
            }
        }
        let body = Hub::metadata_bytes(b"{".as_slice().chain(Broken(true)));
        flag.store(false, Ordering::SeqCst);
        assert_eq!(body, Err(Error::Cancelled));
        assert_eq!(Hub::metadata_bytes(Broken(false)), Err(Error::Interrupted));
    }
    #[test]
    fn token_never_follows_redirects_or_reaches_delivery_hosts() -> Result<()> {
        let header = bearer("synthetic-sentinel")?;
        assert!(header.is_sensitive());
        assert!(!format!("{header:?}").contains("synthetic-sentinel"));
        for bad in ["", "a b", "a\r\nx: injected", "a/b"] {
            assert!(bearer(bad).is_err());
        }
        let repo = Url::parse("https://huggingface.co/user/model").map_err(|_| Error::Invalid)?;
        assert!(authorised_origin(&repo, 0));
        assert!(!authorised_origin(&repo, 1));
        for other in [
            "https://cas-bridge.xethub.hf.co/file",
            "http://huggingface.co/",
            "https://huggingface.co:8443/",
            "https://huggingface.co.example.org/",
        ] {
            let url = Url::parse(other).map_err(|_| Error::Invalid)?;
            assert!(!authorised_origin(&url, 0));
        }
        Ok(())
    }
    #[test]
    fn licence_is_informational_gate_is_mandatory() -> Result<()> {
        for licence in [
            "apache-2.0",
            "other",
            "non-commercial",
            "unknown",
            "custom terms",
        ] {
            let mut doc = serde_json::json!({"id":"a/b","private":false,"gated":false,"sha":"a".repeat(40),"cardData":{"license":licence},"siblings":[{"rfilename":"LICENSE","size":1,"blobId":"b".repeat(40)}]});
            assert!(snapshot("a/b", "main", doc.to_string().as_bytes()).is_ok());
            *doc.get_mut("gated").ok_or(Error::Invalid)? = serde_json::json!("manual");
            assert!(matches!(
                snapshot("a/b", "main", doc.to_string().as_bytes()),
                Err(Error::Restricted)
            ));
        }
        Ok(())
    }
    #[test]
    fn transport_boundaries() {
        assert!(Hub::new(true).is_err());
        for s in [
            "http://huggingface.co",
            "https://huggingface.co.attacker.invalid",
            "https://user@huggingface.co",
            "https://127.0.0.1",
            "https://huggingface.co:8443",
        ] {
            assert!(Url::parse(s).is_ok_and(|u| target(&u).is_err()));
        }
    }
}
