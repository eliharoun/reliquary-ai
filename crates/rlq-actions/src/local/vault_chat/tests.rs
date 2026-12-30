use super::*;

fn fixture() -> Request {
    Request {
        parent: 1,
        home: "/home".into(),
        vault: "/vault".into(),
        caller: "cli".into(),
        key: "test public key".into(),
        pin: Selection {
            vault_id: Uuid::now_v7().to_string(),
            model_id: Uuid::now_v7().to_string(),
            content: "c".repeat(64),
            inputs_sha256: "a".repeat(64),
            context: 1024,
            version: "v1.2.3".into(),
            manifest: "d".repeat(64),
            target: "linux-x64-cpu".into(),
            signer: "e".repeat(64),
            workspace_bytes: 1024,
            host_signer: "host".into(),
            policy: "policy".into(),
            baseline: "state".into(),
            scope: "scope".into(),
        },
        id: Uuid::now_v7().to_string(),
        issued: 100,
        history: false,
        browser: false,
    }
}
#[test]
fn chat_approval_binds_session_and_hides_paths() -> Result<()> {
    let r = fixture();
    let hash = r.proof()?;
    let view = r.view()?;
    assert_eq!(view.get("approval"), Some(&json!(hash)));
    for value in [
        "/home",
        "/vault",
        "test public key",
        "policy",
        "scope",
        "host",
    ] {
        assert!(!view.to_string().contains(value));
    }
    for field in [
        "/parent",
        "/caller",
        "/home",
        "/vault",
        "/id",
        "/issued",
        "/history",
        "/browser",
        "/key",
        "/pin/manifest",
        "/pin/inputs_sha256",
        "/pin/context",
        "/pin/model_id",
        "/pin/content",
        "/pin/vault_id",
        "/pin/scope",
        "/pin/host_signer",
        "/pin/baseline",
        "/pin/policy",
    ] {
        let mut raw = json!(r);
        let slot = raw.pointer_mut(field).ok_or(Fault::Invalid)?;
        *slot = match field {
            "/parent" | "/issued" | "/pin/context" => json!(17),
            "/history" | "/browser" => json!(true),
            "/caller" => json!("desktop"),
            "/id" => json!(Uuid::now_v7().to_string()),
            _ => json!("changed"),
        };
        let other: Request = serde_json::from_value(raw).map_err(|_| Fault::Invalid)?;
        assert_ne!(hash, other.proof()?);
    }
    let mut raw = json!(r);
    raw.as_object_mut()
        .ok_or(Fault::Invalid)?
        .insert("prompt".into(), json!("never"));
    assert!(serde_json::from_value::<Request>(raw).is_err());
    Ok(())
}
#[test]
fn stale_chat_and_unauthorised_sessions_fail_before_contact() -> Result<()> {
    let mut r = fixture();
    let start = Duration::ZERO;
    r.fresh(start, 100)?;
    r.fresh(start, 1899)?;
    assert_eq!(r.fresh(start, 99), Err(Fault::Expired));
    assert_eq!(r.fresh(start, 1900), Err(Fault::Expired));
    assert_eq!(r.fresh(APPROVAL, 100), Err(Fault::Expired));
    r.caller = "desktop".into();
    r.history = true;
    assert_eq!(r.proof(), Err(Fault::Invalid));
    r.history = false;
    r.browser = true;
    assert_eq!(r.proof(), Err(Fault::Invalid));
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(Uuid::now_v7().to_string());
    r.home = root.join("home");
    r.vault = root.join("vault");
    for cx in [
        Context::new(r.home.clone(), r.vault.clone(), false)?,
        Context::desktop(r.home, r.vault)?,
    ] {
        assert_eq!(
            cx.vault_chat(
                &r.pin.model_id,
                1024,
                &r.pin.version,
                &r.key,
                |_| panic!("unexpected approval"),
                None,
                None
            ),
            Err(Fault::Restricted)
        );
    }
    Ok(())
}

