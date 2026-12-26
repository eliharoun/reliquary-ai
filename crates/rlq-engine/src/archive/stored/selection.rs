//! Select by numeric release for one native backend. A pin never falls
//! through to another release. Authentication failures stop the search.
use super::*;
use crate::release::{Candidate, stable_tag};

fn number(text: &str) -> Option<[u32; 4]> {
    let mut result = [0; 4];
    for (i, part) in text.split('.').enumerate() {
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *result.get_mut(i)? = part.parse().ok()?;
    }
    Some(result)
}

pub fn select(
    versions: &Directory,
    target: &str,
    os: &str,
    key: &str,
    pin: Option<&str>,
) -> Result<Option<Candidate>, Failure> {
    let host = number(os).ok_or(Payload)?;
    let signer = records::digest(records::public(key).map_err(|_| Authentication)?.as_bytes());
    if pin.is_some_and(|v| !stable_tag(v)) {
        return Err(Payload);
    }
    let entries = versions.entries()?;
    if entries.len() > 1024 {
        return Err(Payload);
    }
    let mut ordered = Vec::new();
    for (tag, dir) in &entries {
        if !dir || !stable_tag(tag) {
            return Err(Payload);
        }
        if pin.is_none_or(|p| p == tag) {
            ordered.push((
                number(tag.strip_prefix('v').ok_or(Payload)?).ok_or(Payload)?,
                tag,
            ));
        }
    }
    ordered.sort_unstable();
    let mut result = None;
    for (_, version) in ordered.into_iter().rev() {
        let root = versions.child(version)?;
        let inventory = root.entries()?;
        if !inventory.iter().any(|(name, _)| name == target) {
            continue;
        }
        root.require_local_write()?;
        let dir = root.child(target)?;
        dir.require_local_write()?;
        for file in ["engine.json", "engine.json.sig"] {
            dir.require_private_data(file)?;
        }
        let item = checked(&dir, version, target, key)?;
        let info = item.evidence;
        if !info.recovery_verified
            || closure(&dir.child("payload")?, "", &item.inv, true)? != item.inv.files.len()
        {
            return Err(Payload);
        }
        let source = verify_source(&root, version, key)?;
        if source.commit != info.commit || root.entries()? != inventory {
            return Err(Payload);
        }
        dir.verify()?;
        root.verify()?;
        if number(&info.minimum_os).ok_or(Payload)? > host
            || info.static_dependencies != DependencyStatus::Matched
        {
            continue;
        }
        result = Some(Candidate {
            version: version.clone(),
            commit: info.commit,
            target: info.target,
            minimum_os: info.minimum_os,
            signer,
            manifest_sha256: info.manifest_sha256,
            source_manifest_sha256: source.manifest_sha256,
            pinned: pin.is_some(),
            loader_verified: false,
            launch_authorized: false,
        });
        break;
    }
    if entries != versions.entries()? {
        return Err(Payload);
    }
    versions.verify()?;
    Ok(result)
}

#[cfg(test)]
#[test]
fn numeric_os_and_release_order() {
    assert!(number("13.10") > number("13.9.9"));
    assert_eq!(number("13.3"), number("13.3.0"));
    for bad in ["", "1.2.3.4.5", "1.2-rc1", "1..2", "13.+1", "4294967296"] {
        assert!(number(bad).is_none());
    }
}
