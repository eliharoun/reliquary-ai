use rlq_vault::{
    disk::Inventory,
    fsx::{Directory, Failure},
    records,
};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};
const BAD: Failure = Failure(io::ErrorKind::InvalidData);
type Result<T> = std::result::Result<T, Failure>;
fn ensure(b: bool) -> Result<()> {
    if b { Ok(()) } else { Err(BAD) }
}
fn ollama(root: &Directory, item: &str) -> Result<Inventory> {
    ensure(item.starts_with("manifests/") || item.starts_with("manifests-v2/"))?;
    let mut raw = Vec::new();
    root.read_path(item)?
        .take((4 << 20) + 1)
        .read_to_end(&mut raw)?;
    ensure(raw.len() <= 4 << 20)?;
    let doc = records::parse(&raw).map_err(|_| BAD)?;
    ensure(doc.get("schemaVersion").and_then(|v| v.as_u64()) == Some(2))?;
    let layers = doc.get("layers").and_then(|v| v.as_array()).ok_or(BAD)?;
    ensure(layers.len() <= 4096)?;
    let mut model = false;
    let mut mapping = BTreeMap::from([("manifest.json".to_string(), item.to_owned())]);
    let mut expected = vec![];
    for layer in std::iter::once(doc.get("config").ok_or(BAD)?).chain(layers) {
        let media = layer.get("mediaType").and_then(|v| v.as_str()).ok_or(BAD)?;
        model |= media == "application/vnd.ollama.image.model";
        let hash = layer
            .get("digest")
            .and_then(|v| v.as_str())
            .and_then(|s| s.strip_prefix("sha256:"))
            .ok_or(BAD)?;
        ensure(
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        )?;
        let name = format!("blobs/sha256-{hash}");
        mapping.insert(name.clone(), name.clone());
        expected.push((
            name,
            hash,
            layer.get("size").and_then(|v| v.as_u64()).ok_or(BAD)?,
        ));
    }
    ensure(model)?;
    let inv = Inventory::selected(root, "ollama", mapping)?;
    ensure(
        records::hex_digest(inv.files.get("manifest.json").ok_or(BAD)?.1) == records::digest(&raw),
    )?;
    for (name, hash, len) in expected {
        let (stamp, digest) = inv.files.get(&name).ok_or(BAD)?;
        ensure(stamp.len == len && records::hex_digest(*digest) == hash)?;
    }
    Ok(inv)
}
pub fn inventory(root: &Directory, kind: &str, item: Option<&str>) -> Result<Inventory> {
    match (kind, item) {
        ("folder", None) => Inventory::scan(root),
        ("lmstudio", None) => {
            let inv = Inventory::scan(root)?;
            let mut weights = false;
            for path in inv.files.keys() {
                if path.ends_with(".gguf") {
                    rlq_model::gguf(root.read_path(path)?).map_err(|_| BAD)?;
                    weights = true;
                }
                if path.ends_with(".safetensors") {
                    rlq_model::safetensors(root.read_path(path)?).map_err(|_| BAD)?;
                    weights = true;
                }
            }
            ensure(weights)?;
            Inventory::selected(
                root,
                kind,
                inv.files.keys().map(|n| (n.clone(), n.clone())).collect(),
            )
        }
        ("ollama", Some(name)) => ollama(root, name),
        ("hf_cache", Some(commit)) => {
            use sha1::{Digest, Sha1};
            let map = root.snapshot_objects(commit)?;
            let inv = Inventory::selected(root, kind, map.clone())?;
            for (path, origin) in &map {
                if let Some(id) = origin.strip_prefix("blobs/") {
                    let (stamp, hash) = inv.files.get(path).ok_or(BAD)?;
                    if id.len() == 64 {
                        ensure(records::hex_digest(*hash) == id)?;
                    } else {
                        let mut file = root.read_path(origin)?;
                        let mut h = Sha1::new();
                        h.update(format!("blob {}\0", stamp.len));
                        let mut buf = [0; 65536];
                        loop {
                            let n = file.read(&mut buf)?;
                            if n == 0 {
                                break;
                            }
                            h.update(buf.get(..n).ok_or(BAD)?);
                        }
                        ensure(
                            h.finalize()
                                .iter()
                                .map(|b| format!("{b:02x}"))
                                .collect::<Vec<_>>()
                                .concat()
                                == id,
                        )?;
                    }
                }
            }
            ensure(map == root.snapshot_objects(commit)?)?;
            Ok(inv)
        }
        _ => Err(BAD),
    }
}
