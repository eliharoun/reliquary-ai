use super::*;
use crate::gateway::{Denied, Dispatch, http::Reply};
use axum::body::to_bytes;
use std::{io::Read, os::unix::net::UnixListener, sync::Arc};

pub(super) fn serve(socket: UnixListener, key: &str) -> Test {
    for mode in [
        "plain",
        "echo",
        "malformed",
        "redirect",
        "events",
        "echo-stream",
        "early-eof",
        "cancel",
    ] {
        let (mut stream, _) = socket.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.extend(byte);
        }
        let head = String::from_utf8(head)?;
        assert!(head.starts_with("POST /v1/completions HTTP/1.1\r\n"));
        assert!(
            head.lines()
                .any(|line| line == format!("authorization: Bearer {key}"))
        );
        assert!(!head.contains("x-api-key"));
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .ok_or("length")?
            .parse()?;
        assert!(length < 1024);
        let mut body = vec![0; length];
        stream.read_exact(&mut body)?;
        assert!(!body.windows(key.len()).any(|w| w == key.as_bytes()));
        let data = rlq_vault::records::parse(&body).map_err(|_| "request")?;
        assert!(data.get("prompt").and_then(|p| p.as_str()) == Some(mode));
        let status = if mode == "redirect" {
            "302 Found"
        } else {
            "200 OK"
        };
        let event = matches!(mode, "events" | "echo-stream" | "early-eof" | "cancel");
        let mime = if event {
            "text/event-stream"
        } else {
            "application/json"
        };
        let body = match mode {
            "plain" => r#"{"text":"ok"}"#.to_owned(),
            "echo" => serde_json::json!({"text":key}).to_string(),
            "malformed" => r#"{"text":1,"text":2}"#.to_owned(),
            "events" => "data: {\"text\":\"ok\"}\r\n\r\ndata: [DONE]\n\n".into(),
            "echo-stream" => format!("data: {{\"text\":\"{key}\"}}\n\n"),
            "early-eof" | "cancel" => "data: {\"text\":\"one\"}\n\n".into(),
            _ => "{}".into(),
        };
        let n = body.len() + if mode == "cancel" { 4096 } else { 0 };
        stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").as_bytes())?;
        if mode == "redirect" {
            assert_eq!(stream.read(&mut [0; 1])?, 0);
            continue;
        }
        let (a, b) = body.split_at(body.len() / 2);
        stream.write_all(a.as_bytes())?;
        std::thread::sleep(Duration::from_millis(8));
        stream.write_all(b.as_bytes())?;
        if mode == "cancel" {
            assert_eq!(stream.read(&mut [0; 1])?, 0);
            Directory::absolute(&env::current_dir()?)?.put_new("disconnected", b"ok")?;
        }
    }
    Ok(())
}
pub(super) async fn exercise(job: Job) -> Test {
    use futures_util::StreamExt;
    let job = Arc::new(job);
    let key = &job.credential.as_ref().ok_or("credential")?.key;
    let call = |mode: &str| Dispatch {
        route: "/v1/completions",
        upstream_key: key.as_str(),
        body: Some(
            serde_json::json!({"model":"demo","prompt":mode,"stream":matches!(mode,"events"|"echo-stream"|"early-eof"|"cancel")}),
        ),
    };
    for invalid in [
        Dispatch {
            route: "/health",
            ..call("bad")
        },
        Dispatch {
            upstream_key: "wrong",
            ..call("bad")
        },
        Dispatch {
            body: Some(serde_json::json!({"model":"other","prompt":"bad"})),
            ..call("bad")
        },
    ] {
        assert!(job.forward(invalid).await.is_err())
    }
    let Ok(Reply::Json(body)) = job.forward(call("plain")).await else {
        return Err("plain".into());
    };
    assert_eq!(to_bytes(body, 100).await?, r#"{"text":"ok"}"#);
    for mode in ["echo", "malformed", "redirect"] {
        assert!(matches!(
            job.forward(call(mode)).await,
            Err(Denied::Unavailable)
        ));
    }
    let Ok(Reply::Events(body)) = job.forward(call("events")).await else {
        return Err("events".into());
    };
    assert_eq!(
        to_bytes(body, 1024).await?,
        "data: {\"text\":\"ok\"}\r\n\r\ndata: [DONE]\n\n"
    );
    for mode in ["echo-stream", "early-eof"] {
        let Ok(Reply::Events(body)) = job.forward(call(mode)).await else {
            return Err("echo".into());
        };
        assert!(to_bytes(body, 1024).await.is_err());
    }
    let Ok(Reply::Events(body)) = job.forward(call("cancel")).await else {
        return Err("cancel".into());
    };
    let mut stream = body.into_data_stream();
    assert!(stream.next().await.is_some_and(|v| v.is_ok()));
    drop(stream);
    until(|| Path::new("private/disconnected").exists())?;
    Arc::try_unwrap(job).map_err(|_| "active")?.stop()?;
    Ok(())
}
