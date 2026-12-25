use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Codex,
    ClaudeCode,
}
impl Client {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "codex" => Ok(Self::Codex),
            "claude-code" => Ok(Self::ClaudeCode),
            _ => Err(Fault::Invalid),
        }
    }
    pub fn registration(self, inventory: bool) -> Value {
        let (program, version, mut args) = match self {
            Client::Codex => (
                "codex",
                Some("0.138.0"),
                vec!["mcp", "add", "reliquary", "--"],
            ),
            Client::ClaudeCode => (
                "claude",
                None,
                vec![
                    "mcp",
                    "add",
                    "--scope",
                    "user",
                    "--transport",
                    "stdio",
                    "reliquary",
                    "--",
                ],
            ),
        };
        args.extend(["<program>", "mcp", "--vault", "<vault>", "--level", "look"]);
        if inventory {
            args.push("--allow-inventory")
        }
        json!({"adapter_version":1,"client":program,"tested_version":version,"arguments":args,"client_scope":"user","inventory":inventory,"installed":false,"execution":false})
    }
}
#[test]
fn mcp_installer_review() {
    for c in [Client::Codex, Client::ClaudeCode] {
        assert!(
            !c.registration(false)
                .to_string()
                .contains("--allow-inventory")
        );
        assert!(
            c.registration(true)
                .to_string()
                .contains("--allow-inventory")
        );
    }
    assert!(Client::parse("/bin/sh").is_err());
}
