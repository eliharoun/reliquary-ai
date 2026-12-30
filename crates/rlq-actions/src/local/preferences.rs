//! Local settings use the same writer, receipts and pure previews as vault changes.
use super::*;
use serde_json::{Value, json};

#[derive(serde::Deserialize, Default, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Preferences {
    default_vault: Option<String>,
    port: Option<u16>,
    idle_minutes: Option<u16>,
    history: Option<bool>,
}

fn parse(text: &str) -> Result<Preferences> {
    let pref = toml::from_str::<Preferences>(text).map_err(|_| Fault::Invalid)?;
    if let Some(id) = &pref.default_vault {
        records::id(id).map_err(|_| Fault::Invalid)?;
    }
    if pref.port == Some(0) || !valid_idle(pref.idle_minutes) {
        return Err(Fault::Invalid);
    }
    Ok(pref)
}
pub(super) fn read(local: &Directory) -> Result<Option<String>> {
    Ok(config(local)?.default_vault)
}
fn config(local: &Directory) -> Result<Preferences> {
    parse(local.local_config()?.as_deref().unwrap_or_default())
}
pub(super) fn idle_minutes(local: &Directory) -> Result<Option<u16>> {
    Ok(config(local)?.idle_minutes)
}
pub(super) fn port(local: &Directory) -> Result<Option<u16>> {
    Ok(config(local)?.port)
}
pub(super) fn history_flag(local: &Directory) -> Result<Option<bool>> {
    Ok(config(local)?.history)
}
pub fn settings(home: &Path) -> Result<Value> {
    let Some(local) = optional(Directory::absolute(&host_path(home.to_owned())?))? else {
        return Ok(view(Catalogue::default(), Preferences::default()));
    };
    local.require_local_write()?;
    Ok(view(read_catalogue(&local)?, config(&local)?))
}
fn view(c: Catalogue, pref: Preferences) -> Value {
    json!({"idle_minutes":pref.idle_minutes.unwrap_or(DEFAULT_IDLE_MINUTES),"idle_custom":pref.idle_minutes.is_some(),"history":pref.history.unwrap_or(false),"port":pref.port.unwrap_or(DEFAULT_PORT),"default_vault":pref.default_vault,"high":c.high,"goals":c.goals,"wishes":c.wishes,"notices":c.notices,"source_alerts":c.source_alerts.keys().collect::<Vec<_>>()})
}

// Preserve comments and blank lines. Unknown fields and multi-line assignments
// are never rewritten by a line-oriented edit.
fn edit(old: &str, desired: &Preferences, input: &Input) -> Result<String> {
    let mut result = String::new();
    for line in old.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            result.push_str(line);
            continue;
        }
        let parsed = parse(line)?;
        let replacing = match input {
            Input::ChatHistory { .. } => parsed.history.is_some(),
            Input::GatewayIdle { .. } => parsed.idle_minutes.is_some(),
            Input::GatewayPort { .. } => parsed.port.is_some(),
            Input::DefaultVault { .. } => parsed.default_vault.is_some(),
            _ => return Err(Fault::Invalid),
        };
        if !replacing {
            result.push_str(line);
        } else if let Some((_, comment)) = line.split_once('#') {
            result.push('#');
            result.push_str(comment);
        }
    }
    let assignment = if matches!(input, Input::ChatHistory { .. }) {
        desired
            .history
            .map(|enabled| format!("history = {enabled}\n"))
    } else if matches!(input, Input::GatewayIdle { .. }) {
        desired
            .idle_minutes
            .map(|n| format!("idle_minutes = {n}\n"))
    } else if matches!(input, Input::GatewayPort { .. }) {
        desired.port.map(|p| format!("port = {p}\n"))
    } else {
        desired
            .default_vault
            .as_ref()
            .map(|id| format!("default_vault = \"{id}\"\n"))
    };
    if let Some(value) = assignment {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push('\n')
        }
        result.push_str(&value);
    }
    if result.len() > 4096 || parse(&result)? != *desired {
        return Err(Fault::Invalid);
    }
    Ok(result)
}

