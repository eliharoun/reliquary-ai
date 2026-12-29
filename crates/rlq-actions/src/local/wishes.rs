use super::*;
use std::collections::BTreeMap;
mod alerts;
pub(super) use alerts::Alerts;

type Sources = BTreeMap<SourceTarget, Vec<(String, rlq_vault::fsx::Object, records::Pin)>>;

pub(super) use crate::catalogue::validate;
impl Context {
    pub fn source_targets(&self) -> Result<Vec<SourceTarget>> {
        Ok(self.source_inventory()?.into_keys().collect())
    }

    fn source_inventory(&self) -> Result<Sources> {
        let mut all = Sources::new();
        for repo in self.catalogue()?.wishes {
            validate(&repo)?;
            all.entry(SourceTarget { repo, pin: None }).or_default();
        }
        let v = self.open()?;
        for m in self.list()? {
            if !m.confirmed {
                continue;
            }
            let (group, leaf) = m.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(group)?.child(leaf)?;
            let (r, replicas) = disk::metadata(&v, &dir)?;
            if replicas.contains(&rlq_vault::inspect::Replica::Altered) {
                return Err(Fault::Changed);
            }
            if r.pin().model.to_string() != m.id || r.pin().content != m.content_id {
                return Err(Fault::Changed);
            }
            let doc = &r.manifest().data;
            if let Some(repo) = doc.pointer("/source/repo").and_then(|v| v.as_str()) {
                validate(repo)?;
                let pin = doc
                    .pointer("/source/revision")
                    .and_then(|v| v.as_str())
                    .ok_or(Fault::Damage)?;
                if pin.len() != 40 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Fault::Damage);
                }
                all.entry(SourceTarget {
                    repo: repo.into(),
                    pin: Some(pin.into()),
                })
                .or_default()
                .push((m.location, dir.identity(), r.pin().clone()));
            }
        }
        if all.is_empty() || all.len() > 128 {
            return Err(Fault::Invalid);
        }
        Ok(all)
    }
}
#[cfg(feature = "https")]
use rlq_vault::fsx::{Stamp, Writer};

#[cfg(feature = "https")]
pub(super) struct Watch<'a> {
    context: &'a Context,
    local: &'a Directory,
    lock: &'a Writer<'a>,
    host: Uuid,
    generation: rlq_vault::layout::Generation,
    catalogue: Option<Stamp>,
    sources: Sources,
    window: Option<(i64, i64)>,
}

#[cfg(feature = "https")]
impl<'a> Watch<'a> {
    pub(super) fn new(
        context: &'a Context,
        local: &'a Directory,
        lock: &'a Writer<'a>,
        host: Uuid,
        plan: Option<&Plan>,
    ) -> Result<Self> {
        let vault = context.open()?;
        let root = vault.root.identity();
        if let Some(p) = plan
            && (p.vault_id != Some(vault.id.to_string())
                || (p.device, p.directory) != (root.device, root.inode))
        {
            return Err(Fault::Changed);
        }
        let watch = Self {
            context,
            local,
            lock,
            host,
            generation: vault.generation(&context.vault)?,
            catalogue: Self::stamp(local)?,
            sources: Sources::new(),
            window: plan.map(|p| (p.created_at, p.expires_at)),
        };
        watch.verify()?;
        Ok(watch)
    }

    fn stamp(local: &Directory) -> Result<Option<Stamp>> {
        let Some(file) = optional(local.read("drives.json"))? else {
            return Ok(None);
        };
        local.require_private_data("drives.json")?;
        Ok(Some(Stamp::read(&file)?))
    }

    fn scope(&self) -> Result<()> {
        if let Some((start, end)) = self.window
            && !(start..end).contains(&Timestamp::now().as_second())
        {
            return Err(Fault::Expired);
        }
        self.lock.verify()?;
        self.local.require_local_write()?;
        if Directory::absolute(&self.context.home)?.identity() != self.local.identity()
            || self.local.local_id(false)? != self.host
        {
            return Err(Fault::Changed);
        }
        self.generation.verify().map_err(|_| Fault::Changed)
    }

