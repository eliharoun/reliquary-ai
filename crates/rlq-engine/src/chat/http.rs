//! Private, single-session browser transport. Only the fixed asset map and
//! authenticated session routes are reachable. The browser never sees an API key.
use super::{HEADERS, ResponseBudget, Session};
use crate::gateway::{Denied, Dispatch, Gateway};
use axum::body::{Body, to_bytes};
use futures_util::{Stream, StreamExt};
use hyper::{
    Request, Response, StatusCode,
    body::Incoming,
    header::{HeaderName, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::Value;
use std::{
    convert::Infallible,
    future::ready,
    io,
    net::Ipv4Addr,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, time::timeout};

mod history;
mod local;
pub use history::Save;
use history::{History, Recording};
pub use local::{run_local, run_local_owned};
type Assets = fn(&str) -> Option<(&'static str, String)>;
pub struct Browser {
    listener: TcpListener,
    session: Mutex<Session>,
    gateway: Gateway,
    assets: Assets,
    history: Option<History>,
}
enum Action {
    Response(Response<Body>),
    Prompt(Prompt),
    Save(Vec<[String; 2]>),
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Prompt {
    prompt: String,
    #[serde(default)]
    turns: Vec<[String; 2]>,
}
impl Prompt {
    fn parse(json: Value) -> Result<Self, Denied> {
        let p: Self = serde_json::from_value(json).map_err(|_| Denied::BadRequest)?;
        let valid = |s: &str| super::valid_chat_text(s) && s.encode_utf16().count() <= 16384;
        if !valid(&p.prompt)
            || p.turns.len() >= 16
            || p.turns
                .iter()
                .any(|[q, a]| !valid(q) || !super::valid_chat_text(a))
        {
            return Err(Denied::BadRequest);
        }
        if serde_json::to_vec(&p.turns)
            .map_err(|_| Denied::BadRequest)?
            .len()
            > 524288
        {
            return Err(Denied::Limit);
        }
        Ok(p)
    }
}
fn reply(status: StatusCode, mime: &'static str, body: Body) -> Response<Body> {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert("content-type", HeaderValue::from_static(mime));
    for (name, value) in HEADERS {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    response
}
const TEXT: &str = "text/plain; charset=utf-8";
fn deny(error: Denied) -> Response<Body> {
    let code = match error {
        Denied::Forbidden => StatusCode::FORBIDDEN,
        Denied::Limit => StatusCode::PAYLOAD_TOO_LARGE,
        Denied::BadRequest => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    reply(code, TEXT, Body::empty())
}
fn answers(
    events: impl Stream<Item = Result<Value, Denied>> + Send + 'static,
    mut recording: Option<Recording>,
) -> Body {
    let mut budget = ResponseBudget::default();
    let mut failed = false;
    let chunks = events
        .map(Some)
        .chain(futures_util::stream::once(ready(None)))
        .map(move |event| {
            let result = (|| {
                if failed {
                    return Err(Denied::BadRequest);
                }
                if let Some(row) = event {
                    let text = budget.consume(&row?)?;
                    if let Some(r) = &mut recording {
                        r.append(&text)
                    }
                    return Ok(text);
                }
                budget.finish()?;
                if let Some(r) = recording.take() {
                    r.finish()?
                }
                Ok(String::new())
            })();
            failed = result.is_err();
            result.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
        })
        .filter_map(|item| {
            ready(match item {
                Ok(s) if s.is_empty() => None,
                other => Some(other),
            })
        });
    Body::from_stream(chunks)
}

impl Browser {
    pub async fn bind(model: &str, assets: Assets) -> io::Result<Self> {
        Self::bind_with_history(model, assets, None).await
    }
    pub async fn bind_with_history(
        model: &str,
        assets: Assets,
        save: Option<Save>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let session = Session::new(port, Instant::now()).map_err(|_| io::ErrorKind::Other)?;
        let gateway = Gateway::new(port, model).map_err(|_| io::ErrorKind::InvalidInput)?;
        Ok(Self {
            listener,
            session: Mutex::new(session),
            gateway,
            assets,
            history: save.map(History::new),
        })
    }
    pub fn private_link(&self) -> Option<String> {
        self.session.lock().ok()?.private_link()
    }
    pub fn close(&mut self) {
        self.gateway.revoke();
        self.history = None;
        if let Ok(s) = self.session.get_mut() {
            s.close();
        }
    }
    async fn decode(&self, req: Request<Incoming>) -> Result<Action, Denied> {
        let (parts, body) = req.into_parts();
        let h = &parts.headers;
        let one = |name: &str| -> Result<Option<&str>, Denied> {
            let mut values = h.get_all(name).iter();
            let v = values
                .next()
                .map(|s| s.to_str().map_err(|_| Denied::BadRequest))
                .transpose()?;
            if values.next().is_some() {
                return Err(Denied::BadRequest);
            }
            Ok(v)
        };
        let host = self.gateway.bind_address().to_string();
        if one("host")? != Some(host.as_str())
            || parts.uri.authority().is_some()
            || parts.uri.query().is_some()
            || [
                "authorization",
                "x-api-key",
                "expect",
                "upgrade",
                "transfer-encoding",
                "trailer",
                "content-encoding",
            ]
            .iter()
            .any(|k| h.contains_key(*k))
        {
            return Err(Denied::Forbidden);
        }
        let size = one("content-length")?
            .unwrap_or("0")
            .parse::<usize>()
            .map_err(|_| Denied::BadRequest)?;
        let path = parts.uri.path();
        if parts.method == "GET" && size == 0 && matches!(path, "/" | "/chat.css" | "/chat.js") {
            let (mime, data) = (self.assets)(path).ok_or(Denied::BadRequest)?;
            return Ok(Action::Response(reply(
                StatusCode::OK,
                mime,
                Body::from(data),
            )));
        }
        if parts.method != "POST"
            || !matches!(
                path,
                "/chat/session" | "/chat/reply" | "/chat/save" | "/chat/close"
            )
            || one("content-type")? != Some("application/json")
            || size == 0
        {
            return Err(Denied::BadRequest);
        }
        let origin = one("origin")?.ok_or(Denied::Forbidden)?;
        if origin != format!("http://{host}") {
            return Err(Denied::Forbidden);
        }
        let login = path == "/chat/session";
        if !login {
            let cookies = one("cookie")?.ok_or(Denied::Forbidden)?;
            let page = one("x-rlq-page")?.ok_or(Denied::Forbidden)?;
            if !self
                .session
                .lock()
                .map_err(|_| Denied::Forbidden)?
                .allows(origin, cookies, page)
            {
                return Err(Denied::Forbidden);
            }
        }
        let saving = path == "/chat/save";
        if saving && self.history.is_none() {
            return Err(Denied::Forbidden);
        }
        let limit = if login || path == "/chat/close" {
            256
        } else if saving {
            2 << 20
        } else {
            524_288 + 100_000
        };
        if size > limit {
            return Err(Denied::Limit);
        }
        let bytes = to_bytes(Body::new(body), limit)
            .await
            .map_err(|_| Denied::Limit)?;
        if bytes.len() != size {
            return Err(Denied::BadRequest);
        }
        let json = rlq_vault::records::parse(&bytes).map_err(|_| Denied::BadRequest)?;
        if path == "/chat/close" {
            if json != serde_json::json!({}) {
                return Err(Denied::BadRequest);
            }
            let mut session = self.session.lock().map_err(|_| Denied::Forbidden)?;
            session.close();
            let mut response = reply(StatusCode::NO_CONTENT, TEXT, Body::empty());
            response.headers_mut().insert(
                "set-cookie",
                HeaderValue::from_str(&format!(
                    "{}=; HttpOnly; SameSite=Strict; Path=/chat; Max-Age=0",
                    session.cookie_name
                ))
                .map_err(|_| Denied::Forbidden)?,
            );
            return Ok(Action::Response(response));
        }
        if saving {
            let mut obj = json;
            let turns = obj
                .as_object_mut()
                .filter(|map| map.len() == 1)
                .and_then(|map| map.remove("turns"))
                .ok_or(Denied::BadRequest)?;
            return Ok(Action::Save(
                serde_json::from_value(turns).map_err(|_| Denied::BadRequest)?,
            ));
        }
        if !login {
            return Ok(Action::Prompt(Prompt::parse(json)?));
        }
        let object = json
            .as_object()
            .filter(|o| o.len() == 1)
            .ok_or(Denied::BadRequest)?;
        let token = object
            .get("ticket")
            .and_then(Value::as_str)
            .ok_or(Denied::BadRequest)?;
        let mut session = self.session.lock().map_err(|_| Denied::Forbidden)?;
        let cookie = session.exchange(origin, token, Instant::now())?;
        let mut page =
            HeaderValue::from_str(session.page.as_ref().ok_or(Denied::Forbidden)?.as_str())
                .map_err(|_| Denied::Forbidden)?;
        page.set_sensitive(true);
        let mut response = reply(StatusCode::NO_CONTENT, TEXT, Body::empty());
        let mut header = HeaderValue::from_str(&cookie).map_err(|_| Denied::Forbidden)?;
        header.set_sensitive(true);
        response.headers_mut().insert("set-cookie", header);
        response.headers_mut().insert("x-rlq-page", page);
        if self.history.is_some() {
            response
                .headers_mut()
                .insert("x-rlq-history", HeaderValue::from_static("review"));
        }
        Ok(Action::Response(response))
    }
    pub async fn serve_one<S>(
        &mut self,
        backend: impl AsyncFn(Dispatch<'_>) -> Result<S, Denied>,
    ) -> io::Result<()>
    where
        S: Stream<Item = Result<Value, Denied>> + Send + 'static,
    {
        let (socket, peer) = self.listener.accept().await?;
        if peer.ip() != Ipv4Addr::LOCALHOST {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let this = &*self;
        let service = service_fn(|req| async {
            let response = match timeout(Duration::from_secs(10), this.decode(req)).await {
                Ok(Ok(Action::Response(response))) => response,
                Ok(Ok(Action::Save(turns))) => match &this.history {
                    Some(history) => match history.submit(turns).await {
                        Ok(()) => reply(StatusCode::NO_CONTENT, TEXT, Body::empty()),
                        Err(e) => deny(e),
                    },
                    None => deny(Denied::Forbidden),
                },
                Ok(Ok(Action::Prompt(prompt))) => {
                    let prepared = this
                        .gateway
                        .chat_request(&prompt.prompt, &prompt.turns)
                        .and_then(|call| {
                            let recording = this
                                .history
                                .as_ref()
                                .map(|history| history.begin(prompt))
                                .transpose()?;
                            Ok((call, recording))
                        });
                    match prepared {
                        Ok((call, recording)) => match backend(call).await {
                            Ok(stream) => reply(StatusCode::OK, TEXT, answers(stream, recording)),
                            Err(e) => deny(e),
                        },
                        Err(e) => deny(e),
                    }
                }
                Ok(Err(error)) => deny(error),
                Err(_) => deny(Denied::Limit),
            };
            Ok::<_, Infallible>(response)
        });
        let mut builder = http1::Builder::new();
        builder
            .timer(TokioTimer::new())
            .header_read_timeout(Duration::from_secs(5))
            .keep_alive(false)
            .max_buf_size(32768)
            .max_headers(64);
        timeout(
            Duration::from_secs(300),
            builder.serve_connection(TokioIo::new(socket), service),
        )
        .await
        .map_err(|_| io::ErrorKind::TimedOut)?
        .map_err(|_| io::ErrorKind::InvalidData.into())
    }
}
#[cfg(test)]
mod tests;
