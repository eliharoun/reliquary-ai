//! Opt-in disposable Chrome/Playwright test. The fragment travels on stdin.
#![cfg(feature = "https")]
use std::{
    io::{self, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires Playwright, Chrome, and disposable loopback sockets"]
fn private_chat_browser() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(exercise())
}

async fn exercise() -> io::Result<()> {
    #[cfg(unix)]
    {
        use rlq_actions::{Approval, Context, Input};
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(uuid::Uuid::now_v7().to_string());
        std::fs::create_dir(&root)?;
        let home = root.join("private");
        let cx = Context::new(home.clone(), root.join("vault"), true)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        for input in [
            Input::Create {
                name: "demo".into(),
            },
            Input::ChatHistory {
                enabled: Some(true),
            },
        ] {
            let plan = cx
                .plan(input.clone())
                .map_err(|_| io::ErrorKind::InvalidData)?;
            cx.apply(&input, &plan, Approval::script(&plan), |_| {})
                .map_err(|_| io::ErrorKind::InvalidData)?;
        }
        let history = home.join("chat-history");
        for enabled in [false, true] {
            let server = cx
                .browser_session("demo", !enabled, move |plan| {
                    assert!(enabled && plan.input == Input::SaveChat);
                    assert!(!serde_json::json!(plan).to_string().contains("<img"));
                    Ok(Approval::script(plan))
                })
                .await
                .map_err(|_| io::ErrorKind::InvalidData)?;
            trial(server, enabled).await?;
            assert_eq!(history.exists(), enabled);
        }
        let saved = std::fs::read_dir(history)?.collect::<io::Result<Vec<_>>>()?;
        assert_eq!(saved.len(), 1);
        let bytes = std::fs::read(saved.first().ok_or(io::ErrorKind::NotFound)?.path())?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes)?,
            serde_json::json!({"version":1,"turns":[["sample","\u{feff}<img src=x>hello"],["second","\u{feff}<img src=x>hello"]]})
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    #[cfg(not(unix))]
    trial(rlq_actions::browser_chat("demo").await?, false).await
}

async fn trial(mut server: rlq_engine::chat::http::Browser, enabled: bool) -> io::Result<()> {
    let link = server.private_link().ok_or(io::ErrorKind::InvalidData)?;
    let mut cmd = Command::new("node");
    cmd.env_clear();
    for name in ["HOME", "PATH", "NODE_PATH", "TMPDIR", "RLQ_TEST_CHROME"] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    if enabled {
        cmd.env("RLQ_TEST_HISTORY", "1");
    }
    let mut child = cmd
        .arg("../../tests/browser.cjs")
        .stdin(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or(io::ErrorKind::BrokenPipe)?
        .write_all(link.as_bytes())?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            server.close();
            assert!(status.success());
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(40) {
            child.kill()?;
            child.wait()?;
            return Err(io::ErrorKind::TimedOut.into());
        }
        let _ = tokio::time::timeout(
            Duration::from_secs(4),
            server.serve_one(async |call| {
                assert_eq!(call.route, "/v1/chat/completions");
                let messages = call
                    .body
                    .as_ref()
                    .and_then(|v| v.get("messages"))
                    .and_then(|v| v.as_array())
                    .ok_or(rlq_engine::gateway::Denied::BadRequest)?;
                match messages
                    .last()
                    .and_then(|v| v.get("content"))
                    .and_then(|v| v.as_str())
                {
                    Some("sample" | "reset") => assert_eq!(messages.len(), 1),
                    Some("second") => assert_eq!(
                        *messages,
                        serde_json::json!([
                            {"role":"user","content":"sample"},
                            {"role":"assistant","content":"\u{feff}<img src=x>hello"},
                            {"role":"user","content":"second"}
                        ])
                        .as_array()
                        .ok_or(rlq_engine::gateway::Denied::BadRequest)?
                        .clone()
                    ),
                    _ => return Err(rlq_engine::gateway::Denied::BadRequest),
                }
                Ok(futures_util::stream::iter([
                    Ok(serde_json::json!({"choices":[{"delta":{"reasoning_content":"hidden"}}]})),
                    Ok(serde_json::json!({"choices":[{"delta":{"content":"\u{feff}<img src=x>hello"}}]})),
                    Ok(serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
                ]))
            }),
        )
        .await;
    }
}