pub(super) struct Change {
    pub scope: String,
    pub local: Directory,
    pub baseline: String,
    before: Option<String>,
    after: String,
    port: Option<PortTransition>,
    idle_minutes: Option<IdleTransition>,
    chat_history: Option<HistoryTransition>,
    previous: Option<String>,
    current: Option<String>,
}
impl Context {
    /// The gallery needs no catalogue, private paths or saved source information.
    pub fn desktop_settings(&self) -> Result<Value> {
        if self.caller != "desktop" || !self.offline || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let pref = self
            .local(false)?
            .as_ref()
            .map(config)
            .transpose()?
            .unwrap_or_default();
        profile.verify(self, &binding)?;
        Ok(pref.desktop_view())
    }

    pub(super) fn verify_preference_view(&self, plan: &Plan, expected: &Value) -> Result<()> {
        // Check the very same config snapshot that contributes to the plan
        // baseline, even if the file changes twice during planning.
        let catalogue = self.catalogue()?;
        let change = self.preference_change(&catalogue, &plan.input)?;
        if &parse(change.before.as_deref().unwrap_or_default())?.desktop_view() != expected
            || plan.baseline != digest(&(&change.baseline, &catalogue))?
            || plan.vault_id.as_ref() != Some(&change.scope)
        {
            return Err(Fault::Changed);
        }
        Profile::capture(self)?.verify(self, &plan.private_context)
    }

