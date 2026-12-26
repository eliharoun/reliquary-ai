use super::*;
use std::collections::BTreeSet;

pub(super) fn validate(repo: &str) -> Result<()> {
    let atom = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if !repo
        .split_once('/')
        .is_some_and(|(a, b)| atom(a) && atom(b))
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}
impl Context {
    pub fn source_targets(&self) -> Result<Vec<SourceTarget>> {
        let mut all = BTreeSet::new();
        for repo in self.catalogue()?.wishes {
            validate(&repo)?;
            all.insert(SourceTarget { repo, pin: None });
        }
        let v = self.open()?;
        for m in self.list()? {
            if !m.confirmed {
                continue;
            }
            let (group, leaf) = m.location.split_once('/').ok_or(Fault::Damage)?;
            let (r, _) = disk::metadata(&v, &v.models.child(group)?.child(leaf)?)?;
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
                all.insert(SourceTarget {
                    repo: repo.into(),
                    pin: Some(pin.into()),
                });
            }
        }
        if all.is_empty() || all.len() > 128 {
            return Err(Fault::Invalid);
        }
        Ok(all.into_iter().collect())
    }
}
#[cfg(feature = "https")]
pub(super) fn check(targets: &[SourceTarget], c: &mut Catalogue) -> Result<Vec<SourceNotice>> {
    use rlq_source::{Error, hub::Hub};
    let hub = Hub::new(false).map_err(crate::remote::fault)?;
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
        match hub.resolve(&t.repo, "main") {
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
            if Some(pin) == notice.revision.as_ref() || hub.resolve(&t.repo, pin).is_ok() {
                notice.pin_available = Some(true)
            } else {
                notice.uncertain = true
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
            let _lock = local.lock(local.local_id(false)?)?;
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
            let persist = |state: &Catalogue| -> Result<()> {
                let raw = serde_json::to_vec(state).map_err(|_| Fault::Invalid)?;
                records::parse(&raw).map_err(|_| Fault::Storage)?;
                local.save_catalogue(&raw)?;
                Ok(())
            };
            c.alert_attempts.insert(id, now);
            persist(&c)?;
            let rows = check(&targets, &mut c)?;
            persist(&c)?;
            return Ok(rows
                .into_iter()
                .filter(|r| r.changed || r.uncertain)
                .collect());
        }
        Ok(vec![])
    }
}
