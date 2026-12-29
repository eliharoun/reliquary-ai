//! A single turn using compiled routing and publisher pins.
use super::probe;
use crate::gateway::TextClient;
use rlq_vault::fsx::ClientWorkspace;
use std::{io, path::Path, process::Command};
const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

pub struct ClientTurn<'a> {
    pub model: &'a str,
    pub port: u16,
    pub context: u32,
    pub prompt: &'a str,
}
impl TextClient {
    pub fn ask_local(
        self,
        source: &Path,
        turn: ClientTurn<'_>,
        secret: &str,
        live: &dyn Fn() -> bool,
    ) -> io::Result<String> {
        if !live()
            || secret.len() != 64
            || !secret
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            || turn.prompt.trim().is_empty()
            || turn.prompt.len() > 65536
            || turn
                .prompt
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let route = self
            .routing(turn.model, turn.port, turn.context.into())
            .ok_or(DENY)?;
        let pin = self.apple_image();
        let source = source.canonicalize()?;
        if source.metadata()?.len() != pin.bytes {
            return Err(DENY.into());
        }
        let workspace = ClientWorkspace::stage(&source, pin.sha256).map_err(|e| e.0)?;
        let attempt = (|| {
            let stable = || workspace.verify().map_err(|e| io::Error::from(e.0));
            let work = workspace.work();
            let mut command = Command::new("/usr/bin/sandbox-exec");
            command
                .env_clear()
                .current_dir(work)
                .env("HOME", work)
                .env("TMPDIR", work)
                .env("PATH", "/usr/bin:/bin")
                .env("LANG", "en_US.UTF-8")
                .env("USER", "local")
                .arg("-D")
                .arg(format!("BIN={}", workspace.binary().to_str().ok_or(DENY)?))
                .arg("-D")
                .arg(format!("WORK={}", work.to_str().ok_or(DENY)?))
                .arg("-p")
                .arg(include_str!("client.sb").replace("PORT_NUMBER", &turn.port.to_string()))
                .arg(workspace.binary());
            match self {
                Self::Codex => {
                    command.env("CODEX_HOME", work).args([
                        "exec",
                        "--skip-git-repo-check",
                        "--ephemeral",
                        "--ignore-user-config",
                        "--sandbox",
                        "read-only",
                    ]);
                }
                Self::ClaudeCode => {
                    command
                        .env("CLAUDE_CONFIG_DIR", work)
                        .env("CLAUDE_CODE_TMPDIR", work)
                        .args(["--print", "--no-session-persistence"]);
                }
            }
            for arg in route
                .get("arguments")
                .and_then(|v| v.as_array())
                .ok_or(DENY)?
            {
                command.arg(arg.as_str().ok_or(DENY)?);
            }
            if self == Self::Codex {
                command.arg("-");
            }
            for (k, v) in route
                .get("child_environment")
                .and_then(|v| v.as_object())
                .ok_or(DENY)?
            {
                command.env(k, v.as_str().ok_or(DENY)?);
            }
            command.env(
                route
                    .get("credential_variable")
                    .and_then(|v| v.as_str())
                    .ok_or(DENY)?,
                secret,
            );
            probe::bounded_descriptors()?;
            stable()?;
            crate::client_process::run(command, turn.prompt, secret, &|| live() && stable().is_ok())
        })();
        workspace.finish().map_err(|e| e.0)?;
        attempt
    }
}

/// Qualify the complete signed bytes before accepting new pins. The
/// operating system trust service is never requested by the offline launcher.
#[test]
#[ignore = "installed Apple silicon clients and macOS Developer ID trust services"]
fn qualify_client_images() -> io::Result<()> {
    use std::process::Stdio;
    for (client, source) in [
        (
            TextClient::Codex,
            std::path::PathBuf::from("/opt/homebrew/bin/codex"),
        ),
        (
            TextClient::ClaudeCode,
            std::env::home_dir().ok_or(DENY)?.join(".local/bin/claude"),
        ),
    ] {
        let pin = client.apple_image();
        let image = ClientWorkspace::stage(&source.canonicalize()?, pin.sha256).map_err(|e| e.0)?;
        assert_eq!(image.binary().metadata()?.len(), pin.bytes);
        for rule in [
            None,
            Some(format!(
                "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{}\" and identifier \"{}\"",
                pin.team, pin.identifier
            )),
        ] {
            image.verify().map_err(|e| e.0)?;
            let mut cmd = Command::new("/usr/bin/codesign");
            cmd.env_clear().current_dir("/").stdin(Stdio::null()).args([
                "--verify",
                "--strict",
                "--all-architectures",
            ]);
            if let Some(rule) = rule {
                cmd.arg(format!("-R={rule}"));
            }
            assert!(cmd.arg(image.binary()).status()?.success());
            image.verify().map_err(|e| e.0)?;
        }
        image.finish().map_err(|e| e.0)?;
    }
    Ok(())
}
