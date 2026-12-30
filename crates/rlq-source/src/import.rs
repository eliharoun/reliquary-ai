mod hint;
pub use hint::{ollama_receipt_path, ollama_weight_hint};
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
    observe_weight(root, kind, item, digest)?.checked_match(root)
}

/// Hold the inspected file set until all other checks finish.
pub struct WeightObservation {
    inventory: Inventory,
    matched: bool,
    compared_sha256: Option<String>,
}

impl WeightObservation {
    /// Digest actually observed for a sole LM Studio GGUF weight, including
    /// mismatches. Always call checked_match before using this snapshot.
    pub fn compared_sha256(&self) -> Option<&str> {
        self.compared_sha256.as_deref()
    }

    pub fn checked_match(&self, root: &Directory) -> Result<bool> {
        self.inventory.verify_source(root)?;
        root.verify()?;
        Ok(self.matched)
    }
}

pub fn observe_weight(
    root: &Directory,
    kind: &str,
    item: Option<&str>,
    digest: &str,
) -> Result<WeightObservation> {
    match (kind, item) {
        ("ollama", Some(item)) => {
            let (inventory, models) = ollama(root, item)?;
            Ok(WeightObservation {
                inventory,
                matched: matches!(models.as_slice(),[one] if one==digest),
                compared_sha256: None,
            })
        }
        ("lmstudio", None) => {
            let inv = inventory(root, kind, None)?;
            let mut files = inv
                .files
                .iter()
                .filter(|(path, _)| rlq_model::role(path, None) == rlq_model::Role::Weights);
            let compared_sha256 = match (files.next(), files.next()) {
                (Some((path, (_, sum))), None) if path.to_ascii_lowercase().ends_with(".gguf") => {
                    Some(records::hex_digest(*sum))
                }
                _ => None,
            };
            Ok(WeightObservation {
                inventory: inv,
                matched: compared_sha256.as_deref() == Some(digest),
                compared_sha256,
            })
        }
        _ => Err(BAD),
    }
}
fn git_blob(file: &mut dyn Read, size: u64, id: &str) -> Result<[u8; 32]> {
    let evidence = crate::Evidence::Git1(id.into());
    let mut hashes = crate::FileDigests::new(size, &evidence);
    let mut remaining = size;
    let mut buf = [0; 65536];
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        let chunk = buf.get_mut(..n).ok_or(BAD)?;
        file.read_exact(chunk)?;
        hashes.update(chunk);
        remaining -= n as u64;
    }
    ensure(file.read(&mut [0])? == 0)?;
    hashes.finish_bytes().map_err(|_| BAD)
}

