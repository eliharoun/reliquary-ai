//! A synthetic supervised peer on the private socket. No model runs, and
//! this job lacks the release evidence required for real private turns.
use super::*;
use crate::{
    gateway::Denied,
    supervision::comparison::tests::{frames, wire},
};
use serde_json::{Value, json};
use std::{cell::Cell, io::Read, os::unix::net::UnixListener};

#[test]
#[ignore = "requires disposable private sockets and child processes"]
fn socket_policy_vault_chat() -> Test {
    run_cases(&[
        ("vault_chat", "vault_chat"),
        ("vault_reject", "vault_reject"),
    ])
}

fn body(turn: usize) -> Value {
    let mut messages = vec![json!({"role":"user","content":"first"})];
    for prompt in ["next", "cancel"].into_iter().take(turn) {
        messages.push(json!({"role":"assistant","content":"hello world"}));
        messages.push(json!({"role":"user","content":prompt}));
    }
    json!({"model":"demo","stream":true,"messages":messages})
}

pub(super) fn serve(socket: UnixListener, key: &str) -> Test {
    let events = frames();
    let response = wire(&events);
    let prefix = wire(events.get(..2).ok_or("no visible token")?);
    let first = prefix.strip_suffix("data: [DONE]\n\n").ok_or("bad frame")?;
    let rest = response.strip_prefix(first).ok_or("bad prefix")?;
    for turn in 0..3 {
        let (mut peer, _) = socket.accept()?;
        // Outlast check_health's three-second deadline so an EOF from the
        // fixture cannot be mistaken for successful cancellation.
        peer.set_read_timeout(Some(Duration::from_secs(6)))?;
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") && header.len() < 4096 {
            let mut byte = [0];
            peer.read_exact(&mut byte)?;
            header.extend(byte);
        }
        let header = String::from_utf8(header)?;
        assert!(header.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(
            header
                .lines()
                .any(|line| line == format!("authorization: Bearer {key}"))
        );
        assert!(!header.contains("x-api-key"));
        let length: usize = header
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .ok_or("missing length")?
            .parse()?;
        assert!(length < 4096);
        let mut request = vec![0; length];
        peer.read_exact(&mut request)?;
        assert!(
            !request
                .windows(key.len())
                .any(|bytes| bytes == key.as_bytes())
        );
        let received = rlq_vault::records::parse(&request).map_err(|_| "bad request")?;
        let mut expected = body(turn);
        let fields = expected.as_object_mut().ok_or("not an object")?;
        fields.insert("max_tokens".into(), json!(512));
        fields.insert("logprobs".into(), json!(true));
        fields.insert("stream_options".into(), json!({"include_usage":true}));
        assert!(received == expected);
        write!(
            peer,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response.len()
        )?;
        peer.write_all(first.as_bytes())?;
        if turn == 0 {
            // Sending the rest before this marker would let a buffered response
            // pass as a stream on a fast machine.
            until(|| Path::new("received").exists())?;
        }
        if turn == 2 {
            // No further bytes. Cancellation must interrupt the stalled turn.
            let _ = peer.read(&mut [0]);
            return Ok(());
        }
        for part in rest.as_bytes().chunks(37) {
            peer.write_all(part)?;
        }
    }
    Ok(())
}

pub(super) async fn exercise(mut job: Job, mode: &str) -> Test {
    assert!(job.scope.recording.is_none());
    job.scope.private_turns = true;
    job.scope.routes = vec!["/v1/chat/completions".to_owned()];
    if mode == "vault_reject" {
        assert!(VaultChat::new(job, &"a".repeat(64)).is_err());
        return Ok(());
    }
    assert_eq!(mode, "vault_chat");
    let mut chat = VaultChat::fixture(job);
    assert_eq!(chat.model(), Some("demo"));
    chat.tick()?;
    let work = Directory::absolute(&env::current_dir()?.join("private"))?;
    for turn in 0..2 {
        let mut answer = String::new();
        chat.turn(body(turn), &|| false, &mut |text| {
            answer.push_str(text);
            if turn == 0 && answer == "hello" {
                work.put_new("received", b"ok")
                    .map_err(|_| Denied::Unavailable)?;
            }
            Ok(())
        })
        .await
        .map_err(|_| "private chat turn failed")?;
        assert_eq!(answer, "hello world");
    }

    let cancel = Cell::new(false);
    let mut answer = String::new();
    let interrupted = chat
        .turn(body(2), &|| cancel.get(), &mut |text| {
            answer.push_str(text);
            cancel.set(true);
            Ok(())
        })
        .await;
    assert!(interrupted.is_err());
    assert_eq!(answer, "hello");
    assert_eq!(chat.model(), None);
    assert!(chat.tick().is_err());
    assert!(
        chat.turn(body(0), &|| false, &mut |_| panic!("retired"))
            .await
            .is_err()
    );
    chat.stop()?;
    chat.stop()?;
    assert!(!Path::new("private/engine.sock").try_exists()?);
    Ok(())
}
