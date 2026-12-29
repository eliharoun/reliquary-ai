//! Exercise the scheduled client adapter through the actual HTTP boundary.
use super::*;
use crate::gateway::http::{TextClient, client_fixture::EVENTS};
use serde_json::json;
use std::cell::{Cell, RefCell};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ROUTE: &str = "/v1/messages";
const BETA: &str = "/v1/messages?beta=true";

#[derive(Default)]
struct Backend {
    trace: RefCell<Vec<String>>,
    wrong_model: Cell<bool>,
}

impl Supervisor for Backend {
    async fn start(&self, target: &Target, _: &str) -> Result<(), Denied> {
        self.trace
            .borrow_mut()
            .push(format!("start {}", target.content));
        Ok(())
    }

    async fn stop(&self, content: &str) -> Result<(), Denied> {
        self.trace.borrow_mut().push(format!("stop {content}"));
        Ok(())
    }

    async fn dispatch(
        &self,
        target: &Target,
        call: Dispatch<'_>,
        _: Lease,
    ) -> Result<Reply, Denied> {
        self.trace
            .borrow_mut()
            .push(format!("serve {}", target.content));
        assert_eq!(call.route, ROUTE);
        assert_eq!(
            call.body,
            Some(json!({
                "model":target.content, "max_tokens":16, "stream":true, "system":"sys",
                "messages":[{"role":"user","content":"hello"}]
            }))
        );
        let model = if self.wrong_model.replace(false) {
            assert_eq!(target.content, "sample");
            "other"
        } else {
            &target.content
        };
        Ok(Reply::Events(Body::from(EVENTS.replace("sample", model))))
    }
}

async fn request(router: &Router<Backend>, path: &str, model: &str) -> io::Result<String> {
    let address = router.address();
    let key = router
        .private_key()
        .ok_or(io::ErrorKind::PermissionDenied)?;
    // A plain request must be valid under the generic gateway policy. An
    // invalid payload could hide a missing client-specific route restriction.
    let body = if path == BETA {
        json!({
            "model":model, "tools":[], "metadata":{"user_id":"private-marker"},
            "max_tokens":16, "stream":true, "system":[{"type":"text","text":"sys"}],
            "messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]
        })
    } else {
        json!({"model":model,"messages":[{"role":"user","content":"hello"}]})
    }
    .to_string();
    let wire = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let client = async {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        stream.write_all(wire.as_bytes()).await?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).await?;
        Ok::<_, io::Error>(reply)
    };
    let wrong = router.supervisor.wrong_model.get();
    let (served, reply) = timeout(
        Duration::from_secs(3),
        futures_util::future::join(router.serve_one(), client),
    )
    .await
    .map_err(|_| io::ErrorKind::TimedOut)?;
    let reply = reply?;
    assert!(!reply.contains(key) && !reply.contains("private-marker"));
    if wrong {
        // A malformed first frame aborts delivery, including when Hyper has
        // already committed the response headers.
        assert!(!reply.contains("other") && !reply.contains("event:"));
        assert!(!reply.contains("synthetic-route-ok"));
    } else {
        served?;
        if path == BETA {
            assert!(reply.starts_with("HTTP/1.1 200 "));
            assert!(reply.contains(&format!("\"model\":\"{model}\"")));
            assert!(reply.contains("synthetic-route-ok") && reply.contains("event: message_stop"));
        }
    }
    Ok(reply)
}

#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_scheduled_claude_text_retires_wrong_model() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let target = |model: &str| Target {
                content: model.into(),
                runtime: "cpu".into(),
                context: 512,
                bytes: 1,
                parallelism: 1,
                routes: vec![ROUTE.into()],
            };
            let mut wider = target("other");
            wider.routes.push("/v1/responses".into());
            let rejected = Router::bind(
                0,
                vec![target("sample"), wider],
                2,
                2,
                None,
                Backend::default(),
            )
            .await?
            .for_client(TextClient::ClaudeCode);
            assert!(matches!(rejected, Err(e) if e.kind() == io::ErrorKind::InvalidInput));
            let targets = vec![target("sample"), target("other")];
            let mut router = Router::bind(0, targets, 2, 2, None, Backend::default())
                .await?
                .for_client(TextClient::ClaudeCode)?;
            for path in [ROUTE, "/v1/responses"] {
                assert!(
                    request(&router, path, "sample")
                        .await?
                        .starts_with("HTTP/1.1 501 ")
                );
            }
            let backend = &router.supervisor;
            assert!(backend.trace.borrow().is_empty());
            request(&router, BETA, "sample").await?;
            request(&router, BETA, "other").await?;
            assert_eq!(
                *backend.trace.borrow(),
                ["start sample", "serve sample", "start other", "serve other"]
            );
            backend.trace.borrow_mut().clear();
            // Both IDs are approved and resident. A protocol failure must
            // retire only the responder, without replaying the failed turn.
            backend.wrong_model.set(true);
            request(&router, BETA, "sample").await?;
            assert_eq!(*backend.trace.borrow(), ["serve sample"]);
            request(&router, BETA, "sample").await?;
            request(&router, BETA, "other").await?;
            assert_eq!(
                *backend.trace.borrow(),
                [
                    "serve sample",
                    "stop sample",
                    "start sample",
                    "serve sample",
                    "serve other"
                ]
            );
            router.shutdown(Duration::from_secs(1)).await
        })
}
