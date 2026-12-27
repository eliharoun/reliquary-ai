use rlq_vault::{
    disk::Inventory,
    fsx::{Directory, Failure},
    records,
};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);
type Result<T> = std::result::Result<T, Failure>;
fn ensure(b: bool) -> Result<()> {
    if b { Ok(()) } else { Err(BAD) }
}
fn ollama(root: &Directory, item: &str) -> Result<(Inventory, Vec<String>)> {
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
    let mut models = Vec::new();
    let mut mapping = BTreeMap::from([("manifest.json".to_string(), item.to_owned())]);
    let mut expected = vec![];
    for (i, layer) in std::iter::once(doc.get("config").ok_or(BAD)?)
        .chain(layers)
        .enumerate()
    {
        let media = layer.get("mediaType").and_then(|v| v.as_str()).ok_or(BAD)?;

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
        if i > 0 && media == "application/vnd.ollama.image.model" {
            models.push(hash.to_owned());
        }
        let name = format!("blobs/sha256-{hash}");
        mapping.insert(name.clone(), name.clone());
        expected.push((
            name,
            hash,
            layer.get("size").and_then(|v| v.as_u64()).ok_or(BAD)?,
        ));
    }
    ensure(!models.is_empty())?;
    let inv = Inventory::selected(root, "ollama", mapping)?;
    ensure(
        records::hex_digest(inv.files.get("manifest.json").ok_or(BAD)?.1) == records::digest(&raw),
    )?;
    for (name, hash, len) in expected {
        let (stamp, digest) = inv.files.get(&name).ok_or(BAD)?;
        ensure(stamp.len == len && records::hex_digest(*digest) == hash)?;
    }
    Ok((inv, models))
}
/// Verify the provider's exact manifest and sole model weight in one scan.
pub fn verified_ollama_import(
    root: &Directory,
    item: &str,
    weight: &str,
    manifest: &str,
) -> Result<Inventory> {
    let (inv, models) = ollama(root, item)?;
    ensure(
        matches!(models.as_slice(),[one] if one==weight)
            && records::hex_digest(inv.files.get("manifest.json").ok_or(BAD)?.1) == manifest,
    )?;
    Ok(inv)
}

