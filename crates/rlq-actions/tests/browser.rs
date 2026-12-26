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
    let mut server = rlq_actions::browser_chat("demo").await?;
    let link = server.private_link().ok_or(io::ErrorKind::InvalidData)?;
    let mut cmd = Command::new("node");
    cmd.env_clear();
    for name in ["HOME", "PATH", "NODE_PATH", "TMPDIR", "RLQ_TEST_CHROME"] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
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
                assert_eq!(
                    call.body
                        .as_ref()
                        .and_then(|v| v.pointer("/messages/0/content"))
                        .and_then(|v| v.as_str()),
                    Some("sample")
                );
                Ok(futures_util::stream::iter([
                    Ok(serde_json::json!({"choices":[{"delta":{"reasoning_content":"hidden"}}]})),
                    Ok(serde_json::json!({"choices":[{"delta":{"content":"<img src=x>hello"}}]})),
                ]))
            }),
        )
        .await;
    }
}
