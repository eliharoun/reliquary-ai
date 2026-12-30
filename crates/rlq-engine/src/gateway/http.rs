//! One HTTP/1 connection per serving future. Dropping the serving future cancels the
//! connection and the owned backend response stream. No detached workers.
pub use super::TextClient;
use super::{Denied, Dispatch, Gateway};
use axum::body::{Body, to_bytes};
use hyper::{
    Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{convert::Infallible, net::Ipv4Addr, time::Duration};
use tokio::{net::TcpListener, time::timeout};

mod claude_stream;
mod codex_stream;
mod delivery;
mod errors;
pub mod scheduled;
mod text_stream;

pub enum Reply {
    Json(Body),
    Events(Body),
}

/// Bound simultaneous connections. Malformed clients must not terminate the listener.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) async fn connections<F: Future<Output = std::io::Result<()>>>(
    serve: impl Fn() -> F,
) -> std::io::Result<()> {
    connection_slots(crate::pool::MAX_PARALLELISM, serve).await
}

async fn connection_slots<F: Future<Output = std::io::Result<()>>>(
    slots: usize,
    serve: impl Fn() -> F,
) -> std::io::Result<()> {
    use std::io;
    futures_util::future::try_join_all((0..slots).map(|_| async {
        loop {
            match serve().await {
                Ok(()) => (),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::InvalidData
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::ConnectionReset
                    ) => {}
                Err(e) => return Err::<(), _>(e),
            }
            tokio::task::yield_now().await;
        }
    }))
    .await
    .map(|_| ())
}

