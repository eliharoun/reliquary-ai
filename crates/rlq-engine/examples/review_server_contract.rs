//! Review captured responses offline without opening a listener or a vault.
#![forbid(unsafe_code)]
use std::process::ExitCode;

#[cfg(all(
    feature = "gateway-http",
    any(target_os = "linux", target_os = "macos")
))]
fn review() -> Option<ExitCode> {
    use std::io::{Read, Write};
    if std::env::args_os().len() != 1 {
        return None;
    }
    let mut raw = Vec::new();
    std::io::stdin()
        .lock()
        .take((1 << 20) + 1)
        .read_to_end(&mut raw)
        .ok()?;
    let (matched, bytes) = tokio::runtime::Builder::new_current_thread()
        .build()
        .ok()?
        .block_on(rlq_engine::supervision::review_server_contract(&raw))?;
    let mut output = std::io::stdout().lock();
    output.write_all(&bytes).ok()?;
    output.write_all(b"\n").ok()?;
    output.flush().ok()?;
    Some(if matched {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn main() -> ExitCode {
    #[cfg(all(
        feature = "gateway-http",
        any(target_os = "linux", target_os = "macos")
    ))]
    if let Some(result) = review() {
        return result;
    }
    ExitCode::from(2)
}
