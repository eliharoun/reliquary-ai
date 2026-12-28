use super::*;

pub(super) fn serve(socket: &UnixListener, key: &str) -> Test {
    for trial in 0..3 {
        let (mut stream, _) = socket.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") && head.len() < 4096 {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.extend(byte);
        }
        let head = String::from_utf8(head)?;
        assert!(head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(
            head.lines()
                .any(|s| s == format!("authorization: Bearer {key}"))
        );
        let n: usize = head
            .lines()
            .find_map(|s| s.strip_prefix("content-length: "))
            .ok_or("missing length")?
            .parse()?;
        assert!(n < 1024);
        let mut request = vec![0; n];
        stream.read_exact(&mut request)?;
        let body = rlq_vault::records::parse(&request).map_err(|_| "invalid body")?;
        if trial == 2 {
            use crate::supervision::comparison::tests::{frames, wire};
            assert_eq!(
                body,
                serde_json::json!({"model":"demo","stream":true,"temperature":0.25,"seed":42,
                "max_tokens":8,"logprobs":true,"stream_options":{"include_usage":true},
                "messages":[{"role":"user","content":"fixture prompt"}]})
            );
            let raw = wire(&frames());
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                raw.len()
            )?;
            for part in raw.as_bytes().chunks(77) {
                stream.write_all(part)?;
            }
            continue;
        }
        assert_eq!(
            body,
            serde_json::json!({"model":"demo","stream":false,"temperature":0,"max_tokens":64,"logprobs":true,
           "messages":[{"role":"user","content":"Double each number from 1 through 10 in order. Reply only with the ten results separated by spaces."}]})
        );
        let mut reply = crate::supervision::generation::tests::fixture();
        if trial == 0 {
            crate::supervision::generation::tests::set(
                &mut reply,
                "/choices/0/message",
                "reasoning_content",
                serde_json::json!("hidden"),
            );
        }
        let raw = reply.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{raw}",
            raw.len()
        )?;
    }
    Ok(())
}