    pub fn chat_history_enabled(&self, no_history: bool) -> Result<bool> {
        if no_history {
            return Ok(false);
        }
        Ok(self
            .local(false)?
            .as_ref()
            .map(history_flag)
            .transpose()?
            .flatten()
            .unwrap_or(false))
    }
    pub fn gateway_port(&self, override_port: Option<u16>) -> Result<u16> {
        match override_port {
            Some(0) => Err(Fault::Invalid),
            Some(n) => Ok(n),
            None => Ok(self
                .local(false)?
                .as_ref()
                .map(port)
                .transpose()?
                .flatten()
                .unwrap_or(DEFAULT_PORT)),
        }
    }
    pub fn idle_input(value: &str) -> Result<Input> {
        let minutes = match value {
            "default" => None,
            _ => {
                let n = value.parse::<u16>().map_err(|_| Fault::Invalid)?;
                if !valid_idle(Some(n)) || n.to_string() != value {
                    return Err(Fault::Invalid);
                }
                Some(n)
            }
        };
        Ok(Input::GatewayIdle { minutes })
    }
    pub fn port_input(value: &str) -> Result<Input> {
        let port = match value {
            "default" => None,
            _ => {
                let n = value.parse::<u16>().map_err(|_| Fault::Invalid)?;
                if n == 0 || n.to_string() != value {
                    return Err(Fault::Invalid);
                }
                Some(n)
            }
        };
        Ok(Input::GatewayPort { port })
    }
    pub fn default_input(&self, choice: &str) -> Result<Input> {
        Ok(Input::DefaultVault {
            vault: match choice {
                "current" => Some(self.open()?.id.to_string()),
                "none" => None,
                _ => return Err(Fault::Invalid),
            },
        })
    }
    pub fn settings(&self) -> Result<Value> {
        settings(&self.home)
    }
    pub(super) fn preference_change(&self, c: &Catalogue, input: &Input) -> Result<Change> {
        let v = self.open()?;
        let scope = v.id.to_string();
        let drive = c.drives.get(&scope).ok_or(Fault::UnknownIdentity)?;
        if drive.descriptor.as_deref() != Some(v.descriptor_digest()) {
            return Err(Fault::Changed);
        }
        let local = self.local(false)?.ok_or(Fault::Missing)?;
        let before = local.local_config()?;
        let old = before.as_deref().unwrap_or_default();
        let mut parsed = parse(old)?;
        let mut chat_history = None;
        let mut idle_minutes = None;
        let (previous, current, port) = match input {
            Input::ChatHistory { enabled } => {
                if *enabled == parsed.history {
                    return Err(Fault::Invalid);
                }
                chat_history = Some(HistoryTransition {
                    previous: parsed.history,
                    current: *enabled,
                });
                parsed.history = *enabled;
                (None, None, None)
            }
            Input::GatewayIdle { minutes } => {
                if !valid_idle(*minutes) || *minutes == parsed.idle_minutes {
                    return Err(Fault::Invalid);
                }
                idle_minutes = Some(IdleTransition {
                    previous: parsed.idle_minutes,
                    current: *minutes,
                });
                parsed.idle_minutes = *minutes;
                (None, None, None)
            }
            Input::GatewayPort { port } => {
                if *port == Some(0) || *port == parsed.port {
                    return Err(Fault::Invalid);
                }
                let transition = PortTransition {
                    previous: parsed.port,
                    current: *port,
                };
                parsed.port = *port;
                (None, None, Some(transition))
            }
            Input::DefaultVault { vault: desired } => {
                let previous = parsed.default_vault;
                if let Some(id) = desired {
                    records::id(id).map_err(|_| Fault::Invalid)?;
                    if !c.drives.contains_key(id) {
                        return Err(Fault::Missing);
                    }
                    if *id != scope
                        && !matches!(c.inverse.get(&scope),Some(Inverse::DefaultVault{previous:Some(prev),current}) if prev==id && current==&previous)
                    {
                        return Err(Fault::Changed);
                    }
                }
                if previous == *desired {
                    return Err(Fault::Invalid);
                }
                parsed.default_vault = desired.clone();
                (previous, desired.clone(), None)
            }
            _ => return Err(Fault::Invalid),
        };
        let after = edit(old, &parsed, input)?;
        v.unchanged()?;
        let baseline = digest(&(
            &before,
            &after,
            &scope,
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
        ))?;
        Ok(Change {
            scope,
            local,
            baseline,
            before,
            after,
            previous,
            current,
            port,
            idle_minutes,
            chat_history,
        })
    }
}
impl Preferences {
    fn desktop_view(&self) -> Value {
        json!({
            "history": self.history.unwrap_or(false),
            "history_custom": self.history.is_some(),
            "port": self.port.unwrap_or(DEFAULT_PORT),
            "port_custom": self.port.is_some(),
            "default_port": DEFAULT_PORT,
            "idle_minutes": self.idle_minutes.unwrap_or(DEFAULT_IDLE_MINUTES),
            "idle_custom": self.idle_minutes.is_some(),
            "default_idle_minutes": DEFAULT_IDLE_MINUTES,
        })
    }
}
impl Change {
    pub(super) fn commit(
        self,
        c: &mut Catalogue,
        writer: &rlq_vault::fsx::Writer<'_>,
        plan: &Plan,
        persist: &dyn Fn(&Catalogue) -> Result<()>,
    ) -> Result<Uuid> {
        if plan.baseline != digest(&(&self.baseline, &*c))?
            || plan.vault_id.as_ref() != Some(&self.scope)
            || plan.device != self.local.identity().device
            || plan.directory != self.local.identity().inode
        {
            return Err(Fault::Changed);
        }
        let id = records::id(&self.scope).map_err(|_| Fault::Changed)?;
        let pending = PendingDefault {
            port: self.port,
            idle_minutes: self.idle_minutes,
            chat_history: self.chat_history,
            operation: plan.plan_id.clone(),
            receipt: plan.plan_hash.clone(),
            scope: self.scope,
            previous: self.previous,
            current: self.current,
            before: digest(&self.before)?,
            after: digest(&Some(&self.after))?,
            undo: plan.inverse.is_some(),
        };
        // Persist intent before replacing config. A read after interruption
        // projects the proven side of the rename, without retrying the write.
        c.pending_default = Some(pending);
        writer.verify()?;
        persist(c)?;
        writer.save_config(self.before.as_deref(), &self.after)?;
        reconcile(c, &self.local)?;
        Ok(id)
    }
}
pub(super) fn reconcile(c: &mut Catalogue, local: &Directory) -> Result<()> {
    let Some(p) = c.pending_default.take() else {
        return Ok(());
    };
    records::id(&p.operation).map_err(|_| Fault::Damage)?;
    let mut receipt = Vec::new();
    local
        .read(&format!("{}.receipt", p.operation))?
        .take(65)
        .read_to_end(&mut receipt)
        .map_err(|_| Fault::Storage)?;
    if receipt.len() != 64
        || receipt != p.receipt.as_bytes()
        || c.history.iter().any(|h| h.0 == p.operation)
    {
        return Err(Fault::Damage);
    }
    if p.before == p.after || !c.drives.contains_key(&p.scope) {
        return Err(Fault::Damage);
    }
    let raw = local.local_config()?;
    let actual = digest(&raw)?;
    let value = parse(raw.as_deref().unwrap_or_default())?;
    let (inverse, action) = if let Some(IdleTransition { previous, current }) = p.idle_minutes {
        if p.previous.is_some()
            || p.current.is_some()
            || p.port.is_some()
            || p.chat_history.is_some()
            || previous == current
            || !valid_idle(previous)
            || !valid_idle(current)
        {
            return Err(Fault::Damage);
        }
        if actual == p.before && value.idle_minutes == previous {
            return Ok(());
        }
        if actual != p.after || raw.is_none() || value.idle_minutes != current {
            return Err(Fault::Changed);
        }
        c.inverse
            .retain(|_, i| !matches!(i, Inverse::GatewayIdle { .. }));
        (Inverse::GatewayIdle { previous, current }, "settings.idle")
    } else if let Some(HistoryTransition { previous, current }) = p.chat_history {
        if p.previous.is_some() || p.current.is_some() || p.port.is_some() || previous == current {
            return Err(Fault::Damage);
        }
        if actual == p.before && value.history == previous {
            return Ok(());
        }
        if actual != p.after || raw.is_none() || value.history != current {
            return Err(Fault::Changed);
        }
        c.inverse
            .retain(|_, i| !matches!(i, Inverse::ChatHistory { .. }));
        (
            Inverse::ChatHistory { previous, current },
            "settings.history",
        )
    } else if let Some(change) = p.port {
        let PortTransition { previous, current } = change;
        if p.previous.is_some()
            || p.current.is_some()
            || previous == current
            || previous == Some(0)
            || current == Some(0)
        {
            return Err(Fault::Damage);
        }
        if actual == p.before && value.port == previous {
            return Ok(());
        }
        if actual != p.after || raw.is_none() || value.port != current {
            return Err(Fault::Changed);
        }
        c.inverse
            .retain(|_, i| !matches!(i, Inverse::GatewayPort { .. }));
        (Inverse::GatewayPort { previous, current }, "settings.port")
    } else {
        for id in [&p.previous, &p.current].into_iter().flatten() {
            records::id(id).map_err(|_| Fault::Damage)?;
        }
        if p.current == p.previous
            || p.current
                .as_ref()
                .is_some_and(|id| !c.drives.contains_key(id))
        {
            return Err(Fault::Damage);
        }
        if actual == p.before {
            if value.default_vault != p.previous {
                return Err(Fault::Damage);
            }
            return Ok(());
        }
        if actual != p.after || raw.is_none() || value.default_vault != p.current {
            return Err(Fault::Changed);
        }
        c.inverse
            .retain(|_, i| !matches!(i, Inverse::DefaultVault { .. }));
        (
            Inverse::DefaultVault {
                previous: p.previous,
                current: p.current,
            },
            "settings.default_vault",
        )
    };
    if !p.undo {
        c.inverse.insert(p.scope.clone(), inverse);
    }
    c.history.push((
        p.operation,
        if p.undo { "undo" } else { action }.into(),
        p.scope,
    ));
    Ok(())
}

