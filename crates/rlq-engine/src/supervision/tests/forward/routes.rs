//! Synthetic wire fixtures for every additional route on the supervised listener.
use super::*;
use std::net::SocketAddrV4;

const MESSAGES: &str = "/v1/messages";
const RESPONSES: &str = "/v1/responses";
const CASES: &[(&str, &str, bool)] = &[
    ("/v1/embeddings", "{}", true),
    ("/v1/messages/count_tokens", "{}", true),
    ("/v1/chat/completions", "data: {}\n\ndata: [DONE]\n\n", true),
    (
        MESSAGES,
        "event: error\ndata: {\"type\":\"error\"}\n\n",
        true,
    ),
    (RESPONSES, "data: {\"type\":\"response.failed\"}\n\n", true),
    (
        RESPONSES,
        "data: {\"type\":\"response.incomplete\"}\n\n",
        true,
    ),
    (
        MESSAGES,
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        true,
    ),
    (
        RESPONSES,
        "event: response.completed\ndata: {\"type\":\"response.completed\"}\n\n",
        true,
    ),
    (
        MESSAGES,
        "event: message_delta\ndata: {\"type\":\"message_delta\"}\n\n",
        false,
    ),
    (
        RESPONSES,
        "data: {\"type\":\"response.output_text.delta\"}\n\n",
        false,
    ),
];
fn payload(route: &str) -> serde_json::Value {
    use serde_json::json;
    match route {
        "/v1/embeddings" => json!({"model":"demo","input":"sample"}),
        RESPONSES => json!({"model":"demo","input":"sample","stream":true}),
        _ => {
            let mut data = json!({"model":"demo","messages":[{"role":"user","content":"sample"}]});
            if let Some(object) = data.as_object_mut() {
                if route != "/v1/messages/count_tokens" {
                    object.insert("stream".into(), json!(true));
                }
                if route == MESSAGES {
                    object.insert("max_tokens".into(), json!(8));
                }
            }
            data
        }
    }
}
pub(super) fn upstream(socket: &UnixListener, key: &str) -> Test {
    for &(route, reply, _) in CASES {
        let (mut stream, _) = socket.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.extend(byte);
        }
        let head = String::from_utf8(head)?;
        assert!(head.starts_with(&format!("POST {route} HTTP/1.1\r\n")));
        assert!(
            head.lines()
                .any(|line| line == format!("authorization: Bearer {key}"))
        );
        assert!(!head.contains("x-api-key") && !head.contains("sentinel"));
        let len: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .ok_or("length")?
            .parse()?;
        assert!(len < 1024);
        let mut bytes = vec![0; len];
        stream.read_exact(&mut bytes)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes)?,
            payload(route)
        );
        let mime = if reply == "{}" {
            "application/json"
        } else {
            "text/event-stream"
        };
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )?;
    }
    Ok(())
}
pub(super) async fn client(address: SocketAddrV4, key: &str, engine: &str) -> Test {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for &(route, expected, complete) in CASES {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        let body = payload(route).to_string();
        let request = format!(
            "POST {route} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nX-Test: sentinel\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).await?;
        assert!(!reply.contains(key) && !reply.contains(engine));
        if !complete {
            assert!(!reply.ends_with("0\r\n\r\n"), "{route}");
            continue;
        }
        assert!(reply.starts_with("HTTP/1.1 200 "), "{route}");
        let (_, mut wire) = reply.split_once("\r\n\r\n").ok_or("headers")?;
        if expected == "{}" {
            assert_eq!(wire, expected);
            continue;
        }
        let mut events = String::new();
        while wire != "0\r\n\r\n" {
            let (len, data) = wire.split_once("\r\n").ok_or("chunk")?;
            let len = usize::from_str_radix(len, 16)?;
            events.push_str(data.get(..len).ok_or("length")?);
            wire = data
                .get(len..)
                .and_then(|s| s.strip_prefix("\r\n"))
                .ok_or("chunk end")?;
        }
        assert_eq!(events, expected);
    }
    Ok(())
}