pub struct Listener {
    socket: TcpListener,
    pub gateway: Gateway,
}
impl Listener {
    /// Accept only the selected client's exact text route and protocol.
    pub fn for_client(mut self, client: TextClient) -> Self {
        self.gateway.text_client = Some(client);
        self
    }
    /// Restrict this listener to the pinned Codex text protocol in both directions.
    pub fn codex_text(self) -> Self {
        self.for_client(TextClient::Codex)
    }
    pub async fn bind(port: u16, model: &str) -> std::io::Result<Self> {
        Self::bind_scoped(port, &[model]).await
    }
    async fn bind_scoped(port: u16, models: &[&str]) -> std::io::Result<Self> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let gateway = Gateway::scoped(socket.local_addr()?.port(), models)
            .map_err(|_| std::io::ErrorKind::InvalidInput)?;
        Ok(Self { socket, gateway })
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) async fn bind_engine(port: u16, model: &str, key: &str) -> std::io::Result<Self> {
        let mut listener = Self::bind(port, model).await?;
        if listener.gateway.private_key() == Some(key) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let upstream = listener
            .gateway
            .upstream
            .get_mut(model)
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        *upstream = zeroize::Zeroizing::new(key.to_owned());
        Ok(listener)
    }
    pub async fn serve_one(
        &self,
        supported: &[&str],
        backend: impl AsyncFn(Dispatch<'_>) -> Result<Reply, Denied>,
    ) -> std::io::Result<()> {
        self.serve_one_with(supported, backend, std::convert::identity)
            .await
    }

    // The scheduler retains the filtered stream so protocol errors also
    // retire the instance, and keepalives never enter the upstream decoder.
    async fn serve_one_with(
        &self,
        supported: &[&str],
        backend: impl AsyncFn(Dispatch<'_>) -> Result<Reply, Denied>,
        delivery: impl Fn(Reply) -> Reply,
    ) -> std::io::Result<()> {
        let (socket, peer) = self.socket.accept().await?;
        if peer.ip() != Ipv4Addr::LOCALHOST {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let gateway = &self.gateway;
        // Only successful backend replies carry private output. Static errors
        // remain available to unauthenticated clients. Keep-alive is disabled.
        let protected = std::sync::atomic::AtomicBool::new(false);
        let socket = delivery::Delivery {
            socket,
            gateway,
            protected: &protected,
        };
        let service = service_fn(|request: Request<Incoming>| async {
            let result =
                match timeout(Duration::from_secs(10), decode(gateway, request, supported)).await {
                    Ok(Ok((dispatch, Some(turn)))) => backend(dispatch)
                        .await
                        .and_then(|reply| text_stream::filter(reply, turn)),
                    Ok(Ok((dispatch, None))) if gateway.text_client == Some(TextClient::Codex) => {
                        backend(dispatch).await.and_then(codex_stream::filter)
                    }
                    Ok(Ok((dispatch, None))) => backend(dispatch).await,
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err(Denied::Limit),
                };
            let result = result.map(&delivery);
            if result.is_ok() {
                protected.store(true, std::sync::atomic::Ordering::Release);
            }
            let (status, mime, body) = match result {
                Ok(Reply::Json(b)) => (StatusCode::OK, "application/json", b),
                Ok(Reply::Events(b)) => (StatusCode::OK, "text/event-stream", b),
                Err(error) => errors::response(error),
            };
            let mut response = Response::new(body);
            *response.status_mut() = status;
            let headers = response.headers_mut();
            if status == StatusCode::SERVICE_UNAVAILABLE {
                headers.insert("retry-after", hyper::header::HeaderValue::from_static("5"));
            }
            headers.insert(
                "content-type",
                hyper::header::HeaderValue::from_static(mime),
            );
            headers.insert(
                "cache-control",
                hyper::header::HeaderValue::from_static("no-store"),
            );
            headers.insert(
                "x-content-type-options",
                hyper::header::HeaderValue::from_static("nosniff"),
            );
            Ok::<_, Infallible>(response)
        });
        let mut builder = http1::Builder::new();
        builder
            .timer(hyper_util::rt::TokioTimer::new())
            .header_read_timeout(Duration::from_secs(5))
            .keep_alive(false)
            .max_buf_size(32768)
            .max_headers(64);
        let connection = timeout(
            Duration::from_secs(300),
            builder.serve_connection(TokioIo::new(socket), service),
        );
        let mut connection = std::pin::pin!(connection);
        // Recheck file-backed sessions even when a body or stream stalls.
        // Poll the same connection so cancellation drops its lease and body.
        #[cfg(unix)]
        let monitor = gateway.access.is_some();
        #[cfg(not(unix))]
        let monitor = false;
        let result = loop {
            if monitor {
                match timeout(Duration::from_millis(250), &mut connection).await {
                    Ok(result) => break result,
                    Err(_) if gateway.private_key().is_none() => return Ok(()),
                    Err(_) => continue,
                }
            }
            break (&mut connection).await;
        };
        result
            .map_err(|_| std::io::ErrorKind::TimedOut)?
            .map_err(|_| std::io::ErrorKind::InvalidData.into())
    }
}

async fn decode<'a>(
    gateway: &'a Gateway,
    request: Request<Incoming>,
    supported: &[&str],
) -> Result<(Dispatch<'a>, Option<claude_stream::Turn>), Denied> {
    let (parts, body) = request.into_parts();
    if parts.uri.authority().is_some()
        || parts.headers.contains_key("expect")
        || parts.headers.contains_key("transfer-encoding")
        || parts.headers.contains_key("trailer")
    {
        return Err(Denied::BadRequest);
    }
    let headers = parts
        .headers
        .iter()
        .map(|(k, v)| Ok((k.as_str(), v.to_str().map_err(|_| Denied::BadRequest)?)))
        .collect::<Result<Vec<_>, Denied>>()?;
    let authorized = gateway.authorize(
        parts.method.as_str(),
        parts
            .uri
            .path_and_query()
            .ok_or(Denied::BadRequest)?
            .as_str(),
        &headers,
        supported,
    )?;
    drop(headers);
    drop(parts);
    let bytes = to_bytes(Body::new(body), super::BODY_LIMIT)
        .await
        .map_err(|_| Denied::Limit)?;
    let claude = authorized.claude_text;
    let dispatch = authorized.finish(&bytes)?;
    let turn = if claude {
        Some(claude_stream::Turn::new(
            dispatch.body.as_ref().ok_or(Denied::BadRequest)?,
        )?)
    } else {
        None
    };
    Ok((dispatch, turn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[test]
    #[ignore = "requires disposable loopback sockets"]
    fn socket_policy() -> std::io::Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let mut server = Listener::bind(0, "demo").await?;
                let address = server.gateway.bind_address();
                let key = server
                    .gateway
                    .private_key()
                    .ok_or(std::io::ErrorKind::InvalidData)?
                    .to_owned();
                // No request body follows these headers. Reject before waiting
                // for bytes, even when a client claims a large request.
                for (extra,length,status) in [
                    (String::new(),4096,403),
                    (format!("X-Api-Key: {key}\r\nOrigin: null\r\n"),4096,403),
                    (format!("X-Api-Key: {key}\r\n"),4194305,413),
                ] {
                    let path="/v1/completions";
                    let input=format!("POST {path} HTTP/1.1\r\nHost: {address}\r\n{extra}Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n");
                    let client=tokio::spawn(async move {
                        let mut stream=tokio::net::TcpStream::connect(address).await?;
                        stream.write_all(input.as_bytes()).await?;
                        let mut out=String::new();
                        stream.read_to_string(&mut out).await?;
                        Ok::<_,std::io::Error>(out)
                    });
                    timeout(Duration::from_secs(2),server.serve_one(&[path],async |_| {
                        Err(Denied::Entropy)
                    })).await.map_err(|_|std::io::ErrorKind::TimedOut)??;
                    let out=client.await??;
                    assert!(out.starts_with(&format!("HTTP/1.1 {status} ")));
                    assert!(!out.contains(&key));
                }
                for (path,fields) in [
                    ("/v1/chat/completions",r#""messages":[{"role":"user","content":"hi"}],"stream":true"#),
                    ("/v1/messages",r#""messages":[{"role":"user","content":"hi"}],"max_tokens":10"#),
                    ("/v1/messages/count_tokens",r#""messages":[{"role":"user","content":"hi"}]"#),
                    ("/v1/completions",r#""prompt":"hi""#),
                    ("/v1/responses",r#""input":"hi""#),
                    ("/v1/embeddings",r#""input":"hi""#),
                ] {
                    let body=format!(r#"{{"model":"demo",{fields}}}"#);
                    let input=format!("POST {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len());
                    let client=tokio::spawn(async move {
                        let mut stream=tokio::net::TcpStream::connect(address).await?;
                        stream.write_all(input.as_bytes()).await?;
                        let mut out=String::new();
                        stream.read_to_string(&mut out).await?;
                        Ok::<_,std::io::Error>(out)
                    });
                    server.serve_one(&[path],async |call|{
                        assert_eq!(call.route,path);
                        assert_ne!(call.upstream_key,key);
                        if call.body.and_then(|v|v.get("stream")?.as_bool())==Some(true){
                            Ok(Reply::Events(Body::from("data: {}\n\ndata: [DONE]\n\n")))
                        }else{Ok(Reply::Json(Body::from("{}")))}
                    }).await?;
                    let out=client.await??;
                    assert!(out.starts_with("HTTP/1.1 200 "));
                    assert_eq!(out.contains("text/event-stream") && out.ends_with("[DONE]\n\n"),fields.contains("stream"));
                }
                for (path, extra, status) in [
                    ("/v1/models", "", 200),
                    ("/v1/models", "Origin: null\r\n", 403),
                    ("/v1/models?url=file", "", 400),
                    ("/v1/models", "Authorization: Bearer x\r\n", 400),
                    ("/v1/other", "", 501),
                    ("/v1/models", "", 403),
                ] {
                    if status == 403 && extra.is_empty() {
                        server.gateway.revoke();
                    }
                    let input = format!(
                        "GET {path} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\n{extra}\r\n"
                    );
                    let client = tokio::spawn(async move {
                        let mut stream = tokio::net::TcpStream::connect(address).await?;
                        stream.write_all(input.as_bytes()).await?;
                        let mut out = String::new();
                        stream.read_to_string(&mut out).await?;
                        Ok::<_, std::io::Error>(out)
                    });
                    server
                        .serve_one(&["/v1/models"], async |call| {
                            assert_eq!(status, 200);
                            assert_ne!(call.upstream_key, key);
                            Ok(Reply::Json(Body::from("[]")))
                        })
                        .await?;
                    let out = client.await??;
                    assert!(out.starts_with(&format!("HTTP/1.1 {status} ")));
                    assert!(!out.contains(&key) && !out.contains("access-control-allow-origin"));
                    assert_eq!(out.ends_with("[]"), status == 200);
                    if status != 200 {
                        let body = out.split_once("\r\n\r\n").ok_or(std::io::ErrorKind::InvalidData)?.1;
                        let json: serde_json::Value = serde_json::from_str(body)?;
                        let code = match status {
                            501 => "unsupported_operation",
                            403 => "access_denied",
                            _ => "invalid_request",
                        };
                        let error = json.get("error").ok_or(std::io::ErrorKind::InvalidData)?;
                        assert_eq!(error.get("code").and_then(|c| c.as_str()),Some(code));
                        assert!(error.get("message").and_then(|m| m.as_str()).is_some_and(|m|m.len()>20));
                        assert!(!body.contains(path) && !body.contains("Bearer"));
                        assert!(out.contains("cache-control: no-store"));
                    }
                }
                Ok(())
            })
    }
}

#[cfg(all(test, unix))]
pub(crate) mod client_fixture;
