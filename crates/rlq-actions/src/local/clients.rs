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
    pub fn registration(self, inventory: bool) -> Registration {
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
        Registration {
            adapter_version: 1,
            client: program.into(),
            tested_version: version.map(str::to_owned),
            arguments: args.into_iter().map(str::to_owned).collect(),
            client_scope: "user".into(),
            inventory,
            installed: false,
            execution: false,
        }
    }
}
#[test]
fn mcp_installer_review() {
    for c in [Client::Codex, Client::ClaudeCode] {
        for inventory in [false, true] {
            assert_eq!(
                c.registration(inventory)
                    .arguments
                    .iter()
                    .any(|s| s == "--allow-inventory"),
                inventory
            );
        }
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
        port: Option<u16>,
        context: Option<u64>,
    ) -> Result<Value> {
        let port = self.gateway_port(port)?;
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

/// Preserve the whole previous document byte for byte. Reject ambiguous
/// tables and verify the proposed fragment independently before installation.
fn append_server(before: &str, program: &str, args: &[String]) -> Result<String> {
    let parse = |text: &str| toml::from_str::<toml::Table>(text).map_err(|_| Fault::Invalid);
    let mut expected = parse(before)?;
    let servers = expected
        .entry("mcp_servers")
        .or_insert_with(|| toml::Value::Table(Default::default()))
        .as_table_mut()
        .ok_or(Fault::Invalid)?;
    if servers.keys().any(|k| k.eq_ignore_ascii_case("reliquary")) {
        return Err(Fault::Changed);
    }
    let mut entry = toml::Table::new();
    entry.insert("command".into(), toml::Value::String(program.into()));
    entry.insert(
        "args".into(),
        toml::Value::Array(args.iter().cloned().map(toml::Value::String).collect()),
    );
    servers.insert("reliquary".into(), toml::Value::Table(entry.clone()));
    let fragment = toml::to_string(&entry).map_err(|_| Fault::Invalid)?;
    let text = format!("{before}\n[mcp_servers.reliquary]\n{fragment}");
    if text.len() > 1 << 20 || parse(&text)? != expected {
        return Err(Fault::Invalid);
    }
    Ok(text)
}

pub(super) struct Install {
    pub dir: Directory,
    pub vault: String,
    pub baseline: String,
    pub peak: u64,
    path: PathBuf,
    original: Option<String>,
    proposed: String,
}
impl Install {
    pub fn apply(&self) -> Result<()> {
        self.dir
            .append_client_config(&self.path, self.original.as_deref(), &self.proposed)?;
        Ok(())
    }
}
impl Context {
    pub(super) fn install_review(&self, r: &Registration) -> Result<Install> {
        if self.caller != "cli" || r != &Client::Codex.registration(r.inventory) {
            return Err(Fault::Restricted);
        }
        let path = host_path(match std::env::var_os("CODEX_HOME") {
            Some(value) => value.into(),
            None => directories::BaseDirs::new()
                .ok_or(Fault::Missing)?
                .home_dir()
                .join(".codex"),
        })?;
        separate(&self.vault, &path)?;
        separate(&self.home, &path)?;
        let dir = Directory::absolute(&path)?;
        let original = dir.client_config()?;
        let v = self.open()?;
        let (program, hash) = rlq_vault::fsx::trusted_program()?;
        let parent = program.parent().ok_or(Fault::Invalid)?;
        separate(&self.vault, parent)?;
        let program = program.to_str().ok_or(Fault::Invalid)?;
        let vault = self.vault.to_str().ok_or(Fault::Invalid)?;
        let args = r
            .arguments
            .iter()
            .skip_while(|arg| *arg != "<program>")
            .skip(1)
            .map(|v| {
                if v == "<vault>" {
                    vault.to_owned()
                } else {
                    v.clone()
                }
            })
            .collect::<Vec<_>>();
        if args.is_empty() {
            return Err(Fault::Invalid);
        }
        let proposed = append_server(original.as_deref().unwrap_or_default(), program, &args)?;
        let baseline = digest(&(
            &path,
            program,
            hash,
            &original,
            &proposed,
            v.id,
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
        ))?;
        Ok(Install {
            dir,
            vault: v.id.to_string(),
            baseline,
            peak: proposed.len() as u64,
            path,
            original,
            proposed,
        })
    }
}
