//! A single-model gateway running in the dedicated watcher process.
use super::*;
use crate::gateway::http::{Listener, Reply, TextClient};
use rlq_vault::layout::Vault;
use std::{net::SocketAddrV4, path::Path, sync::Arc};
use tokio::time::timeout;

#[derive(Debug, PartialEq, Eq)]
pub enum SessionEnd {
    Revoked,
    Engine(End),
}
pub struct Session {
    listener: Listener,
    job: Arc<Job>,
}
impl Session {
    /// Only a job that has completed authenticated readiness can bind.
    /// Return the private delivery path separately from the public address.
    pub async fn bind(
        job: Job,
        port: u16,
        home: &Path,
        path: &Path,
        vault: Vault,
    ) -> io::Result<(Self, PathBuf)> {
        if job.scope.comparison_only
            || !job.ready
            || job.scope.routes.is_empty()
            || job.alive().is_err()
            || job.assets.generation.verify_vault(&vault, path).is_err()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let key = &job
            .credential
            .as_ref()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .key;
        let mut listener = Listener::bind_engine(port, &job.scope.model, key).await?;
        job.alive().map_err(|_| io::ErrorKind::PermissionDenied)?;
        let file = match &job.scope.recording {
            Some(review) => review.deliver(&mut listener.gateway, home, path, vault)?,
            #[cfg(test)]
            None => listener
                .gateway
                .issue_file(home, path, vault)
                .map_err(|_| io::ErrorKind::PermissionDenied)?,
            #[cfg(not(test))]
            None => return Err(io::ErrorKind::PermissionDenied.into()),
        };
        job.alive().map_err(|_| io::ErrorKind::PermissionDenied)?;
        Ok((
            Self {
                listener,
                job: Arc::new(job),
            },
            file,
        ))
    }
    /// A dedicated client session requires an exact grant from the watcher.
    pub fn for_client(mut self, client: TextClient) -> io::Result<Self> {
        if self.job.scope.routes.as_slice() != [client.route()] {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.listener = self.listener.for_client(client);
        Ok(self)
    }

    /// Restrict this session to one protocol. A missing Responses route
    /// still fails authorization against the verified job scope.
    pub fn codex_text(mut self) -> Self {
        self.listener = self.listener.codex_text();
        self
    }

    pub fn address(&self) -> SocketAddrV4 {
        self.listener.gateway.bind_address()
    }
    fn ended(&self) -> io::Result<Option<SessionEnd>> {
        if self.listener.gateway.private_key().is_none() {
            return Ok(Some(SessionEnd::Revoked));
        }
        if let Some(end) = self.job.watch.control(0)? {
            return Ok(Some(SessionEnd::Engine(end)));
        }
        if self.job.exited()? {
            return Ok(Some(SessionEnd::Engine(End::Exited)));
        }
        self.job
            .alive()
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        Ok(None)
    }
    async fn serve(&self, ready: impl Future<Output = io::Result<()>>) -> io::Result<SessionEnd> {
        let routes = self
            .job
            .scope
            .routes
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let generation = tokio::sync::Semaphore::new(1);
        let connections = crate::gateway::http::connections(|| async {
            // One request per connection. Hold the permit through backpressure.
            let permit = std::sync::OnceLock::new();
            self.listener
                .serve_one(&routes, async |call| {
                    use crate::gateway::Denied::Unavailable;
                    if call.route == "/v1/models" {
                        self.job.alive().map_err(|_| Unavailable)?;
                        let list = serde_json::json!({
                            "object": "list",
                            "data": [{"object": "model", "id": self.job.scope.model}]
                        });
                        return Ok(Reply::Json(list.to_string().into()));
                    }
                    permit
                        .set(generation.try_acquire().map_err(|_| Unavailable)?)
                        .map_err(|_| Unavailable)?;
                    self.job.forward(call).await
                })
                .await
        });
        // Keep a single periodic inspection alive across control ticks, even
        // while a stream is backpressured or no requests arrive. Dropping the
        // session cancels the inspector along with every connection.
        let serving = async {
            // A stalled owner must never disable control or mapping checks.
            // Accept no request until the private announcement succeeds.
            timeout(Duration::from_secs(2), ready)
                .await
                .map_err(|_| io::ErrorKind::TimedOut)??;
            if self.ended()?.is_some() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            connections.await
        };
        let monitor = self.job.monitor_mappings();
        let mut serving = std::pin::pin!(futures_util::future::try_join(monitor, serving));
        loop {
            if let Some(reason) = self.ended()? {
                return Ok(reason);
            }
            if let Ok(result) = timeout(Duration::from_millis(100), &mut serving).await {
                if let Some(reason) = self.ended()? {
                    return Ok(reason);
                }
                result?;
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }
    pub async fn run(self) -> io::Result<SessionEnd> {
        self.run_after(async { Ok(()) }).await
    }

    pub(super) async fn announce_and_run(
        self,
        file: PathBuf,
        notify: impl AsyncFnOnce(SocketAddrV4, PathBuf, [u8; 32]) -> io::Result<()>,
    ) -> io::Result<SessionEnd> {
        let address = self.address();
        let key = self
            .listener
            .gateway
            .private_key()
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let fingerprint = rlq_vault::records::digest_bytes(key.as_bytes());
        self.run_after(async move { notify(address, file, fingerprint).await })
            .await
    }

    async fn run_after(
        mut self,
        ready: impl Future<Output = io::Result<()>>,
    ) -> io::Result<SessionEnd> {
        let result = self.serve(ready).await;
        self.listener.gateway.revoke();
        drop(self.listener);
        let mut job = Arc::try_unwrap(self.job).map_err(|_| io::ErrorKind::ResourceBusy)?;
        job.stop()?;
        result
    }
}
