//! A private socket name alone does not establish which child accepted us.
use super::*;
use crate::health::{Monitor, Reason, State};
use axum::body::{Body, to_bytes};
use futures_util::{StreamExt, stream};
use hyper::{Request, client::conn::http1, header::HeaderValue};
use hyper_util::rt::TokioIo;
use std::{future::poll_fn, task::Poll};
use tokio::{
    net::UnixStream,
    time::{sleep, timeout},
};

#[cfg(test)]
mod tests;

// Only these two responses are understood by the watcher. In particular, a
// proxy error, a partial document or a successful HTTP status alone cannot
// advance the launch. Never pass raw server diagnostics to the caller.
pub(super) async fn health_status(reply: hyper::Response<Body>) -> Result<u16, Reason> {
    let status = reply.status().as_u16();
    let expected = match status {
        200 => serde_json::json!({"status":"ok"}),
        503 => serde_json::json!({"error":{
            "code":503,"message":"Loading model","type":"unavailable_error"
        }}),
        _ => return Err(Reason::Protocol),
    };
    forward::check_media(reply.headers(), false).map_err(|_| Reason::Protocol)?;
    let bytes = to_bytes(reply.into_body(), 16384)
        .await
        .map_err(|_| Reason::Protocol)?;
    if rlq_vault::records::parse(&bytes).map_err(|_| Reason::Protocol)? != expected {
        return Err(Reason::Protocol);
    }
    Ok(status)
}

impl Job {
    pub(super) fn alive(&self) -> Result<(), Reason> {
        self.live_directory().map(drop)
    }

    fn live_directory(&self) -> Result<Directory, Reason> {
        self.checked_identity(self.inspect_directory())
    }

    fn inspect_directory(&self) -> Result<Directory, Reason> {
        if self
            .watch
            .control(0)
            .map_err(|_| Reason::Cancelled)?
            .is_some()
        {
            return Err(Reason::Cancelled);
        }
        if self.child.is_none() || self.exited().map_err(|_| Reason::Exited)? {
            return Err(Reason::Exited);
        }
        self.verify_launch().map_err(|_| Reason::Identity)
    }

    pub(super) async fn exchange(
        &self,
        request: axum::http::request::Builder,
        body: Body,
    ) -> Result<Option<hyper::Response<Body>>, Reason> {
        self.checked_identity(self.exchange_inner(request, body).await)
    }

    async fn exchange_inner(
        &self,
        request: axum::http::request::Builder,
        body: Body,
    ) -> Result<Option<hyper::Response<Body>>, Reason> {
        let dir = self.live_directory()?;
        let path = self.endpoint.0.join("engine.sock");
        let uid = process::geteuid().as_raw();
        let Some(socket) = dir.engine_socket().map_err(|_| Reason::Identity)? else {
            if self.socket.get().is_some() {
                return Err(Reason::Identity);
            }
            return Ok(None);
        };
        let stream = match UnixStream::connect(path).await {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.socket.get().is_some() => {
                return Err(Reason::Identity);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(_) => return Err(Reason::Protocol),
        };
        let peer = stream.peer_cred().map_err(|_| Reason::Identity)?;
        if peer.pid() != Some(self.group.as_raw_pid()) || peer.uid() != uid {
            return Err(Reason::Identity);
        }
        // Pin only the verified peer’s endpoint. Compare both sides of
        // connect before disclosing the key.
        if dir.engine_socket().map_err(|_| Reason::Identity)? != Some(socket)
            || self.socket.get_or_init(|| socket) != &socket
        {
            return Err(Reason::Identity);
        }
        self.alive()?;
        self.check_mappings().await?;
        let key = &self.credential.as_ref().ok_or(Reason::Identity)?.key;
        let value = Zeroizing::new(format!("Bearer {}", key.as_str()));
        let mut auth = HeaderValue::from_str(&value).map_err(|_| Reason::Identity)?;
        auth.set_sensitive(true);
        let request = request
            .header("host", "localhost")
            .header("connection", "close")
            .header("authorization", auth)
            .body(body)
            .map_err(|_| Reason::Protocol)?;
        let (mut sender, driver) = http1::Builder::new()
            .max_headers(32)
            .max_buf_size(16384)
            .handshake(TokioIo::new(stream))
            .await
            .map_err(|_| Reason::Protocol)?;
        // No request bytes have been sent yet. Recheck after the handshake
        // before the first poll that could disclose the credential.
        self.alive()?;
        // Poll the HTTP driver only alongside its consumer. Dropping either
        // the request future or the returned body closes the owned socket.
        let mut driver = Some(Box::pin(driver));
        let mut drive = move |cx: &mut std::task::Context<'_>| {
            if let Some(future) = driver.as_mut()
                && let Poll::Ready(result) = future.as_mut().poll(cx)
            {
                driver = None;
                result.map_err(|_| Reason::Protocol)?;
            }
            Ok::<_, Reason>(())
        };
        let mut response = std::pin::pin!(sender.send_request(request));
        let reply = poll_fn(|cx| {
            drive(cx)?;
            response.as_mut().poll(cx).map_err(|_| Reason::Protocol)
        })
        .await?;
        let (parts, body) = reply.into_parts();
        let mut data = Body::new(body).into_data_stream();
        let body = stream::poll_fn(move |cx| {
            if drive(cx).is_err() {
                return Poll::Ready(Some(Err(io::Error::from(io::ErrorKind::InvalidData))));
            }
            data.poll_next_unpin(cx)
                .map(|v| v.map(|s| s.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))))
        });
        Ok(Some(hyper::Response::from_parts(
            parts,
            Body::from_stream(body),
        )))
    }
    async fn probe(&self) -> Result<Option<u16>, Reason> {
        let Some(reply) = self
            .exchange(Request::get("/health"), Body::empty())
            .await?
        else {
            return Ok(None);
        };
        self.alive()?;
        let status = health_status(reply).await;
        self.alive()?;
        status.map(Some)
    }

    /// Takes ownership so cancelling the readiness future also tears down
    /// the child. A repeated loading response never advances the deadline.
    pub async fn wait_ready(mut self) -> Result<Self, Reason> {
        let mut monitor = Monitor::local(self.pid(), self.endpoint.1, self.endpoint.2);
        loop {
            self.alive()?;
            let response = {
                let attempt = timeout(Duration::from_secs(2), self.probe());
                let mut pinned = std::pin::pin!(attempt);
                loop {
                    if let State::Stop(reason) = monitor.tick(Instant::now()) {
                        return Err(reason);
                    }
                    match timeout(Duration::from_millis(40), &mut pinned).await {
                        Ok(outcome) => break outcome.map_err(|_| Reason::Protocol)??,
                        Err(_) => self.alive()?,
                    }
                }
            };
            self.alive()?;
            if let Some(status) = response {
                // A verified peer answered, even if still loading. The image
                // no longer needs execute permission for a fresh process.
                self.assets.after_server_response()?;
                match monitor.observe(self.pid(), self.endpoint.1, status, 0, Instant::now()) {
                    State::Loading => (),
                    State::Stop(reason) => return Err(reason),
                    State::Ready => {
                        self.check_mappings().await?;
                        self.alive()?;
                        self.evidence.private_ipc = true;
                        self.ready = true;
                        return Ok(self);
                    }
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
    }
}
