use crate::contract::*;
use jiff::Timestamp;
use rlq_vault::{
    disk::{self, Check},
    fsx::{Directory, Failure},
    layout::Vault,
    records::{self, Manifest},
};
use std::{
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub struct Context {
    pub(crate) home: PathBuf,
    pub(crate) vault: PathBuf,
    offline: bool,
}
fn parent(path: &Path) -> Result<(Directory, &str)> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::Invalid)?;
    if !rlq_vault::paths::component(name) {
        return Err(Fault::Invalid);
    }
    Ok((
        Directory::absolute(path.parent().ok_or(Fault::Invalid)?)?,
        name,
    ))
}
fn optional<T>(value: std::result::Result<T, Failure>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(Failure(ErrorKind::NotFound)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn host_path(path: PathBuf) -> Result<PathBuf> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(Fault::Invalid);
    }
    Ok(path)
}
fn info(
    dir: &Directory,
    vault: &Vault,
    local: Option<&Directory>,
    location: String,
) -> Result<Model> {
    let mut raw = Vec::new();
    dir.read("model.json")?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| Fault::Storage)?;
    let mut sig = String::new();
    dir.read("model.json.sig")?
        .take(89)
        .read_to_string(&mut sig)
        .map_err(|_| Fault::Storage)?;
    let pin = records::authenticate(
        vault.id,
        &records::public(&vault.public_key).map_err(|_| Fault::Damage)?,
        &raw,
        &sig,
    )
    .map_err(|_| Fault::Damage)?;
    let confirmed = match local {
        Some(local) => match local.pin(vault.id, pin.model)? {
            Some(known) => {
                pin.compare(Some(&known)).map_err(|_| Fault::Damage)?;
                true
            }
            None => false,
        },
        None => false,
    };
    let manifest = Manifest::read(&raw).map_err(|_| Fault::Damage)?;
    let name = manifest
        .data
        .get("slug")
        .and_then(|v| v.as_str())
        .ok_or(Fault::Damage)?
        .to_string();
    let total_bytes = manifest
        .data
        .get("total_bytes")
        .and_then(|v| v.as_u64())
        .ok_or(Fault::Damage)?;
    Ok(Model {
        id: pin.model.to_string(),
        content_id: pin.content,
        name,
        location,
        total_bytes,
        confirmed,
    })
}
impl Context {
    pub fn new(home: PathBuf, vault: PathBuf, offline: bool) -> Result<Self> {
        let home = host_path(home)?;
        let vault = host_path(vault)?;
        if home.starts_with(&vault) || vault.starts_with(&home) {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            home,
            vault,
            offline,
        })
    }
    fn local(&self, create: bool) -> Result<Option<Directory>> {
        let local = match optional(Directory::absolute(&self.home))? {
            Some(dir) => dir,
            None if create => {
                let (p, name) = parent(&self.home)?;
                p.mkdir(name)?
            }
            None => return Ok(None),
        };
        local.require_local_write()?;
        Ok(Some(local))
    }
    fn open(&self) -> Result<Vault> {
        let v = Vault::open(Directory::absolute(&self.vault)?)?;
        if v.needs_upgrade() {
            return Err(Fault::Unsupported);
        }
        Ok(v)
    }
    pub fn list(&self) -> Result<Vec<Model>> {
        let v = self.open()?;
        let local = self.local(false)?;
        let mut out = Vec::new();
        for (name, is_dir) in v.models.entries()? {
            if !is_dir {
                return Err(Fault::Damage);
            }
            let group = v.models.child(&name)?;
            for (leaf, dir) in group.entries()? {
                if !dir {
                    return Err(Fault::Damage);
                }
                out.push(info(
                    &group.child(&leaf)?,
                    &v,
                    local.as_ref(),
                    format!("{name}/{leaf}"),
                )?);
            }
        }
        v.unchanged()?;
        Ok(out)
    }
    fn resolve(&self, selector: &str) -> Result<(Vault, Directory, Model)> {
        let matches = self
            .list()?
            .into_iter()
            .filter(|m| m.id == selector || m.name == selector)
            .collect::<Vec<_>>();
        let mut iter = matches.into_iter();
        let model = iter.next().ok_or(Fault::Missing)?;
        if iter.next().is_some() {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        let (name, leaf) = model.location.split_once('/').ok_or(Fault::Invalid)?;
        let dir = v.models.child(name)?.child(leaf)?;
        Ok((v, dir, model))
    }
    fn scan(&self, selector: &str) -> Result<(Vault, Directory, Model, Check)> {
        let (v, dir, model) = self.resolve(selector)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let check = disk::inspect(&v, &local, &dir)?;
        if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        Ok((v, dir, model, check))
    }
    pub fn inspect(&self, selector: &str) -> Result<Inspection> {
        let (_, _, model, c) = self.scan(selector)?;
        Ok(Inspection {
            model,
            intact: c.intact(),
            damaged_blocks: c.report.damaged_blocks,
            missing_blocks: c.report.deficit,
            altered: c.replicas.contains(&rlq_vault::inspect::Replica::Altered),
            lengths_changed: c.report.lengths_changed,
            repair_blocks_damaged: c.report.damaged_recovery,
        })
    }
    pub fn plan(&self, input: Input) -> Result<Plan> {
        self.build(input, Uuid::now_v7(), Timestamp::now().as_second())
    }
    fn build(&self, input: Input, id: Uuid, now: i64) -> Result<Plan> {
        let (root, vault_id, baseline, peak) = match &input {
            Input::Create { name } => {
                if !rlq_vault::paths::component(name) {
                    return Err(Fault::Invalid);
                }
                let (p, leaf) = parent(&self.vault)?;
                if optional(p.child(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                let key = match self.local(false)? {
                    Some(dir) => optional(dir.identity_key(false))?.map(|k| k.public_key()),
                    None => None,
                };
                (p, None, key.unwrap_or_default(), 65536)
            }
            Input::Check { model } => {
                let (v, dir, _, c) = self.scan(model)?;
                if !c.report.identity_confirmed {
                    return Err(Fault::UnknownIdentity);
                }
                if c.report.deficit != 0
                    || c.report.long_files != 0
                    || c.report.extra
                    || !c.report.sums_match
                {
                    return Err(Fault::Damage);
                }
                let size = c
                    .report
                    .damaged_blocks
                    .checked_mul(69736)
                    .ok_or(Fault::Invalid)?;
                (
                    dir,
                    Some(v.id.to_string()),
                    format!("{}-{}", c.pin.record, c.observation),
                    size,
                )
            }
        };
        let (_, free) = root.available()?;
        if peak.saturating_add(2u64 << 30) > free {
            return Err(Fault::InsufficientSpace);
        }
        let mut p = Plan {
            version: 1,
            plan_id: id.to_string(),
            created_at: now,
            expires_at: now.checked_add(1800).ok_or(Fault::Invalid)?,
            caller: "cli".into(),
            private_context: records::digest(self.home.as_os_str().as_encoded_bytes()),
            input,
            destination: self.vault.to_str().ok_or(Fault::Invalid)?.into(),
            vault_id,
            device: root.identity().device,
            directory: root.identity().inode,
            baseline,
            effect: Effect::Change,
            offline: self.offline,
            network: false,
            execution: false,
            disclosure: false,
            trust_change: false,
            permanent: false,
            download_bytes: 0,
            copy_bytes: 0,
            peak_bytes: peak,
            free_bytes: free,
            files: vec![],
            plan_hash: String::new(),
        };
        p.plan_hash = p.digest()?;
        Ok(p)
    }
    pub fn apply(
        &self,
        input: &Input,
        p: &Plan,
        approval: Approval,
        mut events: impl FnMut(Event),
    ) -> Result<Output> {
        let now = Timestamp::now().as_second();
        if p.expires_at <= now || p.created_at > now {
            return Err(Fault::Expired);
        }
        if p.input != *input || p.plan_hash != p.digest()? || approval.hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let current = self.build(input.clone(), id, p.created_at)?;
        if current.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        let local = self.local(true)?.ok_or(Fault::Storage)?;
        let host = local.local_id(true)?;
        let _lock = local.lock(host)?;
        let key = format!("{}.receipt", p.plan_id);
        if optional(local.read(&key))?.is_some() {
            return Err(Fault::Replay);
        }
        if self.build(input.clone(), id, p.created_at)?.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        if Timestamp::now().as_second() >= p.expires_at {
            return Err(Fault::Expired);
        }
        local.put_new(&key, p.plan_hash.as_bytes())?;
        let event = |seq, phase: &str| Event {
            operation_id: p.plan_id.clone(),
            sequence: seq,
            phase: phase.into(),
            message_key: phase.into(),
        };
        events(event(1, "started"));
        let (vault_id, model_id) = match input {
            Input::Create { name } => {
                let (parent, leaf) = parent(&self.vault)?;
                if (parent.identity().device, parent.identity().inode) != (p.device, p.directory) {
                    return Err(Fault::Changed);
                }
                let identity = local.identity_key(true)?;
                if !p.baseline.is_empty() && p.baseline != identity.public_key() {
                    return Err(Fault::Changed);
                }
                let text = crate::english(crate::Message::Start).ok_or(Fault::Invalid)?;
                let v = Vault::create(&parent, leaf, name, &identity, text.as_bytes())?;
                (v.id, None)
            }
            Input::Check { model } => {
                let (v, dir, m, c) = self.scan(model)?;
                if p.baseline != format!("{}-{}", c.pin.record, c.observation) {
                    return Err(Fault::Changed);
                }
                disk::repair(&v, &local, host, &dir, &c)?;
                (v.id, Some(m.id))
            }
        };
        events(event(2, "finished"));
        Ok(Output {
            operation_id: p.plan_id.clone(),
            vault_id: vault_id.to_string(),
            model_id,
        })
    }
}
