//! One routing definition for review and isolated text execution.
use crate::gateway::TextClient;
use serde_json::{Value, json};

impl TextClient {
    pub fn endpoint(self, port: u16) -> String {
        let suffix = match self {
            Self::Codex => "/v1/",
            Self::ClaudeCode => "",
        };
        format!("http://127.0.0.1:{port}{suffix}")
    }

    pub fn check_route(slug: &str, port: u16, context: u64) -> Option<()> {
        if port == 0
            || context == 0
            || slug.is_empty()
            || !slug.starts_with(|c: char| c.is_ascii_alphanumeric())
            || rlq_vault::paths::slug(slug) != slug
        {
            return None;
        }
        Some(())
    }

    /// The returned preview contains no credential. The caller cannot select a
    /// URL or an executable. Usable context remains subject to live qualification.
    pub fn routing(self, slug: &str, port: u16, context: u64) -> Option<Value> {
        Self::check_route(slug, port, context)?;
        let origin = self.endpoint(port);
        let (program, args, env, key) = match self {
            Self::Codex => {
                let mut args = vec!["-m".to_owned(), slug.to_owned()];
                for setting in [
                    "model_provider=\"reliquary\"".to_owned(),
                    "model_providers.reliquary.name=\"Reliquary AI\"".to_owned(),
                    format!("model_providers.reliquary.base_url=\"{origin}\""),
                    "model_providers.reliquary.wire_api=\"responses\"".into(),
                    "model_providers.reliquary.env_key=\"RELIQUARY_API_KEY\"".into(),
                ] {
                    args.extend(["-c".into(), setting]);
                }
                args.extend([
                    "--strict-config".into(),
                    "-c".into(),
                    "web_search=disabled".into(),
                ]);
                for feature in [
                    "shell_tool",
                    "unified_exec",
                    "multi_agent",
                    "apps",
                    "plugins",
                    "hooks",
                    "plugin_hooks",
                    "browser_use",
                    "computer_use",
                    "image_generation",
                    "tool_suggest",
                    "shell_snapshot",
                    "goals",
                ] {
                    args.extend(["--disable".into(), feature.to_owned()]);
                }
                ("codex", args, json!({}), "RELIQUARY_API_KEY")
            }
            Self::ClaudeCode => (
                "claude",
                [
                    "--tools",
                    "",
                    "--strict-mcp-config",
                    "--disable-slash-commands",
                    "--setting-sources",
                    "",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                json!({
                    "ANTHROPIC_BASE_URL":origin,"ANTHROPIC_API_KEY":"",
                    "ANTHROPIC_DEFAULT_OPUS_MODEL":slug,"ANTHROPIC_DEFAULT_SONNET_MODEL":slug,
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL":slug,"CLAUDE_CODE_SUBAGENT_MODEL":slug,
                    "CLAUDE_CODE_MAX_CONTEXT_TOKENS":context.to_string(),
                    "CLAUDE_CODE_MAX_OUTPUT_TOKENS":(context/2).clamp(1,8192).to_string(),
                    "CLAUDE_CODE_EFFORT_LEVEL":"unset","DISABLE_PROMPT_CACHING":"1",
                    "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS":"1",
                    "MAX_THINKING_TOKENS":"0","CLAUDE_CODE_DISABLE_THINKING":"1",
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC":"1",
                    "DISABLE_AUTOUPDATER":"1","DISABLE_TELEMETRY":"1","DISABLE_ERROR_REPORTING":"1"
                }),
                "ANTHROPIC_AUTH_TOKEN",
            ),
        };
        Some(
            json!({"adapter_version":1,"client":program,"arguments":args,"child_environment":env,"credential_variable":key,"context_warning":context<64000,"execution":false,"proven":false}),
        )
    }
}
#[derive(serde::Serialize)]
pub struct ClientImage {
    pub version: &'static str,
    pub team: &'static str,
    pub identifier: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}
impl TextClient {
    /// Exact standalone Apple silicon builds exercised by the wire trials.
    pub fn apple_image(self) -> ClientImage {
        match self {
            Self::Codex => ClientImage {
                version: "0.138.0",
                team: "2DC432GLL2",
                identifier: "codex",
                sha256: "708f8e554c28bc4bb4a01270cbaea99a5f683e02ebcb0b77511880d3d3a15c5a",
                bytes: 205539536,
            },
            Self::ClaudeCode => ClientImage {
                version: "2.1.358",
                team: "Q6L2SF6YDW",
                identifier: "com.anthropic.claude-code",
                sha256: "82c0947e258f28cc8531d6d37fb367f06f2731c9bc06368a54038250c34b8d89",
                bytes: 339743312,
            },
        }
    }
}
