use super::*;
use std::io;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn exchange(server: &mut Browser, addr: SocketAddr, request: String) -> io::Result<String> {
    let client = tokio::spawn(async move {
        let mut socket = tokio::net::TcpStream::connect(addr).await?;
        socket.write_all(request.as_bytes()).await?;
        let mut output = String::new();
        socket.read_to_string(&mut output).await?;
        Ok::<_, io::Error>(output)
    });
    server.serve_one(async |call|{
        assert_eq!(call.route,"/v1/chat/completions");
        let data=call.body.ok_or(Denied::BadRequest)?;
        assert_eq!(data,serde_json::json!({"model":"demo","stream":true,"messages":[{"role":"user","content":"test"}]}));
        Ok(futures_util::stream::iter([
            Ok(serde_json::json!({"choices":[{"delta":{"reasoning_content":"secret-reasoning"}}]})),
            Ok(serde_json::json!({"choices":[{"delta":{"content":"<b>hello</b>"}}]})),
            Ok(serde_json::json!({"choices":[{"delta":{"content":"\u{1b}end"}}]})),
            Ok(serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        ]))
    }).await?;
    client.await?
}
#[test]
#[ignore = "requires disposable loopback sockets"]
fn browser_socket_policy() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            exercise(false).await?;
            exercise(true).await
        })
}

