//! Reversible, in-memory reviews for an exact look-only adapter. The profile
//! document is read afresh for each check and never retained in a review.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Change {
    Enable,
    Disable,
    Disconnect,
}

impl Change {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "enable" => Ok(Self::Enable),
            "disable" => Ok(Self::Disable),
            "disconnect" => Ok(Self::Disconnect),
            _ => Err(Fault::Invalid),
        }
    }

    fn after(self) -> Option<bool> {
        match self {
            Self::Enable => Some(true),
            Self::Disable => Some(false),
            Self::Disconnect => None,
        }
    }

    fn phrase(self, client: &str) -> String {
        match self {
            Self::Enable => format!("ENABLE {client} INVENTORY"),
            Self::Disable => format!("DISABLE {client} INVENTORY"),
            Self::Disconnect => format!("DISCONNECT {client}"),
        }
    }

    // The reverse edit must reproduce the entire current document through
    // the original installer, including the precise position and whitespace.
    pub(super) fn revise(
        self,
        config: ClientConfig,
        prior: &str,
        program: &str,
        base_args: &[String],
    ) -> Result<(String, bool)> {
        let mut expanded = base_args.to_vec();
        expanded.push("--allow-inventory".into());
        let args = |inventory| {
            if inventory {
                expanded.as_slice()
            } else {
                base_args
            }
        };
        let insert = |original: &str, inventory| match config {
            ClientConfig::Codex => append_server(original, program, args(inventory)),
            ClientConfig::Claude => insert_claude(original, program, args(inventory)),
        };
        let (original, before) = match config {
            ClientConfig::Codex => {
                let doc = toml::from_str::<toml::Table>(prior).map_err(|_| Fault::Invalid)?;
                let servers = doc
                    .get("mcp_servers")
                    .ok_or(Fault::Missing)?
                    .as_table()
                    .ok_or(Fault::Invalid)?;
                require_member(servers.keys().map(String::as_str))?;
                let mut found = None;
                for before in [false, true] {
                    if let Some(prefix) = prior.strip_suffix(&insert("", before)?) {
                        found = Some((prefix.to_owned(), before));
                        break;
                    }
                }
                found.ok_or(Fault::Changed)?
            }
            ClientConfig::Claude => {
                let doc = records::parse(prior.as_bytes()).map_err(|_| Fault::Invalid)?;
                let servers = doc
                    .as_object()
                    .ok_or(Fault::Invalid)?
                    .get("mcpServers")
                    .ok_or(Fault::Missing)?
                    .as_object()
                    .ok_or(Fault::Invalid)?;
                require_member(servers.keys().map(String::as_str))?;
                let raw: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
                    serde_json::from_str(prior).map_err(|_| Fault::Invalid)?;
                let members = raw
                    .get("mcpServers")
                    .ok_or(Fault::Invalid)?
                    .get()
                    .strip_prefix('{')
                    .ok_or(Fault::Invalid)?;
                let offset = (members.as_ptr() as usize)
                    .checked_sub(prior.as_ptr() as usize)
                    .ok_or(Fault::Invalid)?;
                let (prefix, rest) = prior.split_at_checked(offset).ok_or(Fault::Invalid)?;
                let comma = if servers.len() == 1 { "" } else { "," };
                let mut found = None;
                for before in [false, true] {
                    let entry = claude_entry(program, args(before));
                    let member = format!(r#""reliquary":{entry}{comma}"#);
                    if let Some(tail) = rest.strip_prefix(&member) {
                        found = Some((format!("{prefix}{tail}"), before));
                        break;
                    }
                }
                found.ok_or(Fault::Changed)?
            }
        };
        if self.after() == Some(before) || insert(&original, before)? != prior {
            return Err(Fault::Changed);
        }
        let proposed = match self.after() {
            Some(after) => insert(&original, after)?,
            None => original,
        };
        Ok((proposed, before))
    }
}

fn require_member<'a>(mut names: impl Iterator<Item = &'a str>) -> Result<()> {
    match names.find(|name| name.eq_ignore_ascii_case("reliquary")) {
        Some("reliquary") => Ok(()),
        Some(_) => Err(Fault::Changed),
        None => Err(Fault::Missing),
    }
}

