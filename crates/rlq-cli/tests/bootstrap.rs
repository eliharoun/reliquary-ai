#![forbid(unsafe_code)]
use std::process::Command;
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
            assert!(message.contains("Reliquary-ai"));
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
