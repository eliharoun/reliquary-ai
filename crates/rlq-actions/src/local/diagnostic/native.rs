//! Native consent is never parsed from the gallery's command stream.
use super::*;
use rlq_engine::supervision::{DiagnosticKey, GalleryOwner};
use rlq_vault::fsx::ConsentProgram;
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::atomic::Ordering,
};

fn program() -> Result<ConsentProgram> {
    let pin = option_env!("RLQ_NATIVE_CONSENT_SHA256").ok_or(Fault::Restricted)?;
    ConsentProgram::open(pin).map_err(|_| Fault::Restricted)
}

pub fn verify_consent_helper() -> Result<()> {
    program().map(drop)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    challenge: String,
    plan_hash: String,
    record: bool,
}

fn decision(bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|s| s.len() < 512 && !s.contains(&b'\n'))
        .ok_or(Fault::Invalid)?;
    let d: Decision = serde_json::from_slice(line).map_err(|_| Fault::Invalid)?;
    if !d.record || d.challenge != challenge || d.plan_hash != hash {
        return Err(Fault::Changed);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversionDecision {
    challenge: String,
    plan_hash: String,
    convert: bool,
}

fn conversion_decision(bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|s| s.len() < 512 && !s.iter().any(u8::is_ascii_control))
        .ok_or(Fault::Invalid)?;
    let reply: ConversionDecision = serde_json::from_slice(line).map_err(|_| Fault::Invalid)?;
    if !reply.convert || reply.challenge != challenge || reply.plan_hash != hash {
        return Err(Fault::Changed);
    }
    Ok(())
}

pub(in crate::local) fn ask_conversion(
    plan: &QuantizePlan,
    created_at: i64,
    machine: Option<&str>,
    live: &dyn Fn() -> bool,
    expired: impl Fn() -> bool,
) -> Result<bool> {
    let challenge = DiagnosticKey::generate()
        .map_err(|_| Fault::Restricted)?
        .fingerprint();
    let labels = records::digest(include_bytes!("../../../../../locales/en/quantize.json"));
    let line = serde_json::to_vec(&serde_json::json!({
        "challenge":challenge,"plan":plan,"created_at":created_at,
        "labels_sha256":labels,"machine":machine
    }))
    .map_err(|_| Fault::Invalid)?;
    sheet("--quantize-consent", line, live, expired, |bytes| {
        conversion_decision(bytes, &challenge, &plan.hash)
    })
}

fn ask(review: &DiagnosticReview, live: &dyn Fn() -> bool) -> Result<bool> {
    let challenge = DiagnosticKey::generate()
        .map_err(|_| Fault::Restricted)?
        .fingerprint();
    let labels = records::digest(include_bytes!("../../../../../locales/en/diagnostic.json"));
    let line = serde_json::to_vec(
        &serde_json::json!({"challenge":challenge,"plan":review.plan(),"labels_sha256":labels}),
    )
    .map_err(|_| Fault::Invalid)?;
    sheet(
        "--diagnostic-consent",
        line,
        live,
        || {
            review.consent.started.elapsed() >= Duration::from_secs(LIFETIME as u64)
                || !(review.plan().created_at..review.plan().expires_at)
                    .contains(&Timestamp::now().as_second())
        },
        |bytes| decision(bytes, &challenge, &review.plan().plan_hash),
    )
}