pub struct ClientChange {
    cx: Context,
    registration: Registration,
    change: Change,
    phrase: String,
    plan: Value,
    hash: String,
    created: i64,
    expires: i64,
    profile: Profile,
    binding: String,
    drive: ConnectedVault,
    generation: rlq_vault::layout::Generation,
    settings: String,
}

fn observation(edit: &Install) -> Result<String> {
    digest(&(&edit.baseline, edit.destination, edit.dir.identity()))
}

impl ClientChange {
    pub fn review(cx: Context, client: &str, change: &str) -> Result<Self> {
        if !cx.offline || cx.kit.is_some() || !matches!(cx.caller.as_str(), "cli" | "desktop") {
            return Err(Fault::Restricted);
        }
        let registration = Client::parse(client)?.registration(false);
        let action = Change::parse(change)?;
        #[cfg(target_os = "macos")]
        let cx = {
            let mut context = cx;
            if context.caller == "desktop" {
                context.desktop_install =
                    Some(Box::new(DesktopInstall::select(&context, &registration)?));
            }
            context
        };
        let profile = Profile::capture(&cx)?;
        let binding = profile.binding(&cx)?;
        let local = cx.local(false)?.ok_or(Fault::Missing)?;
        local.require_local_write()?;
        local.local_id(false)?;
        let v = cx.open()?;
        let generation = v.generation(&cx.vault)?;
        let drive = ConnectedVault::inspect(&cx.raw_catalogue()?, &v.id.to_string())?;
        if drive.confirm(&cx.home)? != cx.vault {
            return Err(Fault::Changed);
        }
        let edit = cx.client_review(&registration, Some(action))?;
        let settings = observation(&edit)?;
        if drive.confirm(&cx.home)? != cx.vault || edit.vault != drive.id {
            return Err(Fault::Changed);
        }
        profile.verify(&cx, &binding)?;
        generation.verify().map_err(|_| Fault::Changed)?;
        let created = Timestamp::now().as_second();
        let expires = created.checked_add(1800).ok_or(Fault::Invalid)?;
        let mut plan = json!({
            "plan_id":Uuid::now_v7().to_string(), "vault_id":drive.id, "client":client,
            "change":change, "inventory_before":edit.inventory_before.ok_or(Fault::Invalid)?,
            "inventory_after":action.after(), "destination":edit.destination,
            "created_at":created, "expires_at":expires
        });
        let hash = digest(&(
            "client-change-v1",
            &plan,
            &cx.caller,
            &binding,
            &drive.binding,
            &settings,
        ))?;
        plan.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("plan_hash".into(), json!(hash));
        Ok(Self {
            cx,
            registration,
            change: action,
            phrase: action.phrase(client),
            plan,
            hash,
            created,
            expires,
            profile,
            binding,
            drive,
            generation,
            settings,
        })
    }

    pub fn plan(&self) -> &Value {
        &self.plan
    }

    fn recheck(&self) -> Result<Install> {
        self.profile.verify(&self.cx, &self.binding)?;
        let edit = self
            .cx
            .client_review(&self.registration, Some(self.change))
            .map_err(|_| Fault::Changed)?;
        if observation(&edit)? != self.settings
            || self.drive.confirm(&self.cx.home)? != self.cx.vault
        {
            return Err(Fault::Changed);
        }
        self.generation.verify().map_err(|_| Fault::Changed)?;
        self.profile.verify(&self.cx, &self.binding)?;
        let now = Timestamp::now().as_second();
        if now < self.created || now >= self.expires {
            return Err(Fault::Expired);
        }
        Ok(edit)
    }

    pub fn approve(self, hash: &str, confirmation: &str) -> Result<Value> {
        if hash != self.hash {
            return Err(Fault::Changed);
        }
        if confirmation != self.phrase {
            return Err(Fault::Restricted);
        }
        // Detect a stale or expired review before touching a lock file.
        let edit = self.recheck()?;
        let local = self.cx.local(false)?.ok_or(Fault::Changed)?;
        let lock = local.lock(local.local_id(false)?)?;
        self.profile.verify(&self.cx, &self.binding)?;
        let mut refusal = None;
        let result = edit.dir.revise_client_config(
            edit.config,
            &edit.path,
            edit.original.as_ref().ok_or(Fault::Changed)?,
            &edit.proposed,
            || {
                let check = || {
                    self.recheck()?;
                    lock.verify().map_err(|_| Fault::Changed)
                };
                check().map_err(|err| {
                    refusal = Some(err);
                    Failure::io(ErrorKind::InvalidData)
                })
            },
        );
        if let Some(error) = refusal {
            return Err(error);
        }
        result?;
        Ok(json!({
            "operation_id":self.plan.get("plan_id"), "vault_id":self.drive.id,
            "client":self.plan.get("client"), "change":self.plan.get("change"),
            "inventory":self.change.after()
        }))
    }
}

