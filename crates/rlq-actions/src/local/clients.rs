use super::*;
use rlq_vault::fsx::ClientConfig;
use serde_json::{Value, json};
mod change;
pub use change::ClientChange;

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
                Some("2.1.358"),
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
    pub(super) fn protocol(self) -> rlq_engine::gateway::TextClient {
        match self {
            Self::Codex => rlq_engine::gateway::TextClient::Codex,
            Self::ClaudeCode => rlq_engine::gateway::TextClient::ClaudeCode,
        }
    }

    pub fn routing(self, slug: &str, port: u16, context: u64) -> Result<Value> {
        self.protocol()
            .routing(slug, port, context)
            .ok_or(Fault::Invalid)
    }
}
impl Context {
    // A preview is only a snapshot. Do not combine one inspection with a
    // different vault generation, renamed model or newly configured port.
    fn checked_routing<T>(
        &self,
        selector: &str,
        override_port: Option<u16>,
        preview: impl FnOnce(&Model, u16) -> Result<T>,
    ) -> Result<T> {
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let generation = self.open()?.generation(&self.vault)?;
        let port = self.gateway_port(override_port)?;
        let (_, dir, model) = self.resolve(selector)?;
        let result = preview(&model, port)?;
        if self.resolve(selector)?.2 != model || self.gateway_port(override_port)? != port {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        profile.verify(self, &binding)?;
        Ok(result)
    }

    /// The gallery receives only the endpoints for the inspected weights.
    /// No process arguments, environment, credentials or launch authority.
    pub fn desktop_client_check(
        &self,
        id: &str,
        context: Option<u64>,
        key: Option<&str>,
        pin: Option<&str>,
    ) -> Result<(RunCheck, Option<Value>)> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        records::id(id).map_err(|_| Fault::Invalid)?;
        self.checked_routing(id, None, |model, port| {
            let report = self.desktop_run_check(id, context, key, pin)?;
            let Some(inputs) = &report.inputs else {
                return Ok((report, None));
            };
            let tokens = u64::from(inputs.context);
            rlq_engine::gateway::TextClient::check_route(&model.name, port, tokens)
                .ok_or(Fault::Invalid)?;
            let preview = json!({
                "model_id":model.id, "inputs_sha256":inputs.inputs_sha256,
                "context":tokens, "port":port, "context_warning":tokens < 64000,
                "codex":Client::Codex.protocol().endpoint(port),
                "claude_code":Client::ClaudeCode.protocol().endpoint(port),
                "execution":false, "proven":false
            });
            Ok((report, Some(preview)))
        })
    }

