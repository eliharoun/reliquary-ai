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
    home: &Directory,
    target: &str,
    os: &str,
    key: &str,
    pin: Option<&str>,
) -> Result<Option<Candidate>, Failure> {
    Ok(select_files(versions, home, target, os, key, pin)?.map(|(candidate, _)| candidate))
}

pub(crate) fn select_files(
    versions: &Directory,
    home: &Directory,
    target: &str,
    os: &str,
    key: &str,
    pin: Option<&str>,
) -> Result<Option<(Candidate, SelectedCode)>, Failure> {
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
        let info = &item.evidence;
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
        // Review only the chosen version. An invalid private duplicate is
        // an integrity failure and must not select a different runtime.
        let code = SelectedCode::from_checked(&item)?;
        let cache = CachePlan::review_checked(&dir, home, version, key, item)?;
        let info = cache.evidence();
        let cache_copy_bytes = if cache.present() {
            0
        } else {
            cache
                .files()
                .values()
                .try_fold(0u64, |sum, (size, _)| sum.checked_add(*size))
                .ok_or(Payload)?
        };
        dir.verify()?;
        root.verify()?;
        let (unit, free) = home.available()?;
        let session_peak_bytes = code.stage_peak(unit, std::path::Path::new(""))?;
        let local_space_sufficient = cache
            .peak_bytes()
            .checked_add(session_peak_bytes)
            .and_then(|n| n.checked_add(2 << 30))
            .is_some_and(|n| n <= free);
        let candidate = Candidate {
            qualification: crate::release::Qualification::Unqualified,
            capabilities: crate::release::Capabilities::default(),
            server_sha256: code.program().digest.clone(),
            library_count: code.libraries().len(),
            required_library_count: code.required_libraries().count(),
            code_bytes: code.size()?,
            session_peak_bytes,
            local_space_sufficient,
            cache_verified: cache.present(),
            cache_copy_bytes,
            cache_peak_bytes: cache.peak_bytes(),
            cache_space_sufficient: cache.space_sufficient(free),
            version: version.clone(),
            commit: info.commit.clone(),
            target: info.target.clone(),
            minimum_os: info.minimum_os.clone(),
            signer,
            manifest_sha256: info.manifest_sha256.clone(),
            source_manifest_sha256: source.manifest_sha256,
            pinned: pin.is_some(),
            generated_text: false,
            previous_generation: None,
            loader_verified: false,
            launch_authorized: false,
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let candidate = Candidate {
            qualification: crate::supervision::qualification(&candidate),
            #[cfg(feature = "gateway-http")]
            capabilities: crate::supervision::capabilities(&candidate),
            ..candidate
        };
        let code = code.with_cache(cache);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let code = {
            let mut bound = code;
            if candidate.cache_verified {
                bound.review = Some(code::Review {
                    runtime: candidate.clone(),
                    key: key.to_owned(),
                    os: os.to_owned(),
                    versions: versions.identity(),
                });
            }
            bound
        };
        result = Some((candidate, code));
        break;
    }
    // Missing host dependencies or an unsuitable staging mount mean the
    // selected build cannot run here.
    // Do not label the signed archive damaged or try an older release.
    #[cfg(target_os = "linux")]
    if let Some((_, code)) = &result
        && !crate::supervision::session_compatible(home, target, code.required_system())
    {
        result = None;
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
