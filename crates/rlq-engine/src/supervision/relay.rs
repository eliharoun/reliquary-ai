//! Private, sequential relay over a preconnected socket pair. The worker
//! fixes the route and owns the only backend credential. The sender transmits
//! a turn number and a normalized JSON body, never a URL, header or key.
use super::Job;
use crate::gateway::{Denied, Dispatch, TextClient, http::Reply, validate_text};
use axum::body::{Body, Bytes, to_bytes};
use futures_util::{
    StreamExt,
    future::{Either, select},
    stream,
};
use serde_json::Value;
use std::{
    io::{self, ErrorKind},
    os::unix::net::UnixStream as Socket,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::UnixStream,
    time::{Instant, timeout, timeout_at},
};

const REQUEST: usize = 4 << 20;
const RESPONSE: usize = 16 << 20;
const EVENT: usize = 1 << 20;
const TURN: Duration = Duration::from_secs(300);
const HELLO: &[u8; 8] = b"RLQRLY1\n";
const JSON: u8 = 1;
const EVENTS: u8 = 2;
const BAD_REQUEST: u8 = 3;
const FORBIDDEN: u8 = 4;
const UNSUPPORTED: u8 = 5;
const LIMIT: u8 = 6;

fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}

fn open(socket: Socket, binding: &str) -> io::Result<UnixStream> {
    if binding.len() != 64
        || !binding
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || !socket.local_addr()?.is_unnamed()
        || !socket.peer_addr()?.is_unnamed()
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    socket.set_nonblocking(true)?;
    UnixStream::from_std(socket)
}

async fn bytes(socket: &mut UnixStream, n: usize, limit: usize) -> io::Result<Vec<u8>> {
    if n == 0 || n > limit {
        return Err(invalid());
    }
    let mut data = vec![0; n];
    socket.read_exact(&mut data).await?;
    Ok(data)
}

async fn frame(out: &mut (impl AsyncWrite + Unpin), data: &[u8], limit: usize) -> io::Result<()> {
    if data.is_empty() || data.len() > limit {
        return Err(invalid());
    }
    out.write_u32(u32::try_from(data.len()).map_err(|_| invalid())?)
        .await?;
    out.write_all(data).await
}

fn streaming(body: &Value) -> bool {
    body.get("stream").and_then(Value::as_bool) == Some(true)
}

struct Link {
    socket: UnixStream,
    sequence: u64,
}
type Slot = Arc<Mutex<Option<Link>>>;

// A cancelled future or unfinished response drops its socket. Only a clean
// end of a turn (including a typed client refusal) can return it to the slot.
fn restore(slot: &Slot, link: Link) -> io::Result<()> {
    let mut guard = slot.lock().map_err(|_| invalid())?;
    if guard.is_some() {
        return Err(invalid());
    }
    *guard = Some(link);
    Ok(())
}

pub struct Channel {
    client: TextClient,
    slot: Slot,
}

impl Channel {
    pub(super) fn client(&self) -> TextClient {
        self.client
    }

    pub async fn connect(socket: Socket, binding: &str) -> io::Result<Self> {
        let mut socket = open(socket, binding)?;
        let mut magic = [0; 8];
        let mut hash = [0; 64];
        let client = timeout(TURN, async {
            socket.read_exact(&mut magic).await?;
            socket.read_exact(&mut hash).await?;
            if &magic != HELLO || hash != binding.as_bytes() {
                return Err(invalid());
            }
            match socket.read_u8().await? {
                1 => Ok(TextClient::Codex),
                2 => Ok(TextClient::ClaudeCode),
                _ => Err(invalid()),
            }
        })
        .await??;
        Ok(Self {
            client,
            slot: Arc::new(Mutex::new(Some(Link {
                socket,
                sequence: 0,
            }))),
        })
    }

