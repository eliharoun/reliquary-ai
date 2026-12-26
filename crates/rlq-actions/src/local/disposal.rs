//! A receipt can reconcile a rename. It never authorises a new unlink.
use super::*;

pub(super) fn persist(local: &Directory, c: &Catalogue) -> Result<()> {
    let raw = serde_json::to_vec(c).map_err(|_| Fault::Invalid)?;
    records::parse(&raw).map_err(|_| Fault::Storage)?;
    local.save_catalogue(&raw)?;
    Ok(())
}

pub(super) fn prepare(
    local: &Directory,
    c: &mut Catalogue,
    v: &Vault,
    p: &Plan,
    entry: &Deletion,
    target: &disk::Disposal,
) -> Result<()> {
    let key = v.id.to_string();
    let known = c.drives.get(&key).ok_or(Fault::UnknownIdentity)?;
    if known.descriptor.as_deref() != Some(v.descriptor_digest())
        || known.key != v.public_key
        || c.pending.contains_key(&key)
        || c.retiring.contains_key(&key)
    {
        return Err(Fault::Changed);
    }
    let op = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
    let ticket = target.ticket(v, op, &p.plan_hash, &local.identity_key(false)?)?;
    if c.model_removals
        .insert(
            format!("{key}/{}", entry.model.id),
            (p.plan_hash.clone(), ticket),
        )
        .is_some()
    {
        return Err(Fault::Changed);
    }
    let obj = target.identity();
    c.retiring.insert(
        key,
        PendingDisposal {
            operation: p.plan_id.clone(),
            approval: p.plan_hash.clone(),
            model: entry.model.clone(),
            trash_leaf: target.trash_leaf(),
            observation: entry.observation.clone(),
            device: obj.device,
            inode: obj.inode,
        },
    );
    persist(local, c)
}

pub(super) fn retire(c: &mut Catalogue, key: &str) -> Result<()> {
    let p = c.retiring.remove(key).ok_or(Fault::Changed)?;
    if let Some(leaf) = p.trash_leaf {
        let index = c
            .trash
            .iter()
            .position(|item| {
                item.vault == key
                    && item.leaf == leaf
                    && item.original == p.model
                    && item.observation == p.observation
            })
            .ok_or(Fault::Changed)?;
        c.trash.remove(index);
    } else {
        c.drives
            .get_mut(key)
            .ok_or(Fault::Changed)?
            .models
            .retain(|m| m.id != p.model.id);
    }
    if c.inverse.get(key).is_some_and(|step| match step {
        Inverse::DefaultVault { .. }
        | Inverse::ChatHistory { .. }
        | Inverse::GatewayPort { .. } => false,
        Inverse::Added { model, .. }
        | Inverse::CopyGoal { model, .. }
        | Inverse::Priority { model, .. } => model == &p.model.id,
    }) {
        c.inverse.remove(key);
    }
    c.history.push((
        p.operation,
        format!("delete.staged.{}", p.model.id),
        key.into(),
    ));
    Ok(())
}

pub(super) fn reconcile(
    c: &mut Catalogue,
    v: &Vault,
    local: &Directory,
    path: &Path,
) -> Result<()> {
    let key = v.id.to_string();
    let known = c.drives.get(&key).ok_or(Fault::Changed)?;
    let p = c.retiring.get(&key).ok_or(Fault::Changed)?;
    if c.pending.contains_key(&key)
        || known.descriptor.as_deref() != Some(v.descriptor_digest())
        || known.key != v.public_key
        || Path::new(&known.path) != path
        || !p.model.confirmed
    {
        return Err(Fault::Changed);
    }
    let op = records::id(&p.operation).map_err(|_| Fault::Damage)?;
    let model = records::id(&p.model.id).map_err(|_| Fault::Damage)?;
    let mut receipt = Vec::new();
    local
        .read(&format!("{op}.receipt"))?
        .take(65)
        .read_to_end(&mut receipt)
        .map_err(|_| Fault::Storage)?;
    if receipt.len() != 64 || receipt != p.approval.as_bytes() {
        return Err(Fault::Damage);
    }
    let source = if let Some(leaf) = &p.trash_leaf {
        optional(v.trash.child(leaf))?
    } else {
        let (group, leaf) = p.model.location.split_once('/').ok_or(Fault::Damage)?;
        optional(v.models.child(group)?.child(leaf))?
    };
    let staged = optional(v.staging.child(&format!("delete-{op}-{model}")))?;
    let (dir, moved) = match (source, staged) {
        (Some(d), None) => (d, false),
        (None, Some(d)) => (d, true),
        _ => return Err(Fault::Changed),
    };
    if dir.identity().device != p.device || dir.identity().inode != p.inode {
        return Err(Fault::Changed);
    }
    let scan = disk::inspect(v, local, &dir)?;
    if !scan.intact()
        || scan.pin.model != model
        || scan.pin.content != p.model.content_id
        || scan.observation != p.observation
    {
        return Err(Fault::Damage);
    }
    v.unchanged()?;
    if moved {
        retire(c, &key)?;
    } else {
        c.model_removals.remove(&format!("{key}/{model}"));
        c.retiring.remove(&key);
    }
    Ok(())
}

pub(super) struct Review {
    pub files: Vec<Selection>,
    pub destination: String,
    pub baseline: String,
    pub target: disk::ModelCleanup,
}

pub(super) fn review(v: &Vault, local: &Directory, c: &Catalogue, model: &str) -> Result<Review> {
    let key = v.id.to_string();
    let known = c.drives.get(&key).ok_or(Fault::UnknownIdentity)?;
    if known.key != v.public_key
        || known.descriptor.as_deref() != Some(v.descriptor_digest())
        || c.retiring.contains_key(&key)
        || c.pending.contains_key(&key)
        || known.models.iter().any(|m| m.id == model)
        || c.trash
            .iter()
            .any(|t| t.vault == key && t.original.id == model)
    {
        return Err(Fault::Changed);
    }
    let id = records::id(model).map_err(|_| Fault::Invalid)?;
    let (approval, raw) = c
        .model_removals
        .get(&format!("{key}/{model}"))
        .ok_or(Fault::Missing)?;
    let identity = local.identity_key(false)?;
    let target = disk::ModelCleanup::review(v, id, approval, raw, &identity)?;
    let op = target.operation();
    let mut receipt = Vec::new();
    local
        .read(&format!("{op}.receipt"))?
        .take(65)
        .read_to_end(&mut receipt)
        .map_err(|_| Fault::Storage)?;
    if receipt.len() != 64 || receipt != approval.as_bytes() {
        return Err(Fault::Damage);
    }
    let files = target
        .files()
        .iter()
        .map(|(path, (size, sha256))| Selection {
            path: path.clone(),
            size: *size,
            sha256: sha256.clone(),
        })
        .collect();
    let destination = if target.absent() {
        "RELIQUARY_HOME/drives.json".into()
    } else {
        format!("VAULT/.reliquary/staging/delete-{op}-{model}")
    };
    let baseline = digest(&(target.binding()?, identity.public_key()))?;
    Ok(Review {
        files,
        destination,
        baseline,
        target,
    })
}
