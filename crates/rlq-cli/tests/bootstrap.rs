#![forbid(unsafe_code)]
use std::process::Command;

#[test]
fn f36_help_fits_on_every_platform() {
    for key in ["help", "help-windows", "kit", "kit-windows"] {
        let Some(help) = rlq_actions::translate(key) else {
            panic!("Missing {key}");
        };
        assert!(help.contains("Reliquary AI"));
        if key == "help" {
            assert!(help.contains("approvals --estimate PLAN_ID"));
        } else if key.starts_with("kit") {
            assert!(help.contains("rlq-recover estimate EVIDENCE_FOLDER --identity-sha256 HASH"));
            assert!(help.contains("--allocation-unit BYTES"));
        }
        for (index, line) in help.lines().enumerate() {
            assert!(
                line.len() <= 80,
                "{key} line {} is {} bytes",
                index + 1,
                line.len()
            );
        }
    }
}

#[test]
fn f36_r09_r11_r12_aliases_are_private_and_identical() -> std::io::Result<()> {
    for (args, code) in [
        (vec![], 0),
        (vec!["--version"], 0),
        (vec!["--help"], 0),
        (vec!["secret-sentinel"], 2),
    ] {
        let mut previous = None;
        for bin in [env!("CARGO_BIN_EXE_reliquary"), env!("CARGO_BIN_EXE_rlq")] {
            let output = Command::new(bin)
                .args(&args)
                .env("HF_TOKEN", "secret-sentinel")
                .output()?;
            assert_eq!(output.status.code(), Some(code));
            let bytes = [output.stdout, output.stderr].concat();
            let message = String::from_utf8_lossy(&bytes);
            assert!(message.contains("Reliquary AI"));
            assert!(!message.contains("secret-sentinel"));
            assert!(message.lines().all(|line| line.len() <= 80));
            if let Some(old) = previous {
                assert_eq!(old, bytes);
            }
            previous = Some(bytes);
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn f36_plain_plan_and_details() -> std::io::Result<()> {
    let dir = std::env::temp_dir()
        .canonicalize()?
        .join(format!("rlq-plain-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    for details in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rlq"));
        cmd.env_clear()
            .env("NO_COLOR", "1")
            .env("RELIQUARY_HOME", dir.join("private"))
            .arg("--vault")
            .arg(dir.join("test"))
            .args(["vault", "create", "--plain", "--dry-run"]);
        if details {
            cmd.arg("--details");
        }
        let output = cmd.output()?;
        let s = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success());
        assert!(
            s.contains("Create a vault")
                && s.contains("Destination")
                && s.contains("Estimated free space")
        );
        assert!(!s.contains('\x1b'));
        assert_eq!(s.contains("plan_hash"), details);
        assert!(std::fs::read_dir(&dir)?.next().is_none());
    }
    std::fs::remove_dir_all(dir)
}