    pub async fn dispatch(&self, call: Dispatch<'_>) -> Result<Reply, Denied> {
        if call.route != self.client.route() {
            return Err(Denied::Unsupported);
        }
        let body = call.body.ok_or(Denied::BadRequest)?;
        validate_text(call.route, &body)?;
        let events = streaming(&body);
        let data = serde_json::to_vec(&body).map_err(|_| Denied::BadRequest)?;
        if data.len() > REQUEST {
            return Err(Denied::Limit);
        }
        let end = Instant::now() + TURN;
        let mut link = self
            .slot
            .lock()
            .map_err(|_| Denied::Unavailable)?
            .take()
            .ok_or(Denied::Unavailable)?;
        let exchange = async {
            link.sequence = link.sequence.checked_add(1).ok_or_else(invalid)?;
            let socket = &mut link.socket;
            socket.write_u64(link.sequence).await?;
            frame(socket, &data, REQUEST).await?;
            if socket.read_u64().await? != link.sequence {
                return Err(invalid());
            }
            let result = match socket.read_u8().await? {
                EVENTS if events => return Ok(Ok(event_stream(link, self.slot.clone(), end))),
                JSON if !events => {
                    let len = socket.read_u32().await? as usize;
                    let raw = bytes(socket, len, RESPONSE).await?;
                    rlq_vault::records::parse(&raw).map_err(|_| invalid())?;
                    Ok(Reply::Json(Body::from(raw)))
                }
                BAD_REQUEST => Err(Denied::BadRequest),
                FORBIDDEN => Err(Denied::Forbidden),
                UNSUPPORTED => Err(Denied::Unsupported),
                LIMIT => Err(Denied::Limit),
                _ => return Err(invalid()),
            };
            restore(&self.slot, link)?;
            Ok(result)
        };
        timeout_at(end, exchange)
            .await
            .map_err(|_| Denied::Unavailable)?
            .map_err(|_| Denied::Unavailable)?
    }
}

fn event_stream(link: Link, slot: Slot, end: Instant) -> Reply {
    let frames = stream::try_unfold(
        (link, slot, RESPONSE),
        move |(mut link, slot, remaining)| async move {
            let frame = timeout_at(end, async {
                let len = link.socket.read_u32().await? as usize;
                if len == 0 && remaining < RESPONSE {
                    return Ok::<_, io::Error>(None);
                }
                bytes(&mut link.socket, len, remaining.min(EVENT))
                    .await
                    .map(Some)
            })
            .await??;
            let Some(data) = frame else {
                restore(&slot, link)?;
                return Ok::<_, io::Error>(None);
            };
            let left = remaining - data.len();
            Ok(Some((Bytes::from(data), (link, slot, left))))
        },
    );
    Reply::Events(Body::from_stream(frames))
}

pub(super) async fn serve(socket: Socket, binding: &str, job: Arc<Job>) -> io::Result<()> {
    let client = [TextClient::Codex, TextClient::ClaudeCode]
        .into_iter()
        .find(|client| job.scope.routes.as_slice() == [client.route()])
        .ok_or(ErrorKind::PermissionDenied)?;
    if !job.ready || !job.evidence.application_offline {
        return Err(ErrorKind::PermissionDenied.into());
    }
    job.alive().map_err(|_| ErrorKind::PermissionDenied)?;
    let key = &job
        .credential
        .as_ref()
        .ok_or(ErrorKind::PermissionDenied)?
        .key;
    serve_with(socket, binding, client, async |body| {
        job.forward(Dispatch {
            body: Some(body),
            route: client.route(),
            upstream_key: key,
        })
        .await
    })
    .await
}

#[cfg(test)]
pub(super) async fn serve_fixture(
    socket: Socket,
    binding: &str,
    client: TextClient,
    backend: impl AsyncFn(Value) -> Result<Reply, Denied>,
) -> io::Result<()> {
    serve_with(socket, binding, client, backend).await
}

async fn serve_with(
    socket: Socket,
    binding: &str,
    client: TextClient,
    backend: impl AsyncFn(Value) -> Result<Reply, Denied>,
) -> io::Result<()> {
    let mut socket = open(socket, binding)?;
    socket.write_all(HELLO).await?;
    socket.write_all(binding.as_bytes()).await?;
    socket
        .write_u8(match client {
            TextClient::Codex => 1,
            TextClient::ClaudeCode => 2,
        })
        .await?;
    let mut sequence = 0u64;
    loop {
        // The supervisor owns the idle policy. Once a request begins the
        // total deadline covers input, backend work and all backpressure.
        let initial = socket.read_u8().await?;
        sequence = sequence.checked_add(1).ok_or_else(invalid)?;
        timeout(TURN, async {
            let mut header = [0; 8];
            let (first, rest) = header.split_first_mut().ok_or_else(invalid)?;
            *first = initial;
            socket.read_exact(rest).await?;
            if u64::from_be_bytes(header) != sequence {
                return Err(invalid());
            }
            let len = socket.read_u32().await? as usize;
            let raw = bytes(&mut socket, len, REQUEST).await?;
            let body = rlq_vault::records::parse(&raw).map_err(|_| invalid())?;
            let events = streaming(&body);
            let (mut read, mut write) = socket.split();
            let respond = async {
                let result = match validate_text(client.route(), &body) {
                    Ok(()) => backend(body).await,
                    Err(denied) => Err(denied),
                };
                write.write_u64(sequence).await?;
                reply(&mut write, events, result).await
            };
            // Peer closure cancels an outstanding backend future immediately.
            // Pipelining is also forbidden until this response is complete.
            match select(std::pin::pin!(respond), std::pin::pin!(read.read_u8())).await {
                Either::Left((result, _)) => result,
                Either::Right(_) => Err(invalid()),
            }
        })
        .await??;
    }
}

