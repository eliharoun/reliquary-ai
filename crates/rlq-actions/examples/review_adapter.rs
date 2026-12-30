//! Offline maintainer evidence only. No arguments, paths or executable inputs.
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::process::ExitCode;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Captures {
    help: String,
    devices: String,
}

fn review() -> Option<ExitCode> {
    if std::env::args_os().len() != 1 {
        return None;
    }
    const LIMIT: u64 = 1 << 20;
    let mut raw = Vec::new();
    std::io::stdin()
        .lock()
        .take(LIMIT + 1)
        .read_to_end(&mut raw)
        .ok()?;
    // Serde also accepts positional arrays for a named struct.
    if raw.len() as u64 > LIMIT || !raw.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let captures: Captures = serde_json::from_slice(&raw).ok()?;
    let help = captures.help.as_bytes();
    let devices = captures.devices.as_bytes();
    let missing = rlq_engine::release::adapter::missing_switches(help).ok()?;
    // Only the server listing format. Do not accept generic GPU CSV here.
    let header = devices.strip_prefix(b"Available devices:")?;
    let rows = header
        .strip_prefix(b"\r\n")
        .or_else(|| header.strip_prefix(b"\n"))?;
    let count = if rows.is_empty() {
        0
    } else {
        rlq_fit::inventory(devices).ok()?.len()
    };
    let report = serde_json::json!({
        "missing":missing,
        "help_sha256":rlq_vault::records::digest(help),
        "devices_sha256":rlq_vault::records::digest(devices),
        "device_count":count,
        "verified":false,
    });
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &report).ok()?;
    out.write_all(b"\n").ok()?;
    out.flush().ok()?;
    Some(if missing.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn main() -> ExitCode {
    review().unwrap_or(ExitCode::from(2))
}
