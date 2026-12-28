//! Connected metadata only. No local profile, trust decisions or payload reads.
use super::*;

#[derive(PartialEq, Eq)]
pub struct ListedRecord {
    pub pin: Pin,
    pub slug: String,
    pub bytes: u64,
    pub location: String,
}

pub fn inventory_unconfirmed(path: &std::path::Path) -> Result<(String, Vec<ListedRecord>)> {
    let root = Directory::absolute(path)?;
    let control = root.child(".reliquary")?;
    let models = root.child("models")?;
    let descriptor = control.read("vault.json")?;
    let stamp = Stamp::read(&descriptor)?;
    let raw = crate::proof::read_bounded(&descriptor, stamp, 65536)?;
    let vault = records::vault(&raw).map_err(|fault| match fault {
        records::Fault::Incompatible => Failure::io(io::ErrorKind::Unsupported),
        _ => BAD,
    })?;
    let field = |name: &str| vault.get(name).and_then(|v| v.as_str()).ok_or(BAD);
    let id = records::id(field("vault_id")?).map_err(|_| BAD)?;
    let key = field("public_key")?;
    let signer = records::digest(records::public(key).map_err(|_| BAD)?.as_bytes());
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    let groups = models.entries()?;
    for (name, folder) in &groups {
        ensure(*folder)?;
        let group = models.child(name)?;
        let leaves = group.entries()?;
        for (leaf, is_dir) in &leaves {
            ensure(*is_dir && out.len() < 100_000)?;
            let dir = group.child(leaf)?;
            let before = observations(&dir)?;
            let (reference, replicas) = read_reference(&dir, id, key, None)?;
            ensure(!replicas.contains(&Replica::Altered) && ids.insert(reference.pin().model))?;
            let manifest = &reference.manifest().data;
            let slug = manifest.get("slug").and_then(|v| v.as_str()).ok_or(BAD)?;
            let bytes = manifest
                .get("total_bytes")
                .and_then(|v| v.as_u64())
                .ok_or(BAD)?;
            let current = group.child(leaf)?;
            ensure(current.identity() == dir.identity() && observations(&current)? == before)?;
            out.push(ListedRecord {
                pin: reference.pin().clone(),
                slug: slug.into(),
                bytes,
                location: format!("{name}/{leaf}"),
            });
        }
        let current = models.child(name)?;
        ensure(current.identity() == group.identity() && current.entries()? == leaves)?;
    }
    let current = Directory::absolute(path)?;
    let now = current.child(".reliquary")?;
    let tree = current.child("models")?;
    ensure(
        current.identity() == root.identity()
            && now.identity() == control.identity()
            && tree.identity() == models.identity()
            && tree.entries()? == groups
            && Stamp::read(&descriptor)? == stamp
            && Stamp::read(&now.read("vault.json")?)? == stamp
            && limited(&now, "vault.json", 65536)?.as_ref() == Some(&raw),
    )?;
    Ok((signer, out))
}
