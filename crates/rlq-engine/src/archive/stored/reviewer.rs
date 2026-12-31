//! Validate a signed distribution before it reaches a vault. This report
//! does not feed the approval tables, loader, or installation paths.
use super::*;
use serde_json::json;
use std::path::Path;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    release: String,
    commit: String,
    verify_key: String,
    selection: String,
}

/// Review a selected signed release using an independently supplied key and
/// commit. No host profile, staging space, installation or execution is needed.
pub fn review_runtime_set(path: &Path, request: &[u8]) -> Result<Vec<u8>, Failure> {
    review(path, request, || Ok(()))
}

fn review(
    path: &Path,
    request: &[u8],
    before_return: impl FnOnce() -> Result<(), Failure>,
) -> Result<Vec<u8>, Failure> {
    if request.len() > 4096 {
        return Err(Payload);
    }
    let Request {
        release,
        commit,
        verify_key,
        selection,
    } = serde_json::from_value(records::parse(request).map_err(|_| Payload)?)
        .map_err(|_| Payload)?;
    if !crate::release::stable_tag(&release) || !crate::release::hex(&commit, 40) {
        return Err(Payload);
    }
    let key = records::public(&verify_key).map_err(|_| Authentication)?;
    let (all, only) = match selection.as_str() {
        "standard" => (false, None),
        "extended" => (true, None),
        id => (false, Some(id)),
    };
    let root = Directory::absolute(path)?;
    let set = FetchSet::review(&root, &release, &verify_key, all, only)?;
    if set.commit != commit {
        return Err(Payload);
    }

    // Bind every selected file before decompressing even the source archive.
    let mut inputs = Vec::new();
    for item in &set.archives {
        let child;
        let dir = if let Some(id) = &item.target {
            child = root.child(id)?;
            &child
        } else {
            &root
        };
        inputs.push(set::BundleInput::capture(
            dir,
            item.target.as_deref(),
            &item.name,
        )?);
    }
    set.verify_records(&root, &verify_key)?;
    let source = SourcePlan::review(&root, &release, &verify_key)?;
    let evidence = source.evidence();
    if evidence.commit != commit {
        return Err(Payload);
    }
    let mut targets = Vec::new();
    for item in &set.archives {
        let Some(target) = &item.target else { continue };
        let [(_, raw), _] = item.records();
        let m: Manifest = serde_json::from_value(records::parse(raw).map_err(|_| Payload)?)
            .map_err(|_| Payload)?;
        let inv = m.inventory(&release, target)?;
        let dir = root.child(target)?;
        let stamp = Stamp::read(&dir.read(&m.asset)?)?;
        if stamp.len != m.asset_bytes || m.commit != commit {
            return Err(Payload);
        }
        let mut scan = dependencies::Stream::new(&m)?;
        stage::audit_asset(&dir, &m, &inv, stamp, |path, bytes| scan.block(path, bytes))?;
        let summary = scan.finish(&inv)?;
        dir.verify()?;
        let server = m.files.iter().find(|f| matches!(f.role, Role::Server));
        let quantizer = m.files.iter().find(|f| matches!(f.role, Role::Quantizer));
        // Only the CPU targets have a matching host resolution policy.
        // A foreign archive can describe its imports but cannot test them here.
        let linux_server_imports = (summary.server_startup_bytes.is_some()
            && matches!(target.as_str(), "linux-x64-cpu" | "linux-arm64-cpu"))
        .then_some(&summary.required_system);
        #[cfg(target_os = "linux")]
        let native_loader_resolved = linux_server_imports
            .filter(|_| {
                crate::supervision::strict_target(("linux", std::env::consts::ARCH))
                    .is_some_and(|(native, _)| native == target)
            })
            .map(|names| crate::supervision::system_compatible(target, names));
        #[cfg(not(target_os = "linux"))]
        let native_loader_resolved: Option<bool> = None;
        targets.push(json!({
            "linux_server_imports": linux_server_imports,
            "native_loader_resolved": native_loader_resolved,
            "target": target, "minimum_os": m.minimum_os,
            "manifest_sha256": records::digest(raw),
            "asset_sha256": m.asset_sha256, "asset_bytes": m.asset_bytes,
            "publisher_digest": m.publisher_sha256.is_some(),
            "server_sha256": server.map(|f| &f.sha256),
            "quantizer_sha256": quantizer.map(|f| &f.sha256),
            "static_dependencies": summary.static_dependencies,
            "server_startup_bytes": summary.server_startup_bytes,
            "quantizer_startup_bytes": summary.quantizer_startup_bytes,
            "library_count": m.files.iter().filter(|f| matches!(f.role,Role::Library)).count(),
        }));
    }
    let bytes = serde_json::to_vec(&json!({
        "release": release, "commit": commit, "signer_sha256": records::digest(key.as_bytes()),
        "source": {
            "manifest_sha256": evidence.manifest_sha256, "asset_bytes": evidence.asset_bytes,
            "asset_sha256": evidence.asset_sha256, "publisher_digest": evidence.publisher_digest,
        },
        "targets": targets, "execution": false,
    }))
    .map_err(|_| Payload)?;
    before_return()?;
    source.current()?;
    set.verify_records(&root, &verify_key)?;
    for input in inputs {
        input.verify(&root)?;
    }
    if Directory::absolute(path)?.identity() != root.identity() {
        return Err(Payload);
    }
    Ok(bytes)
}
