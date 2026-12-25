use crate::contract::*;
use rlq_source::{
    Error, Evidence,
    hub::{Hub, Snapshot},
};

pub fn fault(e: Error) -> Fault {
    match e {
        Error::Restricted => Fault::Restricted,
        Error::Invalid => Fault::Invalid,
        Error::Replan => Fault::Changed,
        Error::Storage => Fault::Storage,
        Error::Restart | Error::Mismatch => Fault::Damage,
        Error::Interrupted | Error::Cancelled | Error::Throttled => Fault::Paused,
        Error::Unavailable => Fault::Offline,
    }
}
pub fn search(term: &str, offline: bool) -> Result<serde_json::Value> {
    let hub = Hub::new(offline).map_err(fault)?;
    let mut out = Vec::new();
    for repo in hub.search(term).map_err(fault)? {
        let uploader = repo.split_once('/').ok_or(Fault::Invalid)?.0;
        match hub.resolve(&repo, "main") {
            Ok(s) => {
                let bytes = s
                    .files
                    .iter()
                    .try_fold(0u64, |n, f| n.checked_add(f.size))
                    .ok_or(Fault::Invalid)?;
                out.push(serde_json::json!({"repo":repo,"uploader":uploader,"creator":null,"licence":s.licence,"bytes":bytes,"revision":s.files.first().map(|f|&f.revision)}));
            }
            Err(Error::Restricted) => {
                out.push(serde_json::json!({"repo":repo,"uploader":uploader,"restricted":true}))
            }
            Err(e) => return Err(fault(e)),
        }
    }
    Ok(serde_json::json!(out))
}

pub fn resolve(input: &Input, offline: bool) -> Result<(Hub, Snapshot, RemotePlan)> {
    let Input::Hub {
        use_hf_token,
        repo,
        revision,
        name,
        include,
        exclude,
    } = input
    else {
        return Err(Fault::Invalid);
    };
    if name.is_empty() || rlq_vault::paths::slug(name) != *name {
        return Err(Fault::Invalid);
    }
    let hub = Hub::new(offline).map_err(fault)?;
    let hub = if *use_hf_token {
        hub.with_env_token().map_err(fault)?
    } else {
        hub
    };
    let mut s = hub.resolve(repo, revision).map_err(fault)?;
    let plan = select(&mut s, include, exclude)?;
    Ok((hub, s, plan))
}

fn filters(patterns: &[String]) -> Result<Vec<(&str, bool)>> {
    if patterns.len() > 128 {
        return Err(Fault::Invalid);
    }
    patterns
        .iter()
        .map(|p| {
            if p.is_empty()
                || p.len() > 1024
                || p.contains('\\')
                || p.chars().any(char::is_control)
                || p.split('/').any(|s| matches!(s, "" | "." | ".."))
            {
                return Err(Fault::Invalid);
            }
            Ok((p.as_str(), false))
        })
        .collect()
}
fn matches_any(filters: &mut [(&str, bool)], path: &str, budget: &mut usize) -> Result<bool> {
    let mut matched = false;
    for (pattern, seen) in filters {
        if glob(pattern, path, budget)? {
            *seen = true;
            matched = true;
        }
    }
    Ok(matched)
}
// Match Unicode scalar values. A single wildcard never crosses a directory.
fn glob(pattern: &str, path: &str, budget: &mut usize) -> Result<bool> {
    if !pattern.contains(['*', '?']) {
        return Ok(pattern == path);
    }
    *budget = budget
        .checked_sub((path.len() + 1).saturating_mul(pattern.len()))
        .ok_or(Fault::Invalid)?;
    let mut row = vec![false; path.chars().count() + 1];
    *row.first_mut().ok_or(Fault::Invalid)? = true;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        let star = c == '*';
        let recursive = star && chars.next_if_eq(&'*').is_some();
        let first = row.first_mut().ok_or(Fault::Invalid)?;
        let mut prev = *first;
        *first &= star;
        let mut left = *first;
        for (cell, ch) in row.iter_mut().skip(1).zip(path.chars()) {
            let old = *cell;
            *cell = if star {
                old || (left && (recursive || ch != '/'))
            } else {
                prev && (c == ch || (c == '?' && ch != '/'))
            };
            prev = old;
            left = *cell;
        }
    }
    Ok(row.last() == Some(&true))
}