/// Match exactly one model weight. An Ollama config or adapter blob can
/// never substitute for the model, even if its checksum happens to match.
pub fn weight_match(
    root: &Directory,
    kind: &str,
    item: Option<&str>,
    digest: &str,
) -> Result<bool> {
    match (kind, item) {
        ("ollama", Some(item)) => {
            let (_, models) = ollama(root, item)?;
            Ok(matches!(models.as_slice(),[one] if one==digest))
        }
        ("lmstudio", None) => {
            let inv = inventory(root, kind, None)?;
            let mut files = inv
                .files
                .iter()
                .filter(|(path, _)| rlq_model::role(path, None) == rlq_model::Role::Weights);
            let matched = files.next().is_some_and(|(path, (_, sum))| {
                path.to_ascii_lowercase().ends_with(".gguf") && records::hex_digest(*sum) == digest
            });
            Ok(matched && files.next().is_none())
        }
        _ => Err(BAD),
    }
}
pub fn inventory(root: &Directory, kind: &str, item: Option<&str>) -> Result<Inventory> {
    match (kind, item) {
        ("folder", None) => Inventory::scan(root),
        ("lmstudio", None) => {
            let inv = Inventory::scan(root)?;
            inv.validate_provider(root)?;
            let selected = Inventory::selected(
                root,
                kind,
                inv.files.keys().map(|n| (n.clone(), n.clone())).collect(),
            )?;
            ensure(inv.files == selected.files)?;
            Ok(selected)
        }
        ("ollama", Some(name)) => ollama(root, name).map(|(inv, _)| inv),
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

/// Only enumerate the provider's documented hierarchy. A result is an
/// unverified candidate. Opening its bytes requires an explicit selection.
pub fn candidates(root: &Directory, kind: &str) -> Result<Vec<(String, Option<String>)>> {
    type Items = Vec<(String, Option<String>)>;
    fn child(d: &Directory, name: &str) -> Result<Option<Directory>> {
        match d.child(name) {
            Ok(dir) => Ok(Some(dir)),
            Err(Failure(io::ErrorKind::NotFound, ..)) => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn charged(d: &Directory, budget: &mut usize) -> Result<Vec<(String, bool)>> {
        let entries = d.entries()?;
        *budget = budget.checked_sub(entries.len()).ok_or(BAD)?;
        Ok(entries)
    }
    fn manifests(
        d: &Directory,
        prefix: &str,
        depth: u8,
        budget: &mut usize,
        out: &mut Items,
    ) -> Result<()> {
        ensure(depth < 12)?;
        for (name, folder) in charged(d, budget)? {
            let path = format!("{prefix}/{name}");
            if folder {
                manifests(&d.child(&name)?, &path, depth + 1, budget, out)?
            } else {
                out.push((String::new(), Some(path)))
            }
        }
        Ok(())
    }
    fn snapshots(dir: &Directory, prefix: &str, budget: &mut usize, out: &mut Items) -> Result<()> {
        if let Some(d) = child(dir, "snapshots")? {
            for (name, folder) in charged(&d, budget)? {
                if folder && name.len() == 40 && name.bytes().all(|c| c.is_ascii_hexdigit()) {
                    d.child(&name)?.verify()?;
                    out.push((prefix.to_owned(), Some(name)));
                }
            }
        }
        Ok(())
    }
    let mut out = vec![];
    let mut budget = 16384usize;
    match kind {
        "ollama" => {
            for path in ["manifests", "manifests-v2"] {
                if let Some(d) = child(root, path)? {
                    manifests(&d, path, 0, &mut budget, &mut out)?
                }
            }
        }
        "hf_cache" => {
            snapshots(root, "", &mut budget, &mut out)?;
            for (name, folder) in charged(root, &mut budget)? {
                if folder && name.starts_with("models--") {
                    snapshots(&root.child(&name)?, &name, &mut budget, &mut out)?
                }
            }
        }
        "lmstudio" => {
            for (publisher, folder) in charged(root, &mut budget)? {
                if !folder || publisher.starts_with('.') {
                    continue;
                }
                let author = root.child(&publisher)?;
                for (model, is_dir) in charged(&author, &mut budget)? {
                    if is_dir && !model.starts_with('.') {
                        let dir = author.child(&model)?;
                        if charged(&dir, &mut budget)?.iter().any(|(p, d)| {
                            !*d && rlq_model::role(p, None) == rlq_model::Role::Weights
                        }) {
                            out.push((format!("{publisher}/{model}"), None));
                        }
                    }
                }
            }
        }
        _ => return Err(BAD),
    }
    root.verify()?;
    Ok(out)
}

#[test]
fn ollama_import_requires_service_and_disk_agreement() -> Result<()> {
    use serde_json::json;
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = format!("rlq-ollama-import-{}", std::process::id());
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let blobs = root.mkdir("blobs")?;
    let manifest = root.mkdir("manifests")?;
    let weight = records::digest(b"weight");
    let config = records::digest(b"{}");
    blobs.put_new(&format!("sha256-{weight}"), b"weight")?;
    blobs.put_new(&format!("sha256-{config}"), b"{}")?;
    let doc = json!({"schemaVersion":2,
        "config":{"mediaType":"application/vnd.oci.image.config.v1+json","size":2,"digest":format!("sha256:{config}")},
        "layers":[{"mediaType":"application/vnd.ollama.image.model","size":6,"digest":format!("sha256:{weight}")}]});
    let raw = serde_json::to_vec(&doc).map_err(|_| BAD)?;
    manifest.put_new("latest", &raw)?;
    let expected = records::digest(&raw);
    let verify = |sum, digest| verified_ollama_import(&root, "manifests/latest", sum, digest);
    verify(&weight, &expected)?;
    assert!(verify(&config, &expected).is_err());
    assert!(verify(&weight, &weight).is_err());
    let changed = serde_json::to_vec_pretty(&doc).map_err(|_| BAD)?;
    manifest.put_new("changed", &changed)?;
    assert!(verified_ollama_import(&root, "manifests/changed", &weight, &expected).is_err());
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}
