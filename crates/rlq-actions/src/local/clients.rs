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

impl Client {
    /// The returned preview contains no credential. The caller cannot select a
    /// URL or an executable. Usable context remains subject to live qualification.
    pub fn routing(self, slug: &str, port: u16, context: u64) -> Result<Value> {
        if port == 0
            || context == 0
            || slug.is_empty()
            || !slug.starts_with(|c: char| c.is_ascii_alphanumeric())
            || rlq_vault::paths::slug(slug) != slug
        {
            return Err(Fault::Invalid);
        }
        let origin = format!("http://127.0.0.1:{port}");
        let (program, args, env, key) = match self {
            Self::Codex => {
                let mut args = vec!["-m".to_owned(), slug.to_owned()];
                for setting in [
                    "model_provider=\"reliquary\"".to_owned(),
                    "model_providers.reliquary.name=\"Reliquary-ai\"".to_owned(),
                    format!("model_providers.reliquary.base_url=\"{origin}/v1/\""),
                    "model_providers.reliquary.wire_api=\"responses\"".into(),
                    "model_providers.reliquary.env_key=\"RELIQUARY_API_KEY\"".into(),
                ] {
                    args.extend(["-c".into(), setting]);
                }
                ("codex", args, json!({}), "RELIQUARY_API_KEY")
            }
            Self::ClaudeCode => (
                "claude",
                vec![],
                json!({
                    "ANTHROPIC_BASE_URL":origin,"ANTHROPIC_API_KEY":"",
                    "ANTHROPIC_DEFAULT_OPUS_MODEL":slug,"ANTHROPIC_DEFAULT_SONNET_MODEL":slug,
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL":slug,"CLAUDE_CODE_SUBAGENT_MODEL":slug,
                    "CLAUDE_CODE_MAX_CONTEXT_TOKENS":context.to_string()
                }),
                "ANTHROPIC_AUTH_TOKEN",
            ),
        };
        Ok(
            json!({"adapter_version":1,"client":program,"arguments":args,"child_environment":env,"credential_variable":key,"context_warning":context<64000,"execution":false,"proven":false}),
        )
    }
}
impl Context {
    pub fn serve_preview(
        &self,
        selector: &str,
        client: Client,
        port: u16,
        context: Option<u64>,
    ) -> Result<Value> {
        let report = self.run_check(selector, context)?;
        let model = self.resolve(&report.model_id)?.2;
        let fit = self.fit(Some(&model.id), None, context)?;
        let context = fit
            .estimates
            .iter()
            .filter_map(|e| e.estimate.as_ref().map(|f| f.context))
            .min()
            .ok_or(Fault::Unsupported)?;
        Ok(
            json!({"routing":client.routing(&model.name,port,context)?,"inspection":report,"estimated_context":context}),
        )
    }
}
#[test]
fn f33_routing_contract() -> Result<()> {
    let c = Client::Codex.routing("demo", 13719, 64000)?;
    assert!(c.to_string().contains("127.0.0.1:13719/v1/"));
    assert_eq!(c.get("context_warning"), Some(&json!(false)));
    assert_eq!(c.get("child_environment"), Some(&json!({})));
    assert!(Client::Codex.routing("--help", 1234, 1).is_err());
    let a = Client::ClaudeCode.routing("demo", 8642, 4096)?;
    assert_eq!(
        a.pointer("/child_environment/ANTHROPIC_API_KEY"),
        Some(&json!(""))
    );
    assert_eq!(a.get("context_warning"), Some(&json!(true)));
    Ok(())
}