    pub fn serve_preview(
        &self,
        selector: &str,
        client: Client,
        port: Option<u16>,
        context: Option<u64>,
    ) -> Result<Value> {
        self.checked_routing(selector, port, |model, port| {
            let report = self.run_check(&model.id, context)?;
            if report.model_id != model.id {
                return Err(Fault::Changed);
            }
            let context = match &report.inputs {
                Some(inputs) => u64::from(inputs.context),
                None => self.fit(Some(&model.id), None, context)?
                    .estimates.iter()
                    .filter_map(|e| e.estimate.as_ref().map(|f| f.context))
                    .min().ok_or(Fault::Unsupported)?,
            };
            Ok(json!({"routing":client.routing(&model.name,port,context)?,"inspection":report,"estimated_context":context}))
        })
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
    for (context, limit) in [(1, "1"), (4096, "2048"), (64000, "8192")] {
        let preview = Client::ClaudeCode.routing("demo", 8642, context)?;
        assert_eq!(
            preview.pointer("/child_environment/CLAUDE_CODE_MAX_OUTPUT_TOKENS"),
            Some(&json!(limit))
        );
        assert_eq!(
            preview.pointer("/child_environment/MAX_THINKING_TOKENS"),
            Some(&json!("0"))
        );
    }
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

// Preserve the original byte representation, including unrelated numbers,
// whitespace and escapes. Reject duplicates before locating the insertion.
fn insert_claude(before: &str, program: &str, args: &[String]) -> Result<String> {
    if std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .any(|v| v.contains("${"))
    {
        return Err(Fault::Invalid);
    }
    let parse = |s: &str| records::parse(s.as_bytes()).map_err(|_| Fault::Invalid);
    let mut expected = parse(before)?;
    let root = expected.as_object_mut().ok_or(Fault::Invalid)?;
    if root
        .keys()
        .any(|k| k.eq_ignore_ascii_case("mcpServers") && k != "mcpServers")
    {
        return Err(Fault::Invalid);
    }
    let present = root.contains_key("mcpServers");
    let empty = root.is_empty();
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(Fault::Invalid)?;
    if servers.keys().any(|k| k.eq_ignore_ascii_case("reliquary")) {
        return Err(Fault::Changed);
    }
    let entry = claude_entry(program, args);
    let (object, member, comma) = if present {
        let raw: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
            serde_json::from_str(before).map_err(|_| Fault::Invalid)?;
        let object = raw.get("mcpServers").ok_or(Fault::Invalid)?.get();
        (
            object,
            format!(r#""reliquary":{entry}"#),
            !servers.is_empty(),
        )
    } else {
        (
            before.trim_start(),
            format!(r#""mcpServers":{{"reliquary":{entry}}}"#),
            !empty,
        )
    };
    let rest = object.strip_prefix('{').ok_or(Fault::Invalid)?;
    let offset = (rest.as_ptr() as usize)
        .checked_sub(before.as_ptr() as usize)
        .ok_or(Fault::Invalid)?;
    let (head, tail) = before.split_at_checked(offset).ok_or(Fault::Invalid)?;
    let proposed = format!("{head}{member}{}{tail}", if comma { "," } else { "" });
    servers.insert("reliquary".into(), entry);
    if proposed.len() > 1 << 20 || parse(&proposed)? != expected {
        return Err(Fault::Invalid);
    }
    Ok(proposed)
}

fn claude_entry(program: &str, args: &[String]) -> Value {
    json!({"type":"stdio","command":program,"args":args,"env":{}})
}

pub(super) struct Install {
    config: ClientConfig,
    pub destination: &'static str,
    pub dir: Directory,
    pub vault: String,
    pub baseline: String,
    pub peak: u64,
    path: PathBuf,
    original: Option<(String, rlq_vault::fsx::Stamp)>,
    proposed: String,
    inventory_before: Option<bool>,
}

#[cfg(target_os = "macos")]
pub(super) struct DesktopInstall {
    registration: Registration,
    drive: ConnectedVault,
    generation: rlq_vault::layout::Generation,
}

#[cfg(target_os = "macos")]
impl DesktopInstall {
    pub(super) fn select(cx: &Context, registration: &Registration) -> Result<Self> {
        let vault = cx.open()?;
        let generation = vault.generation(&cx.vault)?;
        let drive = ConnectedVault::inspect(&cx.raw_catalogue()?, &vault.id.to_string())?;
        let selected = Self {
            registration: registration.clone(),
            drive,
            generation,
        };
        selected.verify(cx, registration)?;
        Ok(selected)
    }

    fn verify(&self, cx: &Context, registration: &Registration) -> Result<()> {
        if !cx.offline_desktop() || registration != &self.registration {
            return Err(Fault::Restricted);
        }
        if self.drive.confirm(&cx.home)? != cx.vault {
            return Err(Fault::Changed);
        }
        self.generation.verify().map_err(|_| Fault::Changed)
    }
}

impl Install {
    pub fn apply(&self, authorize: impl FnOnce() -> Result<()>) -> Result<()> {
        self.dir.append_client_config(
            self.config,
            &self.path,
            self.original.as_ref(),
            &self.proposed,
            || authorize().map_err(|_| Failure::io(ErrorKind::InvalidData)),
        )?;
        Ok(())
    }
}
impl Context {
    pub(super) fn install_review(&self, r: &Registration) -> Result<Install> {
        self.client_review(r, None)
    }

    fn client_review(&self, r: &Registration, revision: Option<change::Change>) -> Result<Install> {
        let (config, variable, default, destination) =
            if r == &Client::Codex.registration(r.inventory) {
                (
                    ClientConfig::Codex,
                    "CODEX_HOME",
                    Some(".codex"),
                    "CODEX_HOME/config.toml",
                )
            } else if r == &Client::ClaudeCode.registration(r.inventory) {
                (
                    ClientConfig::Claude,
                    "CLAUDE_CONFIG_DIR",
                    None,
                    "CLAUDE_CONFIG_DIR/.claude.json",
                )
            } else {
                return Err(Fault::Restricted);
            };
        // The desktop worker cannot serve MCP. Only a separately pinned CLI
        // can be written to a client profile, never a renderer-provided path.
        let pinned = if self.caller == "cli" {
            None
        } else {
            #[cfg(not(target_os = "macos"))]
            return Err(Fault::Restricted);
            #[cfg(target_os = "macos")]
            {
                let selected = self.desktop_install.as_ref().ok_or(Fault::Restricted)?;
                selected.verify(self, r)?;
                let pin = option_env!("RLQ_CLIENT_PROGRAM_SHA256").ok_or(Fault::Unsupported)?;
                validate_identity_digest(pin).map_err(|_| Fault::UnknownIdentity)?;
                let program = rlq_vault::fsx::trusted_client_program(pin).map_err(|e| {
                    if e.0 == ErrorKind::NotFound {
                        Fault::Unsupported
                    } else {
                        Fault::UnknownIdentity
                    }
                })?;
                Some(program)
            }
        };
        let explicit = std::env::var_os(variable);
        let default_home = explicit.is_none() && default.is_none();
        let path = host_path(match explicit {
            Some(path) => path.into(),
            None => {
                let base = directories::BaseDirs::new().ok_or(Fault::Missing)?;
                let home = base.home_dir();
                default.map_or_else(|| home.to_owned(), |folder| home.join(folder))
            }
        })?;
        let dir = Directory::absolute(&path)?;
        let destination = if default_home {
            // A home directory can contain the vault and application state.
            // The settings file must never be inside either of them.
            for ancestor in path.ancestors() {
                let id = Directory::absolute(ancestor)?.identity();
                if id == Directory::absolute(&self.vault)?.identity()
                    || optional(Directory::absolute(&self.home))?
                        .is_some_and(|d| d.identity() == id)
                {
                    return Err(Fault::Invalid);
                }
            }
            "HOME/.claude.json"
        } else {
            separate(&self.vault, &path)?;
            separate(&self.home, &path)?;
            destination
        };
        if pinned.is_some() || revision.is_some() {
            let leaf = match config {
                ClientConfig::Codex => "config.toml",
                ClientConfig::Claude => ".claude.json",
            };
            outside_remembered(&self.raw_catalogue()?, &path.join(leaf))?;
            dir.require_restore_location(leaf)
                .map_err(|_| Fault::Invalid)?;
        }
        let original = dir.client_config(config)?;
        let v = self.open()?;
        let (program, hash, folder, stamp) = match pinned {
            Some(program) => program,
            None => rlq_vault::fsx::trusted_program()?,
        };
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
        let prior = original.as_ref().map(|(text, _)| text.as_str());
        let (proposed, inventory_before) = if let Some(change) = revision {
            let (text, before) =
                change.revise(config, prior.ok_or(Fault::Missing)?, program, &args)?;
            (text, Some(before))
        } else {
            let text = match config {
                ClientConfig::Codex => append_server(prior.unwrap_or_default(), program, &args)?,
                ClientConfig::Claude => insert_claude(prior.unwrap_or("{}"), program, &args)?,
            };
            (text, None)
        };
        let baseline = digest(&(
            &path,
            program,
            hash,
            folder,
            stamp,
            &original,
            &proposed,
            v.id,
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
        ))?;
        #[cfg(target_os = "macos")]
        if let Some(selected) = &self.desktop_install {
            selected.verify(self, r)?;
            if Directory::absolute(&path)?.identity() != dir.identity()
                || dir.client_config(config)? != original
            {
                return Err(Fault::Changed);
            }
        }
        Ok(Install {
            config,
            destination,
            dir,
            vault: v.id.to_string(),
            baseline,
            peak: proposed.len() as u64,
            path,
            original,
            proposed,
            inventory_before,
        })
    }
}