// The disposable peer waits for a second prompt and an explicit close.
// The stalled peer exits only when the consumer closes the private socket.
#[test]
fn chat_stream_holds_the_worker_until_verified_eof()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{Read, Write},
        os::fd::OwnedFd,
        process::{Command, Stdio},
    };
    const MODE: &str = "RLQ_CHAT_STREAM_CHILD";
    if let Ok(mode) = std::env::var(MODE) {
        let mut socket = UnixStream::from(std::io::stderr().as_fd().try_clone_to_owned()?);
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.write_all(&[b'a'; 64])?;
        for index in 0..=2u64 {
            let mut header = [0u8; 12];
            socket.read_exact(&mut header)?;
            let (turn, len) = header.split_at(8);
            assert_eq!(turn, index.to_be_bytes());
            let n = u32::from_be_bytes(len.try_into()?) as usize;
            if index == 2 {
                assert_eq!(n, 0);
                std::process::exit(0);
            }
            assert!((1..4096).contains(&n));
            let mut bytes = vec![0; n];
            socket.read_exact(&mut bytes)?;
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes)?.get("model"),
                Some(&json!("demo"))
            );
            socket.write_all(&index.to_be_bytes())?;
            socket.write_all(&2u32.to_be_bytes())?;
            socket.write_all(b"ok")?;
            if mode == "inline" {
                for part in ["private</th", "ink>answer"] {
                    socket.write_all(&index.to_be_bytes())?;
                    socket.write_all(&u32::try_from(part.len())?.to_be_bytes())?;
                    socket.write_all(part.as_bytes())?;
                }
            }
            if matches!(mode.as_str(), "stall" | "revoke") {
                assert_eq!(socket.read(&mut [0u8])?, 0);
                std::process::exit(0);
            }
            socket.write_all(&index.to_be_bytes())?;
            socket.write_all(&0u32.to_be_bytes())?;
        }
        return Err("missing shutdown".into());
    }
    let exercise = |mode: &str| -> Result<()> {
        let (a, b) = UnixStream::pair().map_err(|_| Fault::Storage)?;
        let child = Command::new(std::env::current_exe().map_err(|_| Fault::Storage)?)
            .env_clear()
            .env(MODE, mode)
            .args([
                "--exact",
                "local::vault_chat::tests::chat_stream_holds_the_worker_until_verified_eof",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(OwnedFd::from(b)))
            .spawn()
            .map_err(|_| Fault::Storage)?;
        let mut worker = relay::Handle::chat_fixture(child);
        let wire = Wire::new(a)?;
        wire.ready(&"a".repeat(64), &mut || worker.live())?;
        let trusted = std::cell::Cell::new(true);
        let session = Conversation::new("demo".into(), wire, worker, || trusted.get());
        let body =
            || json!({"model":"demo","stream":true,"messages":[{"role":"user","content":"hello"}]});
        for _ in 0..2 {
            let disconnected = std::rc::Rc::new(std::cell::Cell::new(false));
            let closed = disconnected.clone();
            let deadline = (mode == "stall").then(|| Instant::now() + Duration::from_millis(250));
            let mut events = session.begin(
                body(),
                Box::new(move || closed.get() || deadline.is_some_and(|end| Instant::now() >= end)),
            )?;
            assert!(session.begin(body(), Box::new(|| false)).is_err());
            if mode == "revoke" {
                trusted.set(false);
            }
            if matches!(mode, "inline" | "stall" | "revoke") {
                let start = Instant::now();
                assert_eq!(events.next(), Some(Err(Denied::Unavailable)));
                // The stalled peer holds the socket for five seconds. A
                // protocol failure on its later EOF cannot count as cancellation.
                assert!(start.elapsed() < Duration::from_secs(3));
                trusted.set(true);
                assert!(session.begin(body(), Box::new(|| false)).is_err());
                return Ok(());
            }
            let first = events
                .next()
                .ok_or(Fault::Invalid)?
                .map_err(|_| Fault::Invalid)?;
            assert_eq!(
                first.pointer("/choices/0/delta/content"),
                Some(&json!("ok"))
            );
            if mode != "success" {
                if mode == "disconnect" {
                    disconnected.set(true);
                    assert_eq!(events.next(), Some(Err(Denied::Unavailable)));
                }
                drop(events);
                assert!(session.begin(body(), Box::new(|| false)).is_err());
                return Ok(());
            }
            let last = events
                .next()
                .ok_or(Fault::Invalid)?
                .map_err(|_| Fault::Invalid)?;
            assert_eq!(
                last.pointer("/choices/0/finish_reason"),
                Some(&json!("stop"))
            );
            assert!(session.begin(body(), Box::new(|| false)).is_err());
            assert!(events.next().is_none());
        }
        session.finish()
    };
    for mode in ["inline", "stall", "revoke", "success", "drop", "disconnect"] {
        exercise(mode).map_err(|e| format!("{mode} {e:?}"))?;
    }
    Ok(())
}