async fn reply(
    out: &mut (impl AsyncWrite + Unpin),
    events: bool,
    result: Result<Reply, Denied>,
) -> io::Result<()> {
    match result {
        Ok(Reply::Json(body)) if !events => {
            let data = to_bytes(body, RESPONSE).await.map_err(|_| invalid())?;
            out.write_u8(JSON).await?;
            frame(out, &data, RESPONSE).await
        }
        Ok(Reply::Events(body)) if events => {
            out.write_u8(EVENTS).await?;
            let mut frames = body.into_data_stream();
            let mut remaining = RESPONSE;
            while let Some(next) = frames.next().await {
                let bytes = next.map_err(|_| invalid())?;
                frame(out, &bytes, remaining.min(EVENT)).await?;
                remaining -= bytes.len();
            }
            if remaining == RESPONSE {
                return Err(invalid());
            }
            out.write_u32(0).await
        }
        Err(Denied::BadRequest) => out.write_u8(BAD_REQUEST).await,
        Err(Denied::Forbidden) => out.write_u8(FORBIDDEN).await,
        Err(Denied::Unsupported) => out.write_u8(UNSUPPORTED).await,
        Err(Denied::Limit) => out.write_u8(LIMIT).await,
        // A backend failure or a reply with the wrong streaming mode
        // retires this worker. Never replay a request that may have run.
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::future::join;
    use serde_json::json;

    const BINDING: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

    fn run(future: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async { timeout(Duration::from_secs(5), future).await? })
    }

    fn call(input: &str, events: bool) -> Dispatch<'static> {
        Dispatch {
            route: TextClient::Codex.route(),
            body: Some(json!({"model":"demo","input":input,"stream":events})),
            upstream_key: "private-sentinel",
        }
    }

    #[test]
    fn serial_turns_restore_only_after_eof_or_client_refusal() -> io::Result<()> {
        run(async {
            let (a, b) = Socket::pair()?;
            let worker = serve_fixture(a, BINDING, TextClient::Codex, async |body: Value| {
                assert!(!body.to_string().contains("private-sentinel"));
                if body.get("input").and_then(Value::as_str) == Some("invalid") {
                    return Err(Denied::BadRequest);
                }
                if streaming(&body) {
                    let parts = [Ok::<_, io::Error>("data: 1\n\n"), Ok("data: 2\n\n")];
                    Ok(Reply::Events(Body::from_stream(stream::iter(parts))))
                } else {
                    Ok(Reply::Json(Body::from(r#"{"answer":1}"#)))
                }
            });
            let reader = async {
                let channel = Channel::connect(b, BINDING).await?;
                assert_eq!(channel.client(), TextClient::Codex);
                let mut wrong = call("wrong", false);
                wrong.route = TextClient::ClaudeCode.route();
                assert!(matches!(
                    channel.dispatch(wrong).await,
                    Err(Denied::Unsupported)
                ));
                assert!(matches!(
                    channel.dispatch(call("invalid", false)).await,
                    Err(Denied::BadRequest)
                ));
                let Ok(Reply::Events(body)) = channel.dispatch(call("go", true)).await else {
                    return Err(invalid());
                };
                assert!(matches!(
                    channel.dispatch(call("busy", false)).await,
                    Err(Denied::Unavailable)
                ));
                assert_eq!(
                    to_bytes(body, RESPONSE).await.map_err(|_| invalid())?,
                    "data: 1\n\ndata: 2\n\n"
                );
                let Ok(Reply::Json(body)) = channel.dispatch(call("next", false)).await else {
                    return Err(invalid());
                };
                assert_eq!(
                    to_bytes(body, RESPONSE).await.map_err(|_| invalid())?,
                    r#"{"answer":1}"#
                );
                Ok(())
            };
            let (server, client) = join(worker, reader).await;
            client?;
            assert_eq!(
                server.err().map(|e| e.kind()),
                Some(ErrorKind::UnexpectedEof)
            );
            Ok(())
        })
    }

    #[test]
    fn interrupted_events_cancel_backend_and_retire_link() -> io::Result<()> {
        run(async {
            let (a, b) = Socket::pair()?;
            let worker = serve_fixture(a, BINDING, TextClient::Codex, async |_| {
                let events =
                    stream::iter([Ok::<_, io::Error>("data: first\n\n")]).chain(stream::pending());
                Ok(Reply::Events(Body::from_stream(events)))
            });
            let reader = async {
                let channel = Channel::connect(b, BINDING).await?;
                let Ok(Reply::Events(body)) = channel.dispatch(call("one", true)).await else {
                    return Err(invalid());
                };
                let mut frames = body.into_data_stream();
                let first = frames
                    .next()
                    .await
                    .ok_or_else(invalid)?
                    .map_err(|_| invalid())?;
                assert_eq!(first, "data: first\n\n");
                drop(frames);
                assert!(matches!(
                    channel.dispatch(call("two", true)).await,
                    Err(Denied::Unavailable)
                ));
                Ok(())
            };
            let (server, client) = join(worker, reader).await;
            client?;
            assert_eq!(server.err().map(|e| e.kind()), Some(ErrorKind::InvalidData));
            Ok(())
        })
    }

    #[test]
    fn cancelling_pending_dispatch_drops_link_and_backend() -> io::Result<()> {
        run(async {
            let (a, b) = Socket::pair()?;
            let (sent, received) = tokio::sync::oneshot::channel();
            let signal = Mutex::new(Some(sent));
            let worker = serve_fixture(a, BINDING, TextClient::Codex, async |_| {
                let sender = signal
                    .lock()
                    .map_err(|_| Denied::Unavailable)?
                    .take()
                    .ok_or(Denied::Unavailable)?;
                sender.send(()).map_err(|_| Denied::Unavailable)?;
                std::future::pending().await
            });
            let reader = async {
                let channel = Channel::connect(b, BINDING).await?;
                let pending = Box::pin(channel.dispatch(call("one", false)));
                let Either::Left((Ok(()), request)) = select(received, pending).await else {
                    return Err(invalid());
                };
                drop(request);
                assert!(matches!(
                    channel.dispatch(call("two", false)).await,
                    Err(Denied::Unavailable)
                ));
                Ok(())
            };
            let (server, client) = join(worker, reader).await;
            client?;
            assert_eq!(server.err().map(|e| e.kind()), Some(ErrorKind::InvalidData));
            Ok(())
        })
    }

    #[test]
    fn event_limit_ends_stream_with_error() -> io::Result<()> {
        run(async {
            let (a, b) = Socket::pair()?;
            let worker = serve_fixture(a, BINDING, TextClient::Codex, async |_| {
                Ok(Reply::Events(Body::from(vec![b'x'; EVENT + 1])))
            });
            let reader = async {
                let channel = Channel::connect(b, BINDING).await?;
                let Ok(Reply::Events(body)) = channel.dispatch(call("one", true)).await else {
                    return Err(invalid());
                };
                assert!(to_bytes(body, RESPONSE).await.is_err());
                assert!(matches!(
                    channel.dispatch(call("two", true)).await,
                    Err(Denied::Unavailable)
                ));
                Ok(())
            };
            let (server, client) = join(worker, reader).await;
            client?;
            assert_eq!(server.err().map(|e| e.kind()), Some(ErrorKind::InvalidData));
            Ok(())
        })
    }

    #[test]
    fn rejects_wrong_binding_and_transport_faults() -> io::Result<()> {
        run(async {
            let (a, b) = Socket::pair()?;
            let worker = serve_fixture(a, BINDING, TextClient::ClaudeCode, async |_| {
                Err(Denied::Unavailable)
            });
            let wrong = "0".repeat(64);
            let (server, client) = join(worker, Channel::connect(b, &wrong)).await;
            assert!(server.is_err() && client.is_err());
            for (sequence, kind, length) in [
                (2, JSON, 1),
                (1, EVENTS, 1),
                (1, JSON, u32::MAX),
                (1, JSON, 0),
            ] {
                let (a, b) = Socket::pair()?;
                let faulty = async {
                    let mut socket = open(a, BINDING)?;
                    socket.write_all(HELLO).await?;
                    socket.write_all(BINDING.as_bytes()).await?;
                    socket.write_u8(1).await?;
                    assert_eq!(socket.read_u64().await?, 1);
                    let len = socket.read_u32().await? as usize;
                    let data = bytes(&mut socket, len, REQUEST).await?;
                    assert_eq!(
                        rlq_vault::records::parse(&data).ok(),
                        call("one", false).body
                    );
                    let mut reply = Vec::new();
                    reply.write_u64(sequence).await?;
                    reply.write_u8(kind).await?;
                    reply.write_u32(length).await?;
                    reply.write_u8(b'1').await?;
                    socket.write_all(&reply).await
                };
                let reader = async {
                    let channel = Channel::connect(b, BINDING).await?;
                    for input in ["one", "two"] {
                        assert!(matches!(
                            channel.dispatch(call(input, false)).await,
                            Err(Denied::Unavailable)
                        ));
                    }
                    Ok::<_, io::Error>(())
                };
                let (server, client) = join(faulty, reader).await;
                server?;
                client?;
            }
            Ok(())
        })
    }
}