#[cfg(test)]
mod idle_tests {
    use super::*;

    #[test]
    fn idle_setting_is_bounded_and_preserves_unrelated_preferences() -> Result<()> {
        for bad in ["0", "01", "1441", "65536", "+1", "-1", "", " 1", "1.0"] {
            assert!(Context::idle_input(bad).is_err());
        }
        for bad in ["0", "-1", "1441", "true", "1.5"] {
            assert!(parse(&format!("idle_minutes = {bad}")).is_err());
        }
        let original = "history = true\nidle_minutes = 42 # note\nport = 9999\n";
        for minutes in [Some(1), Some(1440), None] {
            let mut desired = parse(original)?;
            desired.idle_minutes = minutes;
            let choice = minutes.map_or_else(|| "default".to_owned(), |n| n.to_string());
            let input = Context::idle_input(&choice)?;
            assert_eq!(input, Input::GatewayIdle { minutes });
            let edited = edit(original, &desired, &input)?;
            assert!(edited.starts_with("history = true\n# note\nport = 9999\n"));
            assert_eq!(parse(&edited)?.idle_minutes, minutes);
            assert_eq!(
                desired.desktop_view().get("idle_minutes"),
                Some(&json!(minutes.unwrap_or(10)))
            );
        }
        Ok(())
    }
}