async fn exercise(enabled: bool) -> io::Result<()> {
    let mut server = Browser::bind("demo", |p| {
        if p == "/" {
            Some(("text/html; charset=utf-8", "page".into()))
        } else {
            None
        }
    })
    .await?;
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    if enabled {
        let calls = count.clone();
        server.history = Some(History::new(Box::new(move |turns| {
            assert_eq!(turns, &[["test", "<b>hello</b>�end"]]);
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })));
    }
    let addr = server.listener.local_addr()?;
    let link = server.private_link().ok_or(io::ErrorKind::InvalidData)?;
    let ticket = link.split_once('#').ok_or(io::ErrorKind::InvalidData)?.1;
    let origin = format!("http://{addr}");
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    let page = exchange(&mut server, addr, get("/")).await?;
    assert!(page.ends_with("page") && !page.contains(ticket));
    for header in [
        "content-security-policy: default-src 'self'",
        "cache-control: no-store",
        "referrer-policy: no-referrer",
        "x-content-type-options: nosniff",
    ] {
        assert!(page.contains(header));
    }
    let post = |path: &str, from: &str, body: &str, cookie: &str| {
        format!(
            "POST /chat/{path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: {from}\r\n{cookie}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    let payload = format!(r#"{{"ticket":"{ticket}"}}"#);
    let login = post("session", &origin, &payload, "");
    for invalid in [
        get("/?token=bad"),
        get("/chat/reply"),
        get("/").replace(&addr.to_string(), "localhost:1"),
        post("session", "null", &payload, ""),
        post("reply", &origin, r#"{"prompt":"test"}"#, ""),
    ] {
        let rejected = exchange(&mut server, addr, invalid).await?;
        assert!(rejected.starts_with("HTTP/1.1 4") && !rejected.contains(ticket));
    }
    let session = exchange(&mut server, addr, login.clone()).await?;
    assert!(session.starts_with("HTTP/1.1 204 ") && !session.contains(ticket));
    let value = session
        .lines()
        .find_map(|s| s.strip_prefix("set-cookie: "))
        .ok_or(io::ErrorKind::InvalidData)?;
    let cookie = format!(
        "Cookie: {}\r\n",
        value
            .strip_suffix("; HttpOnly; SameSite=Strict; Path=/chat")
            .ok_or(io::ErrorKind::InvalidData)?
    );
    let cookie_only = post("reply", &origin, r#"{"prompt":"test"}"#, &cookie);
    assert!(
        exchange(&mut server, addr, cookie_only)
            .await?
            .starts_with("HTTP/1.1 403 ")
    );
    let page = session
        .lines()
        .find_map(|s| s.strip_prefix("x-rlq-page: "))
        .ok_or(io::ErrorKind::InvalidData)?;
    assert_eq!(page.len(), 64);
    assert!(!cookie.contains(page) && !value.contains(ticket));
    assert!(value.starts_with(&format!("rlq-{}=", addr.port())));
    let pair = value.split(';').next().ok_or(io::ErrorKind::InvalidData)?;
    let cookie = format!("Cookie: rlq-0=other; {pair}; another=test\r\nX-Rlq-Page: {page}\r\n");
    let save = r#"{"turns":[["test","<b>hello</b>�end"]]}"#;
    assert_eq!(session.contains("x-rlq-history: review"), enabled);
    let prompt = r#"{"prompt":"test"}"#;
    for invalid in [
        login,
        post("reply", &origin, prompt, &cookie.replace(page, ticket)),
        post(
            "reply",
            &origin,
            prompt,
            &cookie.replace(pair, &format!("{pair}; {pair}")),
        ),
        post(
            "reply",
            &origin,
            prompt,
            &format!("{cookie}X-Rlq-Page: {page}\r\n"),
        ),
        post("reply", &origin, prompt, &format!("X-Rlq-Page: {page}\r\n")),
        post("save", &origin, save, &cookie),
        post("close", "null", "{}", &cookie),
        post("close", &origin, "{}", ""),
        post("close", &origin, r#"{"other":true}"#, &cookie),
        post("reply", "null", prompt, &cookie),
        post("reply", &origin, prompt, &cookie.repeat(2)),
        post(
            "reply",
            &origin,
            r#"{"prompt":"test","model":"other"}"#,
            &cookie,
        ),
        post(
            "reply",
            &origin,
            r#"{"prompt":"a","prompt":"test"}"#,
            &cookie,
        ),
    ] {
        assert!(
            exchange(&mut server, addr, invalid)
                .await?
                .starts_with("HTTP/1.1 4")
        );
    }
    let reply = post("reply", &origin, prompt, &cookie);
    let response = exchange(&mut server, addr, reply.clone()).await?;
    assert!(
        response.starts_with("HTTP/1.1 200 ") && response.contains("text/plain; charset=utf-8")
    );
    assert!(response.contains("<b>hello</b>") && response.contains("�end"));
    assert!(!response.contains(page));
    assert!(!response.contains("secret-reasoning") && !response.contains(ticket));
    for invalid in [
        post("save", "null", save, &cookie),
        post("save", &origin, save, ""),
        post("save", &origin, &save.replace("test", "changed"), &cookie),
        post("save", &origin, &save.replace("hello", "fake"), &cookie),
        post("save", &origin, r#"{"turns":[],"path":"x"}"#, &cookie),
    ] {
        assert!(
            exchange(&mut server, addr, invalid)
                .await?
                .starts_with("HTTP/1.1 4")
        );
    }
    let request = post("save", &origin, save, &cookie);
    for allow in [enabled, false] {
        let res = exchange(&mut server, addr, request.clone()).await?;
        assert!(res.starts_with(if allow {
            "HTTP/1.1 204"
        } else {
            "HTTP/1.1 403"
        }));
    }
    assert_eq!(
        count.load(std::sync::atomic::Ordering::Relaxed),
        usize::from(enabled)
    );
    let closed = exchange(&mut server, addr, post("close", &origin, "{}", &cookie)).await?;
    assert!(closed.starts_with("HTTP/1.1 204") && closed.contains("Max-Age=0"));
    assert!(
        exchange(&mut server, addr, reply.clone())
            .await?
            .starts_with("HTTP/1.1 403")
    );
    server.close();
    assert!(
        exchange(&mut server, addr, reply)
            .await?
            .starts_with("HTTP/1.1 403 ")
    );
    Ok(())
}

#[test]
fn bounded_answers_drop_the_producer() -> io::Result<()> {
    use std::sync::Arc;
    let handle = Arc::new(());
    let held = handle.clone();
    let events = futures_util::stream::repeat_with(move || {
        let _live = &held;
        Ok(serde_json::json!({"choices":[{"delta":{"content":"a".repeat(65536)}}]}))
    });
    let body = answers(events, None);
    assert_eq!(Arc::strong_count(&handle), 2);
    drop(body);
    assert_eq!(Arc::strong_count(&handle), 1);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    for (n, len) in [(1, 65537), (17, 65536)] {
        let events = futures_util::stream::iter((0..n).map(move |_| {
            Ok(serde_json::json!({"choices":[{"delta":{"content":"a".repeat(len)}}]}))
        }));
        assert!(
            runtime
                .block_on(to_bytes(answers(events, None), 2 << 20))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn bounded_turns_do_not_accept_client_roles() {
    use serde_json::json;
    for bad in ["a\u{200e}", "a\u{061c}", "a\u{2029}", "a\u{2067}", "a\0"] {
        assert!(Prompt::parse(json!({"prompt":bad})).is_err());
        for turns in [[["q", bad]], [[bad, "a"]]] {
            assert!(Prompt::parse(json!({"prompt":"next","turns":turns})).is_err());
        }
    }
    assert!(Prompt::parse(json!({"prompt":"שלום\n\tمرحبا"})).is_ok());
    for turns in [
        json!([{"role":"system","content":"no"}]),
        json!([["user", "assistant", "extra"]]),
        json!([["user", " "]]),
        json!(vec![["q", "a"]; 16]),
        json!([["q", "a".repeat(524288)]]),
    ] {
        assert!(Prompt::parse(json!({"prompt":"next","turns":turns})).is_err());
    }
    assert!(Prompt::parse(json!({"prompt":"next","turns":[["q","a"]]})).is_ok());
}

#[test]
fn browser_requires_clean_end_and_visible_answer() -> io::Result<()> {
    use serde_json::json;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let part = json!({"choices":[{"delta":{"content":"part"}}]});
    let end = json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
    let read = |rows: Vec<Value>| {
        runtime.block_on(to_bytes(
            answers(futures_util::stream::iter(rows.into_iter().map(Ok)), None),
            2 << 20,
        ))
    };
    for rows in [
        vec![part.clone()],
        vec![end.clone()],
        vec![part.clone(), end.clone(), part.clone()],
        vec![
            json!({"choices":[{"delta":{"content":"x","tool_calls":[{}]},"finish_reason":"stop"}]}),
        ],
        vec![json!({"choices":[{"delta":{"content":"x"},"finish_reason":"length"}]})],
        vec![json!({"choices":[{"delta":{"content":"x","role":"user"},"finish_reason":"stop"}]})],
    ] {
        assert!(read(rows).is_err())
    }
    assert_eq!(
        read(vec![part, end])
            .map_err(|_| io::ErrorKind::InvalidData)?
            .as_ref(),
        b"part"
    );
    Ok(())
}