fn select(s: &mut Snapshot, include: &[String], exclude: &[String]) -> Result<RemotePlan> {
    let first = s.files.first().ok_or(Fault::Invalid)?;
    let mut plan = RemotePlan {
        retry_allowance_bytes: 0,
        revision: first.revision.clone(),
        licence: s.licence.clone(),
        uploader: first.repo.split_once('/').ok_or(Fault::Invalid)?.0.into(),
        selected: vec![],
        excluded: vec![],
        bytes: 0,
    };
    let mut wanted = filters(include)?;
    let mut skipped = filters(exclude)?;
    let mut budget = 64_000_000usize;
    let mut selected = Vec::new();
    for f in s.files.drain(..) {
        let want = matches_any(&mut wanted, &f.path, &mut budget)?;
        let skip = matches_any(&mut skipped, &f.path, &mut budget)?;
        if !skip && (include.is_empty() || want) {
            selected.push(f);
        } else {
            plan.excluded.push((
                f.path,
                f.size,
                if skip { "excluded" } else { "unselected" }.into(),
            ));
        }
    }
    s.files = selected;
    if wanted.iter().chain(&skipped).any(|(_, hit)| !*hit) || s.files.is_empty() {
        return Err(Fault::Invalid);
    }
    for f in &s.files {
        let (algorithm, hash) = match f.hash.as_ref().ok_or(Fault::Unsupported)? {
            Evidence::Sha256(v) => ("sha256", v),
            Evidence::Git1(v) => ("git-blob-sha1", v),
            Evidence::Git256(v) => ("git-blob-sha256", v),
        };
        plan.bytes = plan.bytes.checked_add(f.size).ok_or(Fault::Invalid)?;
        plan.selected.push(RemoteItem {
            path: f.path.clone(),
            size: f.size,
            algorithm: algorithm.into(),
            hash: hash.clone(),
        });
    }
    plan.retry_allowance_bytes = plan.bytes;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_filters_are_bounded() -> Result<()> {
        let mut budget = 1024;
        assert!(glob("*.gguf", "model.gguf", &mut budget)?);
        assert!(!glob("*.gguf", "sub/model.gguf", &mut budget)?);
        assert!(glob("**.gguf", "sub/model.gguf", &mut budget)?);
        assert!(glob("a/?", "a/英", &mut budget)?);
        assert!(glob("*", "abc", &mut 0).is_err());
        assert!(filters(&["../bad".into()]).is_err());
        Ok(())
    }
    #[test]
    fn selection_requires_exact_evidence_and_ignores_licence() -> Result<()> {
        for licence in [None, Some("custom-restrictive".into())] {
            let mut s = Snapshot {
                licence: licence.clone(),
                files: ["weights", "notes"]
                    .into_iter()
                    .map(|p| rlq_source::RemoteFile {
                        repo: "owner/repo".into(),
                        revision: "a".repeat(40),
                        path: p.into(),
                        size: 22,
                        hash: Some(Evidence::Git1("b".repeat(40))),
                    })
                    .collect(),
            };
            let p = select(&mut s, &["weights".into()], &[])?;
            assert_eq!(p.licence, licence);
            assert_eq!(p.bytes, 22);
            assert_eq!(s.files.len(), 1);
            assert_eq!(p.excluded, vec![("notes".into(), 22, "unselected".into())]);
            assert_eq!(select(&mut s, &["typo".into()], &[]), Err(Fault::Invalid));
        }
        Ok(())
    }
}
