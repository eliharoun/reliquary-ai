//! Loopback only. Never accept a URL, credentials, redirects or an ambient proxy.
use super::{Error, Result};
use reqwest::{Client, header};
use serde_json::Value;
use std::time::Duration;

thread_local! {
    static OWNER: std::cell::RefCell<Option<Box<dyn Fn() -> bool>>> = const { std::cell::RefCell::new(None) };
}

/// Check cancellation and any scoped owner before acting on a local reply.
pub fn poll() -> Result<()> {
    crate::hub::poll()?;
    OWNER.with(|slot| {
        let owner = slot.try_borrow().map_err(|_| Error::Restricted)?;
        if owner.as_ref().is_some_and(|live| !live()) {
            return Err(Error::Cancelled);
        }
        Ok(())
    })
}

/// Add an owner check for one synchronous dialogue, including inventory
/// exchanges and stalled response reads on its current-thread runtime.
pub fn while_owned<T>(live: impl Fn() -> bool + 'static, work: impl FnOnce() -> T) -> Result<T> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OWNER.with(|slot| drop(slot.take()));
        }
    }
    OWNER.with(|slot| {
        let mut current = slot.try_borrow_mut().map_err(|_| Error::Restricted)?;
        if current.is_some() {
            return Err(Error::Restricted);
        }
        *current = Some(Box::new(live));
        Ok(())
    })?;
    let _reset = Reset;
    poll()?;
    let result = work();
    poll()?;
    Ok(result)
}

// Keep the original request future and timeout across polls. Recreating the
// request here could submit the same prompt twice.
async fn interruptible<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let mut pending = std::pin::pin!(work);
    loop {
        poll()?;
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(75), pending.as_mut()).await
        {
            poll()?;
            return result;
        }
    }
}

#[test]
fn owner_loss_prevents_dispatch_and_interrupts_a_stalled_exchange() -> Result<()> {
    use std::{cell::Cell, rc::Rc};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| Error::Unavailable)?;
    let active = Rc::new(Cell::new(true));
    let observed = active.clone();
    let mut starts = 0;
    let result = while_owned(
        move || observed.get(),
        || {
            assert_eq!(while_owned(|| true, || ()), Err(Error::Restricted));
            let reply = runtime.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(3),
                    interruptible(async {
                        starts += 1;
                        active.set(false);
                        std::future::pending::<Result<()>>().await
                    }),
                )
                .await
            });
            assert!(matches!(reply, Ok(Err(Error::Cancelled))));
            let retry = runtime.block_on(interruptible(async {
                starts += 1;
                Ok(())
            }));
            assert_eq!(retry, Err(Error::Cancelled));
        },
    );
    assert_eq!(result, Err(Error::Cancelled));
    assert_eq!(starts, 1);
    assert_eq!(while_owned(|| false, || starts += 1), Err(Error::Cancelled));
    assert_eq!(starts, 1);
    while_owned(|| true, || ())?;
    poll()
}

#[test]
fn cancel_waiting_request_without_restarting_it() -> Result<()> {
    use std::sync::atomic::Ordering;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| Error::Unavailable)?;
    let flag = crate::hub::cancellation();
    let mut starts = 0;
    let result = runtime.block_on(interruptible(async {
        starts += 1;
        tokio::time::sleep(Duration::from_millis(100)).await;
        flag.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    }));
    flag.store(false, Ordering::SeqCst);
    assert_eq!(result, Err(Error::Cancelled));
    assert_eq!(starts, 1);
    Ok(())
}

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

fn loopback() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .http1_only()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| Error::Unavailable)
}

/// Change residency only for a canonical, locally imported tag. The caller
/// cannot supply generation text, a URL, or arbitrary runtime options.
pub fn ollama_memory(import: uuid::Uuid, context: Option<std::num::NonZeroU32>) -> Result<Vec<u8>> {
    if crate::records::id(&import.to_string()).is_err() || ollama_port() != 11434 {
        return Err(Error::Restricted);
    }
    let tag = format!("reliquary/{import}:latest");
    let body = match context {
        Some(n) => {
            serde_json::json!({"model":tag,"stream":false,"keep_alive":"5m","options":{"num_ctx":n.get()}})
        }
        None => serde_json::json!({"model":tag,"stream":false,"keep_alive":0}),
    };
    request("http://127.0.0.1:11434/api/generate", Some(&body))
}