#[test]
fn client_changes_round_trip_only_the_managed_entry() -> Result<()> {
    let program = "/Applications/Test App.app/Contents/MacOS/rlq";
    let basic = ["mcp", "--vault", "/Volumes/Archive A", "--level", "look"].map(String::from);
    let mut expanded = basic.to_vec();
    expanded.push("--allow-inventory".into());
    for (config, prior, remaining) in [
        (ClientConfig::Codex, "", ""),
        (
            ClientConfig::Codex,
            "# prior\n[mcp_servers.other]\ncommand = 'test'\n",
            "# prior\n[mcp_servers.other]\ncommand = 'test'\n",
        ),
        (ClientConfig::Claude, "{}", r#"{"mcpServers":{}}"#),
        (
            ClientConfig::Claude,
            r#" { "mcpServers":{ "test":{} }, "n": 1.2100 } "#,
            r#" { "mcpServers":{ "test":{} }, "n": 1.2100 } "#,
        ),
    ] {
        let render = |args: &[String]| match config {
            ClientConfig::Codex => append_server(prior, program, args),
            ClientConfig::Claude => insert_claude(prior, program, args),
        };
        let plain = render(&basic)?;
        let inventory = render(&expanded)?;
        let revise = |change: Change, text: &str| change.revise(config, text, program, &basic);
        assert_eq!(revise(Change::Enable, &plain)?, (inventory.clone(), false));
        assert_eq!(revise(Change::Disable, &inventory)?, (plain.clone(), true));
        assert!(matches!(
            revise(Change::Enable, &inventory),
            Err(Fault::Changed)
        ));
        assert!(matches!(
            revise(Change::Disable, &plain),
            Err(Fault::Changed)
        ));
        for (text, old) in [(&plain, false), (&inventory, true)] {
            assert_eq!(
                revise(Change::Disconnect, text)?,
                (remaining.to_owned(), old)
            );
            for changed in [
                text.replace("MacOS/rlq", "MacOS/other"),
                text.replace("Archive A", "Archive B"),
                text.replace("look", "save"),
                text.replace("reliquary", "Reliquary"),
                text.replace("--level", "--custom"),
            ] {
                assert!(matches!(
                    revise(Change::Disconnect, &changed),
                    Err(Fault::Changed)
                ));
            }
        }
        assert!(matches!(
            revise(Change::Disconnect, remaining),
            Err(Fault::Missing)
        ));
    }
    Ok(())
}

#[test]
fn client_changes_refuse_ambiguous_or_edited_profiles() -> Result<()> {
    let program = "/program";
    let args = ["mcp", "--vault", "/vault", "--level", "look"].map(String::from);
    let codex = append_server("", program, &args)?;
    let claude = insert_claude("{}", program, &args)?;
    let altered = [
        (ClientConfig::Codex, format!("{codex}enabled = true\n")),
        (ClientConfig::Codex, format!("{codex}{codex}")),
        (
            ClientConfig::Claude,
            claude.replace(r#""env":{}"#, r#""env":{"other":"value"}"#),
        ),
        (
            ClientConfig::Claude,
            claude.replace(r#""env":{}"#, r#""env":{},"env":{}"#),
        ),
    ];
    for (config, text) in altered {
        for change in [Change::Enable, Change::Disconnect] {
            assert!(change.revise(config, &text, program, &args).is_err());
        }
    }
    assert!(matches!(Change::parse("install"), Err(Fault::Invalid)));
    assert_eq!(Change::Enable.phrase("codex"), "ENABLE codex INVENTORY");
    assert_eq!(
        Change::Disable.phrase("claude-code"),
        "DISABLE claude-code INVENTORY"
    );
    assert_eq!(Change::Disconnect.phrase("codex"), "DISCONNECT codex");
    Ok(())
}
