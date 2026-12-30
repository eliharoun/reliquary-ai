//! Each router owns a single authorised scope and its supervisor. HTTP
//! clients select an exact model ID, never a backend, path or resource cost.
use super::{Body, Denied, Dispatch, Listener, Reply};
use crate::pool::{Decision, EVENT_STREAM_HEARTBEAT, Pool, Request};
use futures_util::{StreamExt, stream};
use std::{
    collections::BTreeMap,
    io,
    net::SocketAddrV4,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

pub struct Target {
    pub content: String,
    pub runtime: String,
    pub context: u64,
    /// The supervisor must budget for all simultaneous replies.
    pub bytes: u64,
    pub parallelism: usize,
    pub routes: Vec<String>,
}

/// Implementations own process handles independently of request futures.
/// Start returns success only after verification and readiness. Stop must
/// tolerate a repeated call and acknowledge actual exit before returning.
pub trait Supervisor {
    fn start(&self, target: &Target, key: &str) -> impl Future<Output = Result<(), Denied>>;
    fn stop(&self, content: &str) -> impl Future<Output = Result<(), Denied>>;
    /// Retain the lease until completion or acknowledged cancellation if
    /// upstream work can survive dropping the returned stream.
    fn dispatch(
        &self,
        target: &Target,
        call: Dispatch<'_>,
        lease: Lease,
    ) -> impl Future<Output = Result<Reply, Denied>>;
}

struct State {
    next: u64,
    pool: Pool,
}
type Shared = Arc<Mutex<State>>;
fn lock(state: &Shared) -> Result<MutexGuard<'_, State>, Denied> {
    state.lock().map_err(|_| Denied::Unavailable)
}
struct Ticket {
    id: u64,
    state: Shared,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Ok(mut state) = lock(&self.state) {
            state.pool.finish(self.id, Instant::now());
        }
    }
}
#[derive(Clone)]
pub struct Lease(Arc<Ticket>);
impl Lease {
    pub(crate) fn retire(&self) {
        if let Ok(mut state) = lock(&self.0.state) {
            state.pool.retire(self.id());
        }
    }
    pub fn id(&self) -> u64 {
        self.0.id
    }
}
struct Stopping<'a> {
    confirmed: bool,
    state: &'a Shared,
    content: &'a str,
}
impl Drop for Stopping<'_> {
    fn drop(&mut self) {
        if !self.confirmed
            && let Ok(mut state) = lock(self.state)
        {
            state.pool.uncertain(self.content)
        }
    }
}
pub struct Router<S> {
    admissions: tokio::sync::Semaphore,
    address: SocketAddrV4,
    listener: Option<Listener>,
    targets: BTreeMap<String, Target>,
    supervisor: S,
    state: Shared,
}
impl<S: Supervisor> Router<S> {
    pub async fn bind(
        port: u16,
        targets: Vec<Target>,
        capacity: u64,
        queue: usize,
        idle: Option<Duration>,
        supervisor: S,
    ) -> io::Result<Self> {
        let mut approved = BTreeMap::new();
        if capacity == 0 || queue == 0 || targets.is_empty() || targets.len() > 128 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for t in targets {
            if t.bytes == 0
                || !(1..=crate::pool::MAX_PARALLELISM).contains(&t.parallelism)
                || t.context == 0
                || t.runtime.is_empty()
                || t.routes.is_empty()
                || t.routes.len() > 7
                || t.routes.iter().any(|route| route.len() > 64)
                || approved.insert(t.content.clone(), t).is_some()
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        let names = approved.keys().map(String::as_str).collect::<Vec<_>>();
        let listener = Listener::bind_scoped(port, &names).await?;
        let mut pool = Pool::new(capacity, queue);
        if let Some(idle) = idle {
            pool.set_timeout(idle);
        }
        Ok(Self {
            admissions: tokio::sync::Semaphore::new(crate::pool::MAX_PARALLELISM),
            address: listener.gateway.bind_address(),
            listener: Some(listener),
            targets: approved,
            supervisor,
            state: Arc::new(Mutex::new(State { pool, next: 0 })),
        })
    }
    /// Bind every target to the same reviewed text protocol before serving.
    /// Never silently discard a wider grant or translate between protocols.
    pub fn for_client(mut self, client: super::TextClient) -> io::Result<Self> {
        let route = client.route();
        if self
            .targets
            .values()
            .any(|target| target.routes.as_slice() != [route])
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let listener = self.listener.take().ok_or(io::ErrorKind::NotConnected)?;
        self.listener = Some(listener.for_client(client));
        Ok(self)
    }
    /// Replace bearer access with two ordered, model-specific turns. The
    /// file credential still controls revocation but cannot issue requests.
    pub fn limit_pair(&mut self, grants: [(String, [u8; 32]); 2]) -> Result<(), Denied> {
        self.listener
            .as_mut()
            .ok_or(Denied::Forbidden)?
            .gateway
            .limit_pair(grants)
    }

    pub fn address(&self) -> SocketAddrV4 {
        self.address
    }
    pub fn private_key(&self) -> Option<&str> {
        self.listener.as_ref()?.gateway.private_key()
    }
    #[cfg(unix)]
    pub fn issue_file(
        &mut self,
        home: &std::path::Path,
        path: &std::path::Path,
        vault: rlq_vault::layout::Vault,
    ) -> Result<std::path::PathBuf, Denied> {
        self.listener
            .as_mut()
            .ok_or(Denied::Forbidden)?
            .gateway
            .issue_file(home, path, vault)
    }
    /// Warm only a target in this listener's approved map. The owner must
    /// keep this listener private until the checked file has been issued.
    pub async fn warm(&self, name: &str) -> Result<(), Denied> {
        let target = self.targets.get(name).ok_or(Denied::Forbidden)?;
        let gateway = &self.listener.as_ref().ok_or(Denied::Forbidden)?.gateway;
        let key = gateway.upstream.get(name).ok_or(Denied::Forbidden)?;
        let lease = timeout(Duration::from_secs(60), self.acquire(target, key))
            .await
            .map_err(|_| Denied::Unavailable)??;
        self.private_key().ok_or(Denied::Forbidden)?;
        drop(lease);
        Ok(())
    }

    #[cfg(unix)]
    pub fn issue_checked(
        &mut self,
        home: &std::path::Path,
        path: &std::path::Path,
        vault: rlq_vault::layout::Vault,
        verify: impl FnOnce(&rlq_vault::layout::Vault, &rlq_vault::fsx::Directory) -> Result<(), Denied>,
    ) -> Result<std::path::PathBuf, Denied> {
        self.listener
            .as_mut()
            .ok_or(Denied::Forbidden)?
            .gateway
            .issue_checked(home, path, vault, verify)
    }

    pub fn revoke(&mut self) {
        if let Some(mut listener) = self.listener.take() {
            listener.gateway.revoke()
        }
    }
    async fn stop(&self, content: &str) -> Result<(), Denied> {
        let mut guard = Stopping {
            confirmed: false,
            state: &self.state,
            content,
        };
        self.supervisor.stop(content).await?;
        if !lock(&self.state)?.pool.stopped(content) {
            return Err(Denied::Unavailable);
        }
        guard.confirmed = true;
        Ok(())
    }
    /// Poll from the supervisor's maintenance loop even without new requests.
    pub async fn expire_one(&self) -> Result<bool, Denied> {
        let decision = lock(&self.state)?.pool.expire(Instant::now());
        if let Decision::Stop(name) = decision {
            self.stop(&name).await?;
            return Ok(true);
        }
        Ok(false)
    }
    async fn acquire(&self, t: &Target, key: &str) -> Result<Lease, Denied> {
        let (id, mut decision) = {
            let mut state = lock(&self.state)?;
            state.next = state.next.checked_add(1).ok_or(Denied::Unavailable)?;
            let id = state.next;
            let r = Request {
                id,
                content: t.content.clone(),
                runtime: t.runtime.clone(),
                context: t.context,
                bytes: t.bytes,
                parallelism: t.parallelism,
            };
            (id, state.pool.submit(r, Instant::now()))
        };
        let lease = Lease(Arc::new(Ticket {
            id,
            state: self.state.clone(),
        }));
        loop {
            match decision {
                Decision::Unavailable | Decision::Invalid => return Err(Denied::Unavailable),
                Decision::Serve => return Ok(lease),
                Decision::Start => {
                    self.private_key().ok_or(Denied::Forbidden)?;
                    self.supervisor.start(t, key).await?;
                    if !lock(&self.state)?.pool.ready(&t.content, id) {
                        return Err(Denied::Unavailable);
                    }
                    return Ok(lease);
                }
                Decision::Stop(ref content) => self.stop(content).await?,
                Decision::Queued => sleep(Duration::from_millis(25)).await,
            }
            self.private_key().ok_or(Denied::Forbidden)?;
            decision = lock(&self.state)?.pool.advance_ticket(id, Instant::now());
        }
    }
    async fn route<'a>(
        &'a self,
        call: Dispatch<'_>,
        delivery: &std::sync::OnceLock<(Lease, tokio::sync::SemaphorePermit<'a>)>,
    ) -> Result<Reply, Denied> {
        let Some(data) = call.body.as_ref() else {
            let models = self
                .targets
                .values()
                .filter(|t| t.routes.iter().any(|route| route == call.route))
                .map(|t| serde_json::json!({"id":t.content,"object":"model"}))
                .collect::<Vec<_>>();
            return Ok(Reply::Json(Body::from(
                serde_json::json!({"object":"list","data":models}).to_string(),
            )));
        };
        let t = data
            .get("model")
            .and_then(|m| m.as_str())
            .and_then(|id| self.targets.get(id))
            .ok_or(Denied::Forbidden)?;
        if !t.routes.iter().any(|route| route == call.route) {
            return Err(Denied::Unsupported);
        }
        // Authenticate and validate the target before reporting saturation.
        // Count queued requests as well as replies waiting on a slow reader.
        let admission = self
            .admissions
            .try_acquire()
            .map_err(|_| Denied::Unavailable)?;
        let events = data
            .get("stream")
            .and_then(|s| s.as_bool())
            .unwrap_or(false);
        let lease = timeout(Duration::from_secs(60), self.acquire(t, call.upstream_key))
            .await
            .map_err(|_| Denied::Unavailable)??;
        self.private_key().ok_or(Denied::Forbidden)?;
        let body = match self.supervisor.dispatch(t, call, lease.clone()).await {
            Ok(Reply::Events(b)) if events => b,
            Ok(Reply::Json(b)) if !events => b,
            Err(Denied::Unavailable) => {
                lease.retire();
                return Err(Denied::Unavailable);
            }
            Err(error) => return Err(error),
            Ok(_) => {
                lease.retire();
                return Err(Denied::Unsupported);
            }
        };
        // Hyper may finish polling the body while the last bytes are still
        // buffered. Keep this one-request connection charged through flush,
        // disconnect or timeout, independently of the upstream body lease.
        delivery
            .set((lease, admission))
            .map_err(|_| Denied::Unavailable)?;
        Ok(if events {
            Reply::Events(body)
        } else {
            Reply::Json(body)
        })
    }
    /// Serve until owner cancellation or listener failure. Drop connections
    /// before draining. If this future itself is dropped, access is revoked
    /// immediately and the owner can resume cleanup with shutdown.
    pub async fn run_until(
        &mut self,
        cancel: impl Future<Output = ()>,
        grace: Duration,
    ) -> io::Result<()> {
        use futures_util::future::{Either, select};
        struct Running<'a, S: Supervisor>(&'a mut Router<S>);
        impl<S: Supervisor> Drop for Running<'_, S> {
            fn drop(&mut self) {
                self.0.revoke();
            }
        }
        let result = {
            let running = Running(self);
            let serving = std::pin::pin!(running.0.serve());
            let cancel = std::pin::pin!(cancel);
            match select(cancel, serving).await {
                Either::Left(_) => Ok(()),
                Either::Right((result, _)) => result,
            }
        };
        self.shutdown(grace).await?;
        result
    }

    /// Stop independently so a stalled supervisor cannot prevent other
    /// processes from exiting. Never return success with outstanding leases.
    pub async fn shutdown(&mut self, grace: Duration) -> io::Result<()> {
        self.revoke();
        let pending = self.targets.keys().map(|name| self.drain_one(name));
        timeout(grace, futures_util::future::try_join_all(pending))
            .await
            .map_err(|_| io::ErrorKind::TimedOut)??;
        if !self
            .state
            .lock()
            .map_err(|_| io::ErrorKind::Other)?
            .pool
            .drained()
        {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        Ok(())
    }
    async fn drain_one(&self, name: &str) -> io::Result<()> {
        loop {
            let decision = self
                .state
                .lock()
                .map_err(|_| io::ErrorKind::Other)?
                .pool
                .begin_shutdown(name);
            match decision {
                None => return Ok(()),
                Some(true) if self.stop(name).await.is_ok() => return Ok(()),
                _ => sleep(Duration::from_millis(50)).await,
            }
        }
    }
    /// Bound open connections independently of the model queue. Dropping
    /// this future cancels all connections and maintenance together.
    pub async fn serve(&self) -> io::Result<()> {
        use futures_util::future::try_join;
        // Leave one socket for authenticated overflow and model listings.
        let connections =
            super::connection_slots(crate::pool::MAX_PARALLELISM + 1, || self.serve_one());
        try_join(
            self.monitor_access(),
            try_join(connections, self.maintain()),
        )
        .await
        .map(|_| ())
    }
    // Credential checks must not wait for a supervisor to acknowledge exit.
    async fn monitor_access(&self) -> io::Result<()> {
        loop {
            if self.private_key().is_none() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            sleep(Duration::from_millis(250)).await;
        }
    }
    async fn maintain(&self) -> io::Result<()> {
        // The approved set is bounded at bind. A slow supervisor must not
        // delay another target's timer or block revocation.
        futures_util::future::try_join_all(
            self.targets.keys().map(|name| self.maintain_target(name)),
        )
        .await?;
        Ok(())
    }
    async fn maintain_target(&self, name: &str) -> io::Result<()> {
        loop {
            sleep(Duration::from_millis(250)).await;
            let expired = self
                .state
                .lock()
                .map_err(|_| io::ErrorKind::Other)?
                .pool
                .expire_target(name, Instant::now());
            if expired {
                // Cancellation and failed stops remain charged for retry.
                let _ = timeout(Duration::from_secs(5), self.stop(name)).await;
            }
        }
    }
    pub async fn serve_one(&self) -> io::Result<()> {
        let routes = self
            .targets
            .values()
            .flat_map(|t| t.routes.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let delivery = std::sync::OnceLock::new();
        self.listener
            .as_ref()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .serve_one_with(
                &routes,
                async |call| self.route(call, &delivery).await,
                |reply| {
                    let Some((lease, _)) = delivery.get() else {
                        // Model listings do not use an upstream runtime.
                        return reply;
                    };
                    let hold =
                        |body, events| held(body, lease.clone(), events, Duration::from_secs(10));
                    match reply {
                        Reply::Json(body) => Reply::Json(hold(body, false)),
                        Reply::Events(body) => Reply::Events(hold(body, true)),
                    }
                },
            )
            .await
    }
}

// Track framing across arbitrary transport chunks without buffering model text.
// A trailing CR might be the first byte of CRLF. Wait for the LF.
#[derive(Clone, Copy)]
enum EventPosition {
    Boundary,
    InLine,
    LineStart,
    BlankCr,
}

impl EventPosition {
    fn accept(&mut self, chunk: &[u8]) {
        use EventPosition::*;
        for byte in chunk {
            *self = match (*self, byte) {
                (Boundary | LineStart | BlankCr, b'\n') => Boundary,
                (InLine, b'\n') => LineStart,
                (Boundary | LineStart, b'\r') => BlankCr,
                _ => InLine,
            };
        }
    }
}

// Keep the lease through backpressure. Only inject an SSE comment at an
// event boundary. Never insert bytes inside split UTF-8, JSON or data lines.
fn held(body: Body, lease: Lease, events: bool, period: Duration) -> Body {
    Body::from_stream(stream::unfold(
        Some((
            body.into_data_stream(),
            lease,
            events.then_some(EventPosition::Boundary),
        )),
        move |state| async move {
            let (mut stream, lease, mut position) = state?;
            let item = if matches!(position, Some(EventPosition::Boundary)) {
                match timeout(period, stream.next()).await {
                    Ok(item) => item?,
                    Err(_) => Ok(axum::body::Bytes::from_static(EVENT_STREAM_HEARTBEAT)),
                }
            } else {
                stream.next().await?
            };
            match (&mut position, &item) {
                (Some(pos), Ok(chunk)) => pos.accept(chunk),
                (_, Err(_)) => {
                    lease.retire();
                    return Some((item, None));
                }
                _ => (),
            }
            Some((item, Some((stream, lease, position))))
        },
    ))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod failure;

#[cfg(all(test, unix))]
mod client_tests;
