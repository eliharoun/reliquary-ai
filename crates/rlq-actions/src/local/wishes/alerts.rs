//! Editing permission never invokes a source check. Keep the exact catalogue
//! and settings observations private to this pending desktop review.
use super::*;
use rlq_vault::fsx::{Object, Stamp, Writer};

pub(in crate::local) struct Alerts {
    drive: ConnectedVault,
    generation: rlq_vault::layout::Generation,
    local: Object,
    catalogue: Stamp,
    config: Option<Stamp>,
    host: std::sync::OnceLock<Stamp>,
    sources: Option<Sources>,
}

fn stamp(local: &Directory, name: &str) -> Result<Option<Stamp>> {
    let Some(file) = optional(local.read(name))? else {
        return Ok(None);
    };
    local.require_private_data(name)?;
    Ok(Some(Stamp::read(&file)?))
}

impl Alerts {
    fn capture(cx: &Context) -> Result<(Self, Catalogue)> {
        if !cx.offline_desktop() || cx.desktop_alerts.is_some() {
            return Err(Fault::Restricted);
        }
        let local = cx.local(false)?.ok_or(Fault::Missing)?;
        local.require_local_write()?;
        let catalogue = stamp(&local, "drives.json")?.ok_or(Fault::Missing)?;
        let config = stamp(&local, "config.toml")?;
        let host = std::sync::OnceLock::new();
        if let Some(current) = stamp(&local, "host.id")? {
            host.set(current).map_err(|_| Fault::Changed)?;
        }
        let records = read_catalogue(&local)?;
        let v = cx.open()?;
        let drive = ConnectedVault::inspect(&records, &v.id.to_string())?;
        let generation = v.generation(&cx.vault)?;
        let selection = Self {
            drive,
            generation,
            local: local.identity(),
            catalogue,
            config,
            host,
            sources: None,
        };
        selection.unchanged(cx)?;
        Ok((selection, records))
    }

    fn scope(&self, cx: &Context) -> Result<()> {
        if let Some(sources) = &self.sources
            && cx.source_inventory()? != *sources
        {
            return Err(Fault::Changed);
        }
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if !cx.offline_desktop()
            || local.identity() != self.local
            || stamp(&local, "host.id")?.as_ref() != self.host.get()
            || stamp(&local, "config.toml")? != self.config
            || self.drive.confirm(&cx.home)? != cx.vault
        {
            return Err(Fault::Changed);
        }
        self.generation.verify().map_err(|_| Fault::Changed)
    }

    // Profile::activate may exclusively create an absent identity. Bind its
    // stamp immediately, before the locked review and catalogue publication.
    pub(in crate::local) fn activated(&self, local: &Directory, host: Uuid) -> Result<()> {
        let current = stamp(local, "host.id")?.ok_or(Fault::Changed)?;
        if local.identity() != self.local
            || local.local_id(false)? != host
            || self.host.get_or_init(|| current) != &current
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    fn unchanged(&self, cx: &Context) -> Result<()> {
        self.scope(cx).map_err(|_| Fault::Changed)?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if stamp(&local, "drives.json")? != Some(self.catalogue) {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(in crate::local) fn select(cx: &Context, enabled: bool) -> Result<(Self, Input)> {
        let (mut selection, records) = Self::capture(cx)?;
        let grant = records.source_alerts.get(&selection.drive.id);
        let targets = if enabled {
            let sources = cx.source_inventory()?;
            let list: Vec<_> = sources.keys().cloned().collect();
            let (_, scope) = cx.alert_scope(&records, Some(&list))?;
            if grant == Some(&scope) {
                return Err(Fault::Changed);
            }
            selection.sources = Some(sources);
            Some(list)
        } else {
            // Revocation needs only the selected vault and existing grant.
            // Empty, oversized or damaged source inventories must not block it.
            if grant.is_none() {
                return Err(Fault::Changed);
            }
            None
        };
        selection.unchanged(cx)?;
        Ok((selection, Input::SourceAlerts { targets }))
    }

    pub(in crate::local) fn verify(&self, cx: &Context, input: &Input) -> Result<()> {
        let Input::SourceAlerts { targets } = input else {
            return Err(Fault::Restricted);
        };
        match (&self.sources, targets) {
            (None, None) => (),
            (Some(sources), Some(list)) if sources.keys().eq(list) => (),
            _ => return Err(Fault::Restricted),
        }
        self.unchanged(cx)
    }

    pub(in crate::local) fn save(
        &self,
        cx: &Context,
        lock: &Writer<'_>,
        plan: &Plan,
        records: &Catalogue,
    ) -> Result<()> {
        self.verify(cx, &plan.input)?;
        let raw = serde_json::to_vec(records).map_err(|_| Fault::Invalid)?;
        records::parse(&raw).map_err(|_| Fault::Storage)?;
        lock.save_catalogue_checked(Some(self.catalogue), &raw, || {
            self.scope(cx)
                .map_err(|_| Failure::io(ErrorKind::InvalidData))?;
            if !(plan.created_at..plan.expires_at).contains(&Timestamp::now().as_second()) {
                return Err(Failure::io(ErrorKind::TimedOut));
            }
            Ok(())
        })?;
        Ok(())
    }
}

impl Context {
    pub fn desktop_source_alerts(&self) -> Result<serde_json::Value> {
        let (selection, records) = Alerts::capture(self)?;
        let state = match records.source_alerts.get(&selection.drive.id) {
            None => "off",
            Some(grant) => {
                let current = self
                    .source_targets()
                    .and_then(|list| self.alert_scope(&records, Some(&list)));
                if current.is_ok_and(|(_, scope)| &scope == grant) {
                    "on"
                } else {
                    "changed"
                }
            }
        };
        selection.unchanged(self)?;
        Ok(serde_json::json!({"vault_id":selection.drive.id, "state":state}))
    }
}