pub fn inventory(root: &Directory, kind: &str, item: Option<&str>) -> Result<Inventory> {
    match (kind, item) {
        ("folder", None) => Inventory::scan(root),
        ("folder-chat", None) => Inventory::scan_chat(root),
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
        ("hf_cache", Some(commit)) => Inventory::cached_snapshot(root, commit, git_blob),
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
fn lmstudio_reports_only_the_single_compared_weight() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = uuid::Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    // One F32 tensor, no metadata.
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.push(b'x');
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.resize(bytes.len().next_multiple_of(32) + 4, 0);
    root.put_new("model.GGUF", &bytes)?;
    root.put_new("README.md", b"card")?;
    let digest = records::digest(&bytes);
    let observe = |expected| observe_weight(&root, "lmstudio", None, expected);
    let matching = observe(&digest)?;
    let wrong = records::digest(b"card");
    let mismatch = observe(&wrong)?;
    assert!(matching.checked_match(&root)?);
    assert!(!mismatch.checked_match(&root)?);
    for comparison in [&matching, &mismatch] {
        assert_eq!(comparison.compared_sha256(), Some(digest.as_str()));
    }
    root.put_new("second.gguf", &bytes)?;
    assert!(matching.checked_match(&root).is_err());
    assert!(mismatch.checked_match(&root).is_err());
    let ambiguous = observe(&digest)?;
    assert!(!ambiguous.checked_match(&root)?);
    assert_eq!(ambiguous.compared_sha256(), None);
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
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
    let review = observe_weight(&root, "ollama", Some("manifests/latest"), &weight)?;
    assert!(review.checked_match(&root)?);
    assert_eq!(review.compared_sha256(), None);
    let other = observe_weight(&root, "ollama", Some("manifests/latest"), &config)?;
    assert!(!other.checked_match(&root)?);
    assert_eq!(other.compared_sha256(), None);
    // A byte-identical replacement after hashing must invalidate the comparison.
    let path = tmp.join(&name).join("manifests/latest");
    std::fs::rename(&path, path.with_file_name("prior"))?;
    manifest.put_new("latest", &raw)?;
    assert!(review.checked_match(&root).is_err());
    let refreshed = observe_weight(&root, "ollama", Some("manifests/latest"), &weight)?;
    let blob = tmp
        .join(&name)
        .join("blobs")
        .join(format!("sha256-{weight}"));
    std::fs::rename(&blob, blob.with_file_name("previous"))?;
    blobs.put_new(&format!("sha256-{weight}"), b"weight")?;
    assert!(refreshed.checked_match(&root).is_err());
    std::fs::remove_dir_all(tmp.join(name))?;
    Ok(())
}

#[test]
fn hf_snapshot_must_still_select_the_approved_blobs_at_publication() -> Result<()> {
    use rlq_vault::{
        disk::{TransferStep, archive_tracked},
        layout::Vault,
    };
    use std::{fs, os::unix::fs::symlink};
    let temp = std::env::temp_dir().canonicalize()?;
    let name = format!(
        "rlq-cache-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| BAD)?
            .as_nanos()
    );
    let root = Directory::absolute(&temp)?.mkdir(&name)?;
    let path = temp.join(name);
    let local = root.mkdir("home")?;
    let host = local.local_id(true)?;
    let vault = Vault::create(
        &root,
        "drive",
        "archive",
        &local.identity_key(true)?,
        b"fixture",
    )?;
    let source = root.mkdir("source")?;
    let blobs = source.mkdir("blobs")?;
    let commit = "a".repeat(40);
    source.mkdir("snapshots")?.mkdir(&commit)?;
    let link = path
        .join("source/snapshots")
        .join(&commit)
        .join("model.bin");
    let hash = records::digest(b"data");
    blobs.put_new(&hash, b"data")?;
    let alternate = records::digest(b"other");
    blobs.put_new(&alternate, b"other")?;
    symlink(format!("../../blobs/{hash}"), &link)?;
    let inv = inventory(&source, "hf_cache", Some(&commit))?;
    let result = archive_tracked(&vault, &local, host, &source, &inv, "test", &|step| {
        if matches!(step, TransferStep::Publish) {
            fs::remove_file(&link)?;
            symlink(format!("../../blobs/{alternate}"), &link)?;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert!(vault.models.entries()?.is_empty());
    assert_eq!(fs::read(&link)?, b"other");
    assert_eq!(fs::read(path.join("source/blobs").join(&hash))?, b"data");
    fs::remove_file(&link)?;
    symlink(format!("../../blobs/{hash}"), &link)?;
    rlq_vault::disk::archive(&vault, &local, host, &source, &inv, "test")?;
    let snap = link.parent().ok_or(BAD)?;
    let result = archive_tracked(&vault, &local, host, &source, &inv, "test", &|step| {
        if matches!(step, TransferStep::Publish) {
            fs::rename(snap, path.join("held"))?;
            fs::create_dir(snap)?;
            symlink(format!("../../blobs/{hash}"), &link)?;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&link)?, b"data");
    fs::remove_dir_all(path)?;
    Ok(())
}

#[test]
fn git_cache_checks_identity_and_exact_length() -> Result<()> {
    let id = "6320cd248dd8aeaab759d5871f8781b5c0505172";
    let check = |mut bytes: &[u8], size| git_blob(&mut bytes, size, id);
    assert_eq!(
        records::hex_digest(check(b"data", 4)?),
        records::digest(b"data")
    );
    assert!(check(b"oops", 4).is_err());
    assert!(check(b"data", 3).is_err());
    assert!(check(b"data", 5).is_err());
    Ok(())
}
