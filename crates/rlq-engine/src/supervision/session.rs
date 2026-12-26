//! A single-model gateway running in the dedicated watcher process.
use super::*;
use crate::gateway::http::{Listener, Reply};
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
        if !job.ready || job.scope.routes.is_empty() || job.alive().is_err() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let key = &job
            .credential
            .as_ref()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .key;
        let mut listener = Listener::bind_engine(port, &job.scope.model, key).await?;
        let file = listener
            .gateway
            .issue_file(home, path, vault)
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        job.alive().map_err(|_| io::ErrorKind::PermissionDenied)?;
        Ok((
            Self {
                listener,
                job: Arc::new(job),
            },
            file,
        ))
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
    async fn serve(&self) -> io::Result<SessionEnd> {
        let routes = self
            .job
            .scope
            .routes
            .iter()
            .map(String::as_str)
            .chain(["/v1/models"])
            .collect::<Vec<_>>();
        loop {
            let serving = self.listener.serve_one(&routes, async |call| {
                if call.route == "/v1/models" {
                    let list = serde_json::json!({
                        "object": "list",
                        "data": [{"object": "model", "id": self.job.scope.model}]
                    });
                    return Ok(Reply::Json(list.to_string().into()));
                }
                self.job.forward(call).await
            });
            let mut serving = std::pin::pin!(serving);
            loop {
                if let Some(reason) = self.ended()? {
                    return Ok(reason);
                }
                match timeout(Duration::from_millis(100), &mut serving).await {
                    Err(_) => continue,
                    Ok(Ok(())) => break,
                    Ok(Err(e))
                        if matches!(
                            e.kind(),
                            io::ErrorKind::InvalidData
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        break;
                    }
                    Ok(Err(e)) => return Err(e),
                }
            }
        }
    }
    pub async fn run(mut self) -> io::Result<SessionEnd> {
        let result = self.serve().await;
        self.listener.gateway.revoke();
        drop(self.listener);
        let mut job = Arc::try_unwrap(self.job).map_err(|_| io::ErrorKind::ResourceBusy)?;
        job.stop()?;
        result
    }
}