    fn verify(&self) -> Result<()> {
        self.scope()?;
        if Self::stamp(self.local)? != self.catalogue {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(super) fn bind(&mut self, targets: &[SourceTarget]) -> Result<()> {
        self.sources = self.context.source_inventory()?;
        if !self.sources.keys().eq(targets) {
            return Err(Fault::Changed);
        }
        self.verify()
    }

    fn target(&self, target: &SourceTarget) -> Result<()> {
        self.verify_models(target)?;
        self.verify()?;
        rlq_source::hub::poll().map_err(crate::remote::fault)
    }

    fn verify_models(&self, target: &SourceTarget) -> Result<()> {
        let models = self.sources.get(target).ok_or(Fault::Changed)?;
        if !models.is_empty() {
            let vault = self.generation.open_vault()?;
            for (location, identity, pin) in models {
                let (group, leaf) = location.split_once('/').ok_or(Fault::Changed)?;
                let dir = vault.models.child(group)?.child(leaf)?;
                let (record, replicas) = disk::metadata(&vault, &dir)?;
                if dir.identity() != *identity
                    || record.pin() != pin
                    || replicas.contains(&rlq_vault::inspect::Replica::Altered)
                    || self.local.pin(vault.id, pin.model)?.as_ref() != Some(pin)
                {
                    return Err(Fault::Changed);
                }
                dir.verify()?;
            }
            vault.unchanged()?;
        }
        Ok(())
    }

    // The writer checks the old catalogue stamp before publication. Its
    // profile guard also runs after publication with the new file in place.
    fn save_scope(&self) -> Result<()> {
        for target in self.sources.keys().filter(|t| t.pin.is_some()) {
            self.verify_models(target)?;
        }
        self.scope()
    }

    pub(super) fn save(&mut self, c: &Catalogue) -> Result<()> {
        let raw = serde_json::to_vec(c).map_err(|_| Fault::Invalid)?;
        records::parse(&raw).map_err(|_| Fault::Storage)?;
        self.verify()?;
        // Only a manual review has a plan window. An opening check must
        // durably record its daily attempt even if a stop arrives early.
        if self.window.is_some() {
            rlq_source::hub::poll().map_err(crate::remote::fault)?;
        }
        self.lock.save_catalogue_checked(self.catalogue, &raw, || {
            self.save_scope()
                .map_err(|_| Failure::io(std::io::ErrorKind::InvalidData))
        })?;
        self.catalogue = Self::stamp(self.local)?;
        let mut actual = Vec::new();
        self.local
            .read("drives.json")?
            .take(raw.len() as u64 + 1)
            .read_to_end(&mut actual)
            .map_err(|_| Fault::Storage)?;
        if actual != raw {
            return Err(Fault::Changed);
        }
        self.verify()
    }
}

#[cfg(feature = "https")]
pub(super) fn check(
    targets: &[SourceTarget],
    c: &mut Catalogue,
    watch: &Watch<'_>,
) -> Result<Vec<SourceNotice>> {
    use rlq_source::{Error, hub::Hub};
    let hub = Hub::scoped(false).map_err(crate::remote::fault)?;
    let mut rows = vec![];
    for t in targets {
        let mut notice = SourceNotice {
            target: t.clone(),
            revision: None,
            licence: None,
            restricted: false,
            pin_available: None,
            uncertain: false,
            changed: false,
        };
        let observed = hub.resolve_guarded(&t.repo, "main", || watch.target(t).is_ok());
        watch.target(t)?;
        match observed {
            Ok(s) => {
                notice.revision = s.files.first().map(|f| f.revision.clone());
                notice.licence = s.licence;
                notice.uncertain = notice.revision.is_none();
            }
            Err(Error::Restricted) => notice.restricted = true,
            Err(Error::Cancelled) => return Err(Fault::Cancelled),
            Err(_) => notice.uncertain = true,
        }
        if let Some(pin) = &t.pin
            && !notice.restricted
            && !notice.uncertain
        {
            if Some(pin) == notice.revision.as_ref() {
                notice.pin_available = Some(true)
            } else {
                let available = hub.pin_available_guarded(&t.repo, pin, || watch.target(t).is_ok());
                watch.target(t)?;
                match available {
                    Ok(present) => notice.pin_available = Some(present),
                    Err(Error::Cancelled) => return Err(Fault::Cancelled),
                    Err(_) => notice.uncertain = true,
                }
            }
        }
        record(c, &mut notice)?;
        rows.push(notice)
    }
    Ok(rows)
}
#[cfg(any(test, feature = "https"))]
fn record(c: &mut Catalogue, n: &mut SourceNotice) -> Result<()> {
    if n.uncertain {
        return Ok(());
    }
    n.changed = false;
    let key = digest(&n.target)?;
    let value = digest(n)?;
    if c.source_state
        .insert(key, value.clone())
        .is_some_and(|old| old != value)
    {
        n.changed = true;
        c.notices.push(n.clone());
        if c.notices.len() > 512 {
            c.notices.remove(0);
        }
    }
    Ok(())
}
#[test]
fn transitions() -> Result<()> {
    let mut c = Catalogue::default();
    let mut n = SourceNotice {
        target: SourceTarget {
            repo: "maker/demo".into(),
            pin: None,
        },
        revision: None,
        licence: None,
        restricted: true,
        pin_available: None,
        uncertain: false,
        changed: false,
    };
    record(&mut c, &mut n)?;
    n.restricted = false;
    n.uncertain = true;
    record(&mut c, &mut n)?;
    assert!(c.notices.is_empty());
    n.uncertain = false;
    record(&mut c, &mut n)?;
    assert!(n.changed);
    record(&mut c, &mut n)?;
    assert!(!n.changed);
    n.restricted = true;
    record(&mut c, &mut n)?;
    assert_eq!(c.notices.len(), 2);
    Ok(())
}

impl Context {
    pub(super) fn alert_scope(
        &self,
        c: &Catalogue,
        targets: Option<&[SourceTarget]>,
    ) -> Result<(Uuid, String)> {
        let v = self.open()?;
        let entry = c
            .drives
            .get(&v.id.to_string())
            .ok_or(Fault::UnknownIdentity)?;
        if let Some(list) = targets {
            if !cfg!(feature = "https") {
                return Err(Fault::Unsupported);
            }
            if entry.descriptor.as_deref() != Some(v.descriptor_digest())
                || entry.key != v.public_key
                || Path::new(&entry.path) != self.vault
                || self.source_targets()? != list
            {
                return Err(Fault::Changed);
            }
            v.unchanged()?;
        }
        Ok((
            v.id,
            digest(&(v.id, v.descriptor_digest(), &entry.path, targets))?,
        ))
    }

    /// Only the foreground dashboard and explicit open action may call this.
    /// The private writer lock serialises attempts with revocation. Persist the
    /// attempt before DNS so a crash or failed request cannot trigger a retry.
    pub fn opening_alerts(&self) -> Result<Vec<SourceNotice>> {
        #[cfg(feature = "https")]
        if !self.offline {
            let Some(local) = self.local(false)? else {
                return Ok(vec![]);
            };
            if read_catalogue(&local)?.source_alerts.is_empty() {
                return Ok(vec![]);
            }
            let host = local.local_id(false)?;
            let lock = local.lock(host)?;
            let mut watch = Watch::new(self, &local, &lock, host, None)?;
            let mut c = read_catalogue(&local)?;
            let id = self.open()?.id.to_string();
            let Some(grant) = c.source_alerts.get(&id) else {
                return Ok(vec![]);
            };
            let now = Timestamp::now().as_second();
            if c.alert_attempts
                .get(&id)
                .is_some_and(|last| now.saturating_sub(*last) < 86400)
            {
                return Ok(vec![]);
            }
            let targets = self.source_targets()?;
            let (vault, scope) = self.alert_scope(&c, Some(&targets))?;
            if vault.to_string() != id || &scope != grant {
                return Err(Fault::Changed);
            }
            watch.bind(&targets)?;
            c.alert_attempts.insert(id, now);
            watch.save(&c)?;
            let rows = check(&targets, &mut c, &watch)?;
            watch.save(&c)?;
            return Ok(rows
                .into_iter()
                .filter(|r| r.changed || r.uncertain)
                .collect());
        }
        Ok(vec![])
    }
}