fn sheet(
    argument: &str,
    mut line: Vec<u8>,
    live: &dyn Fn() -> bool,
    expired: impl Fn() -> bool,
    authorize: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<bool> {
    let program = program()?;
    if line.len() > 65535 {
        return Err(Fault::Invalid);
    }
    line.push(b'\n');
    if !live() {
        return Err(Fault::Cancelled);
    }
    if expired() {
        return Err(Fault::Expired);
    }
    program.verify()?;
    let mut child = Command::new(program.path())
        .env_clear()
        .current_dir("/")
        .arg(argument)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Fault::Restricted)?;
    let mut input = child.stdin.take();
    let result = (|| {
        program.verify()?;
        input
            .as_mut()
            .ok_or(Fault::Restricted)?
            .write_all(&line)
            .map_err(|_| Fault::Restricted)?;
        loop {
            if !live() {
                return Err(Fault::Cancelled);
            }
            if expired() {
                return Err(Fault::Expired);
            }
            if let Some(status) = child.try_wait().map_err(|_| Fault::Restricted)? {
                program.verify()?;
                let mut bytes = Vec::new();
                child
                    .stdout
                    .take()
                    .ok_or(Fault::Restricted)?
                    .take(513)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Fault::Restricted)?;
                if status.code() == Some(130) && bytes.is_empty() {
                    return Ok(false);
                }
                if !status.success() {
                    return Err(Fault::Restricted);
                }
                authorize(&bytes)?;
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    })();
    drop(input);
    // The sheet has no write authority. A stuck helper may be terminated
    // here, before any credential or watcher has been allocated.
    if result.is_err() {
        let _ = child.kill();
    }
    child.wait().map_err(|_| Fault::Restricted)?;
    result
}

impl DiagnosticReview {
    pub fn approve_native(self) -> Result<Option<DiagnosticReceipt>> {
        if self.cx.caller != "desktop" || self.plan().runtime.target != "macos-arm64-metal" {
            return Err(Fault::Restricted);
        }
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let stopped = crate::transfer_cancellation();
        let live = || !stopped.load(Ordering::Acquire) && owner.live();
        if !ask(&self, &live)? {
            return Ok(None);
        }
        let hash = self.plan().plan_hash.clone();
        self.approve_while(&hash, true, &live).map(Some)
    }
}

#[test]
fn conversion_native_response_requires_its_own_challenge_hash_and_effect() -> Result<()> {
    let challenge = "a".repeat(64);
    let hash = "b".repeat(64);
    let approve = |line: &[u8]| conversion_decision(line, &challenge, &hash);
    let good = format!(r#"{{"challenge":"{challenge}","plan_hash":"{hash}","convert":true}}"#);
    let line = format!("{good}\n");
    approve(line.as_bytes())?;
    assert!(decision(line.as_bytes(), &challenge, &hash).is_err());
    for bad in [
        good,
        line.repeat(2),
        format!("{line} "),
        line.replace('\n', "\r\n"),
        line.replace("convert", "record"),
        line.replace("true", "false"),
        line.replace("true", r#""true""#),
        line.replace("true", "1"),
        line.replace("true", r#"true,"convert":true"#),
        line.replace("true", r#"true,"folder":"/private""#),
        line.replace(&hash, &challenge),
        line.replace(&challenge, &hash),
        line.replace(&challenge, &challenge.to_uppercase()),
        format!("{}{line}", " ".repeat(512)),
    ] {
        assert!(approve(bad.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn diagnostic_native_response_is_bound_and_single_use_framed() -> Result<()> {
    let hash = "a".repeat(64);
    let nonce = "b".repeat(64);
    let data = serde_json::json!({"plan_hash":hash,"challenge":nonce,"record":true});
    let line = |v: &serde_json::Value| format!("{v}\n").into_bytes();
    let good = line(&data);
    decision(&good, &nonce, &hash)?;
    assert!(decision(&good, &hash, &nonce).is_err());
    assert!(decision(&[good.as_slice(), &good].concat(), &nonce, &hash).is_err());
    for invalid in [
        serde_json::json!(false),
        serde_json::json!("true"),
        serde_json::Value::Null,
    ] {
        let data = serde_json::json!({"plan_hash":hash,"challenge":nonce,"record":invalid});
        assert!(decision(&line(&data), &nonce, &hash).is_err());
    }
    let data = serde_json::json!({"plan_hash":hash,"challenge":nonce,"record":true,"approve":true});
    assert!(decision(&line(&data), &nonce, &hash).is_err());
    Ok(())
}

#[test]
fn diagnostic_gallery_pipe_loss() -> std::result::Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "RLQ_GALLERY_OWNER_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        let owner = GalleryOwner::capture()?;
        assert!(owner.live());
        std::io::stderr().write_all(&[42])?;
        let start = Instant::now();
        while owner.live() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        return Ok(());
    }
    for extra in [true, false] {
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "local::diagnostic::native::diagnostic_gallery_pipe_loss",
                "--nocapture",
            ])
            .env_clear()
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut writer = child.stdin.take().ok_or("missing writer")?;
        let mut byte = [0];
        child
            .stderr
            .take()
            .ok_or("missing reader")?
            .read_exact(&mut byte)?;
        assert_eq!(byte, [42]);
        if extra {
            writer.write_all(&[1])?
        } else {
            drop(writer)
        }
        assert!(child.wait()?.success());
    }
    Ok(())
}