pub fn ollama_running() -> Result<Vec<u8>> {
    request(&format!("http://127.0.0.1:{}/api/ps", ollama_port()), None)
}

fn request(endpoint: &str, body: Option<&Value>) -> Result<Vec<u8>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    rt.block_on(interruptible(async {
        let client = loopback()?;
        let request = match body {
            Some(doc) => client.post(endpoint).json(doc),
            None => client.get(endpoint),
        };
        let mut response = request.send().await.map_err(|_| Error::Unavailable)?;
        let limit = if body.is_some() { 65536 } else { 1 << 20 };
        if response.status() != reqwest::StatusCode::OK
            || response.headers().contains_key(header::CONTENT_ENCODING)
            || response.content_length().is_some_and(|n| n > limit as u64)
            || response
                .headers()
                .get_all(header::CONTENT_TYPE)
                .iter()
                .count()
                != 1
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
    }))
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
    runtime.block_on(interruptible(async {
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
    }))
}

/// Pull one record at a time. Dropping the iterator closes the request.
pub struct OllamaStream {
    response: reqwest::Response,
    runtime: tokio::runtime::Runtime,
    pending: bytes::Bytes,
    remaining: usize,
    closed: bool,
}

const WIRE_LIMIT: usize = 8 << 20;

pub fn ollama_stream(body: &Value) -> Result<OllamaStream> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Unavailable)?;
    let response = runtime.block_on(interruptible(async {
        loopback()?
            .post(format!("http://127.0.0.1:{}/api/chat", ollama_port()))
            .json(body)
            .send()
            .await
            .map_err(|_| Error::Unavailable)
    }))?;
    let mut types = response.headers().get_all(header::CONTENT_TYPE).iter();
    if response.status() != reqwest::StatusCode::OK
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response
            .content_length()
            .is_some_and(|n| n > WIRE_LIMIT as u64)
        || !types
            .next()
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.split(';').next())
            .is_some_and(|h| h.trim().eq_ignore_ascii_case("application/x-ndjson"))
        || types.next().is_some()
    {
        return Err(Error::Unavailable);
    }
    Ok(OllamaStream {
        response,
        runtime,
        pending: bytes::Bytes::new(),
        remaining: WIRE_LIMIT,
        closed: false,
    })
}

impl OllamaStream {
    fn read_event(&mut self) -> Result<Option<Value>> {
        let mut line = Vec::new();
        loop {
            if self.pending.is_empty() {
                let Some(chunk) = self.runtime.block_on(interruptible(async {
                    self.response.chunk().await.map_err(|_| Error::Unavailable)
                }))?
                else {
                    return if line.is_empty() {
                        Ok(None)
                    } else {
                        Err(Error::Invalid)
                    };
                };
                self.remaining = self
                    .remaining
                    .checked_sub(chunk.len())
                    .ok_or(Error::Invalid)?;
                self.pending = chunk;
            }
            let end = self.pending.iter().position(|c| *c == b'\n');
            let n = end.unwrap_or(self.pending.len());
            if n > (1 << 20) - line.len() {
                return Err(Error::Invalid);
            }
            line.extend_from_slice(&self.pending.split_to(n));
            if end.is_some() {
                let _ = self.pending.split_to(1);
                return rlq_vault::records::parse(&line)
                    .map(Some)
                    .map_err(|_| Error::Invalid);
            }
        }
    }
}
impl Iterator for OllamaStream {
    type Item = Result<Value>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.closed {
            return None;
        }
        let event = self.read_event();
        self.closed = !matches!(event, Ok(Some(_)));
        event.transpose()
    }
}
