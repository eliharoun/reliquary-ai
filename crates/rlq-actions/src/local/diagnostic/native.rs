//! Native consent is never parsed from the gallery's command stream.
use super::*;
mod comparison;
pub(in crate::local) use comparison::{
    ask_comparison, ask_comparison_judge, ask_comparison_save, view_comparison,
};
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

fn chat_decision(bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ChatDecision {
        challenge: String,
        plan_hash: String,
        chat: bool,
    }
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|s| s.len() < 512 && !s.iter().any(u8::is_ascii_control))
        .ok_or(Fault::Invalid)?;
    let reply: ChatDecision = serde_json::from_slice(line).map_err(|_| Fault::Invalid)?;
    if !reply.chat || reply.challenge != challenge || reply.plan_hash != hash {
        return Err(Fault::Changed);
    }
    Ok(())
}

pub(in crate::local) fn ask_vault_chat(
    plan: &serde_json::Value,
    live: &dyn Fn() -> bool,
    expired: impl Fn() -> bool,
) -> Result<bool> {
    if plan.get("browser").and_then(serde_json::Value::as_bool) != Some(false)
        || plan.get("history").and_then(serde_json::Value::as_bool) != Some(false)
        || plan.get("target").and_then(serde_json::Value::as_str) != Some("macos-arm64-metal")
    {
        return Err(Fault::Restricted);
    }
    let hash = plan
        .get("approval")
        .and_then(serde_json::Value::as_str)
        .ok_or(Fault::Invalid)?;
    let challenge = DiagnosticKey::generate()
        .map_err(|_| Fault::Restricted)?
        .fingerprint();
    let labels = records::digest(include_bytes!("../../../../../locales/en/vault-chat.json"));
    let line = serde_json::to_vec(
        &serde_json::json!({"challenge":challenge,"plan":plan,"labels_sha256":labels}),
    )
    .map_err(|_| Fault::Invalid)?;
    sheet("--vault-chat-consent", line, live, expired, |bytes| {
        chat_decision(bytes, &challenge, hash)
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

// The sheet watches its stdin pipe for owner loss. Retain the writer while
// the dialog is open, but never block the owner's cancellation loop if the
// helper stops reading a large report. Killing the child closes its reader.
fn write_sheet(
    child: &mut std::process::Child,
    input: &mut std::process::ChildStdin,
    line: &[u8],
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    check()?;
    std::thread::scope(|scope| {
        let writer = std::thread::Builder::new()
            .spawn_scoped(scope, || input.write_all(line))
            .map_err(|_| Fault::Restricted)?;
        while !writer.is_finished() {
            if let Err(error) = check() {
                let _ = child.kill();
                let _ = writer.join();
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        writer
            .join()
            .map_err(|_| Fault::Restricted)?
            .map_err(|_| Fault::Restricted)?;
        check()
    })
}

fn sheet(
    argument: &str,
    mut line: Vec<u8>,
    live: &dyn Fn() -> bool,
    expired: impl Fn() -> bool,
    authorize: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<bool> {
    let program = program()?;
    let limit = if argument == "--comparison-results" {
        48 << 20
    } else {
        65535
    };
    if line.len() > limit {
        return Err(Fault::Invalid);
    }
    line.push(b'\n');
    let check = || {
        if !live() {
            return Err(Fault::Cancelled);
        }
        if expired() {
            return Err(Fault::Expired);
        }
        Ok(())
    };
    check()?;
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
        write_sheet(
            &mut child,
            input.as_mut().ok_or(Fault::Restricted)?,
            &line,
            &check,
        )?;
        drop(line);
        loop {
            check()?;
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
                check()?;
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
        Ok(self.approve_native_measured()?.map(|(receipt, _)| receipt))
    }

    pub(in crate::local) fn approve_native_measured(
        self,
    ) -> Result<Option<(DiagnosticReceipt, rlq_engine::isolation::Evidence)>> {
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
        self.approve_measured_while(&hash, true, &live).map(Some)
    }
}

#[test]
fn chat_native_response_requires_an_exact_chat_only_grant() -> Result<()> {
    let hash = "a".repeat(64);
    let nonce = "b".repeat(64);
    let line = format!(r#"{{"challenge":"{nonce}","plan_hash":"{hash}","chat":true}}"#) + "\n";
    chat_decision(line.as_bytes(), &nonce, &hash)?;
    assert!(decision(line.as_bytes(), &nonce, &hash).is_err());
    assert!(conversion_decision(line.as_bytes(), &nonce, &hash).is_err());
    for invalid in [
        line.replace(&nonce, &hash),
        line.replace(&hash, &nonce),
        line.replace("chat", "record"),
        line.replace("chat", "serve"),
        line.replace("true", "1"),
        line.replace("true", "false"),
        line.replace("true", r#"true,"chat":true"#),
        line.replace("true", r#"true,"history":false"#),
        line.replace('\n', "\r\n"),
        line.repeat(2),
        line.trim_end().to_string(),
        format!("{}{line}", " ".repeat(512)),
    ] {
        assert!(chat_decision(invalid.as_bytes(), &nonce, &hash).is_err());
    }
    Ok(())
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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ServeDecision {
    challenge: String,
    plan_hash: String,
    serve: bool,
}

fn serve_decision(bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
    let reply: ServeDecision = serving_reply(bytes)?;
    if !reply.serve || reply.challenge != challenge || reply.plan_hash != hash {
        return Err(Fault::Changed);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PairDecision {
    challenge: String,
    plan_hash: String,
    serve_pair: bool,
}

fn serving_reply<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|s| s.len() < 512 && !s.iter().any(u8::is_ascii_control))
        .ok_or(Fault::Invalid)?;
    serde_json::from_slice(line).map_err(|_| Fault::Invalid)
}

fn pair_decision(bytes: &[u8], challenge: &str, hash: &str) -> Result<()> {
    let reply: PairDecision = serving_reply(bytes)?;
    if !reply.serve_pair || reply.challenge != challenge || reply.plan_hash != hash {
        return Err(Fault::Changed);
    }
    Ok(())
}

pub(super) fn serving_line(
    plan: &serde_json::Value,
    prompt: &str,
    challenge: &str,
) -> Result<Vec<u8>> {
    let labels = records::digest(include_bytes!("../../../../../locales/en/serving.json"));
    serde_json::to_vec(&serde_json::json!({
        "challenge":challenge,"plan":plan,"labels_sha256":labels,"prompt":prompt
    }))
    .map_err(|_| Fault::Invalid)
}

impl ServingReview {
    /// Keep the prompt borrowed and immutable across the native sheet and
    /// execution. Neither the renderer nor the worker protocol supplies a decision.
    pub fn approve_native(self, prompt: &str) -> Result<Option<String>> {
        if !self.is_desktop_review()
            || self
                .plan()
                .pointer("/runtime/target")
                .and_then(|v| v.as_str())
                != Some("macos-arm64-metal")
        {
            return Err(Fault::Restricted);
        }
        validate_gallery_prompt(prompt)?;
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let stopped = crate::transfer_cancellation();
        let live = || !stopped.load(Ordering::Acquire) && owner.live();
        let challenge = DiagnosticKey::generate()
            .map_err(|_| Fault::Restricted)?
            .fingerprint();
        let line = serving_line(self.plan(), prompt, &challenge)?;
        let hash = self
            .plan()
            .get("plan_hash")
            .and_then(|v| v.as_str())
            .ok_or(Fault::Changed)?
            .to_owned();
        if !sheet(
            "--serving-consent",
            line,
            &live,
            || self.expired(),
            |bytes| serve_decision(bytes, &challenge, &hash),
        )? {
            return Ok(None);
        }
        self.run_approved(&hash, true, &live, prompt).map(Some)
    }
}

impl ServingPair {
    /// The native decision covers the same borrowed text and both reviews in order.
    pub fn approve_native(self, prompt: &str) -> Result<Option<[String; 2]>> {
        let plan = self.plan();
        if !self.is_desktop_review()
            || !plan
                .get("targets")
                .and_then(|v| v.as_array())
                .is_some_and(|targets| {
                    targets.len() == 2
                        && targets.iter().all(|target| {
                            target.pointer("/runtime/target").and_then(|v| v.as_str())
                                == Some("macos-arm64-metal")
                        })
                })
        {
            return Err(Fault::Restricted);
        }
        validate_gallery_prompt(prompt)?;
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let stopped = crate::transfer_cancellation();
        let live = || !stopped.load(Ordering::Acquire) && owner.live();
        let challenge = DiagnosticKey::generate()
            .map_err(|_| Fault::Restricted)?
            .fingerprint();
        let line = serving_line(plan, prompt, &challenge)?;
        let hash = plan
            .get("plan_hash")
            .and_then(|v| v.as_str())
            .ok_or(Fault::Changed)?
            .to_owned();
        if !sheet(
            "--serving-pair-consent",
            line,
            &live,
            || self.expired(),
            |bytes| pair_decision(bytes, &challenge, &hash),
        )? {
            return Ok(None);
        }
        self.run_approved(&hash, true, &live, prompt).map(Some)
    }
}

#[test]
fn serving_pair_approval_cannot_grant_an_individual_turn() -> Result<()> {
    let nonce = "a".repeat(64);
    let hash = "b".repeat(64);
    let good = format!(
        "{}\n",
        serde_json::json!({"challenge":nonce,"plan_hash":hash,"serve_pair":true})
    );
    pair_decision(good.as_bytes(), &nonce, &hash)?;
    assert!(serve_decision(good.as_bytes(), &nonce, &hash).is_err());
    for bad in [
        good.repeat(2),
        good.replace("serve_pair", "serve"),
        good.replace("true", r#"true,"serve":true"#),
        good.replace("true", r#"true,"serve_pair":true"#),
        good.replace("true", "1"),
        good.replace("true", "false"),
        good.replace(&nonce, &hash),
        good.replace(&hash, &nonce),
        good.replace('\n', "\r\n"),
    ] {
        assert!(pair_decision(bad.as_bytes(), &nonce, &hash).is_err());
    }
    Ok(())
}

pub fn validate_gallery_prompt(prompt: &str) -> Result<()> {
    if prompt.trim().is_empty() || prompt.len()>4096 || prompt.chars().any(|c| c.is_control() ||
        matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){
        return Err(Fault::Invalid);
    }
    Ok(())
}

#[test]
fn serving_approval_is_distinct_from_other_effects() -> Result<()> {
    let nonce = "a".repeat(64);
    let hash = "b".repeat(64);
    let good = format!(
        "{}\n",
        serde_json::json!({"challenge":nonce,"plan_hash":hash,"serve":true})
    );
    serve_decision(good.as_bytes(), &nonce, &hash)?;
    assert!(decision(good.as_bytes(), &nonce, &hash).is_err());
    assert!(conversion_decision(good.as_bytes(), &nonce, &hash).is_err());
    for bad in [
        good.repeat(2),
        good.replace("serve", "record"),
        good.replace("serve", "convert"),
        good.replace(&nonce, &hash),
        good.replace(&hash, &nonce),
        good.replace("true", "1"),
        good.replace("true", "false"),
        good.replace("true", r#"true,"serve":true"#),
        good.replace("true", r#"true,"prompt":"new""#),
        good.replace('\n', "\r\n"),
    ] {
        assert!(serve_decision(bad.as_bytes(), &nonce, &hash).is_err());
    }
    validate_gallery_prompt(&"é".repeat(2048))?;
    for bad in [
        "  ",
        "a\nb",
        "a\0b",
        "a\u{202e}b",
        "a\u{2028}b",
        &"é".repeat(2049),
    ] {
        assert!(validate_gallery_prompt(bad).is_err());
    }
    Ok(())
}
