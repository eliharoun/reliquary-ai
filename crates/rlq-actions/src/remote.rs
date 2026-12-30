use crate::{catalogue::Guide, contract::*};
use rlq_model::{Role, role};
use rlq_source::{
    Error, Evidence,
    hub::{Hub, Snapshot},
};

pub fn fault(e: Error) -> Fault {
    if matches!(
        e,
        Error::Interrupted | Error::Unavailable | Error::Throttled
    ) && rlq_source::hub::poll().is_err()
    {
        return Fault::Cancelled;
    }
    match e {
        Error::Restricted => Fault::Restricted,
        Error::Invalid => Fault::Invalid,
        Error::Replan => Fault::Changed,
        Error::Storage => Fault::Storage,
        Error::StorageIssue(issue) => Fault::StorageIssue(issue),
        Error::InsufficientSpace => Fault::InsufficientSpace,
        Error::Restart | Error::Mismatch => Fault::Damage,
        Error::Cancelled => Fault::Cancelled,
        Error::Interrupted | Error::Throttled => Fault::Paused,
        Error::Unavailable => Fault::Offline,
    }
}
pub fn search(term: &str, offline: bool) -> Result<Search> {
    let hub = Hub::new(offline).map_err(fault)?;
    if let Some(result) = crate::catalogue::curated(term, offline)? {
        return Ok(result);
    }
    let mut choices = Vec::new();
    let guide = Guide::load()?;
    for repo in hub
        .ranked_search(term, true, |owner| guide.preferred(owner))
        .map_err(fault)?
    {
        let uploader = repo.split_once('/').ok_or(Fault::Invalid)?.0.to_owned();
        let mut choice = Choice {
            unofficial: true,
            repo,
            uploader,
            creator: None,
            licence_review: None,
            licence: None,
            revision: None,
            bytes: None,
            restricted: false,
        };
        match hub.resolve(&choice.repo, "main") {
            Ok(s) => {
                choice.bytes = Some(
                    s.files
                        .iter()
                        .try_fold(0u64, |n, f| n.checked_add(f.size))
                        .ok_or(Fault::Invalid)?,
                );
                choice.licence_review = Some(crate::licences::review(s.licence.as_deref())?);
                choice.licence = s.licence;
                choice.revision = s.files.first().map(|f| f.revision.clone());
                choice.creator = choice
                    .revision
                    .as_deref()
                    .and_then(|rev| guide.creator(&choice.repo, rev));
                choice.unofficial = choice.creator.as_ref() != Some(&choice.uploader);
            }
            Err(Error::Restricted) => choice.restricted = true,
            Err(e) => return Err(fault(e)),
        }
        choices.push(choice);
    }
    Ok(Search {
        choices,
        family: None,
    })
}

pub fn resolve(input: &Input, offline: bool) -> Result<(Hub, Snapshot, RemotePlan)> {
    resolve_for(input, offline, false)
}
pub(crate) fn resolve_for(
    input: &Input,
    offline: bool,
    scoped: bool,
) -> Result<(Hub, Snapshot, RemotePlan)> {
    resolve_guarded(input, offline, scoped, &|| true)
}
pub(crate) fn resolve_guarded(
    input: &Input,
    offline: bool,
    scoped: bool,
    permitted: &dyn Fn() -> bool,
) -> Result<(Hub, Snapshot, RemotePlan)> {
    let Input::Hub {
        limit,
        between,
        expected,
        variant,
        use_hf_token,
        cached_token,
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
    let hub = if scoped {
        if *use_hf_token || *cached_token {
            return Err(Fault::Restricted);
        }
        Hub::scoped(offline)
    } else {
        Hub::new(offline)
    }
    .map_err(fault)?;
    #[cfg(not(unix))]
    if *cached_token || *use_hf_token {
        return Err(Fault::Restricted);
    }
    #[cfg(unix)]
    let hub = if *cached_token {
        if !*use_hf_token || !crate::select_cached_token(true) {
            return Err(Fault::Changed);
        }
        hub.with_cached_token().map_err(fault)?
    } else if *use_hf_token {
        hub.with_env_token().map_err(fault)?
    } else {
        hub
    };
    let mut hub = hub;
    hub.set_schedule(limit.as_deref(), between.as_deref())
        .map_err(fault)?;
    let mut s = hub
        .resolve_guarded(repo, revision, permitted)
        .map_err(fault)?;
    let plan = select_reviewed(
        &mut s,
        include,
        exclude,
        variant.as_deref(),
        revision,
        expected,
    )?;
    Ok((hub, s, plan))
}

fn select_reviewed(
    s: &mut Snapshot,
    include: &[String],
    exclude: &[String],
    variant: Option<&str>,
    revision: &str,
    expected: &[PackFile],
) -> Result<RemotePlan> {
    // A filename-based save records the portable label "gguf". Use an
    // exact weight path from the pack to select its complete shard group;
    // ranking the repository again could choose another quantisation.
    let selector = if variant == Some("gguf") && !expected.is_empty() {
        expected
            .iter()
            .map(|f| f.path.as_str())
            .find(|path| {
                path.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("gguf"))
                    && role(path, None) == Role::Weights
            })
            .ok_or(Fault::Changed)?
    } else {
        variant.unwrap_or("archive")
    };
    let plan = select(s, include, exclude, selector)?;
    if !expected.is_empty()
        && (expected.len() != plan.selected.len()
            || plan.revision != revision
            || Some(plan.variant.as_str()) != variant
            || !rlq_vault::paths::distinct(expected.iter().map(|f| f.path.as_str()))
            || expected.iter().any(|e| {
                !plan.selected.iter().any(|f| {
                    f.path == e.path
                        && f.size == e.size
                        && (f.algorithm != "sha256" || f.hash == e.sha256)
                })
            }))
    {
        return Err(Fault::Changed);
    }
    Ok(plan)
}

// The native bridge sends a single string per field. Bound the raw input
// (including whitespace) before trimming and use the CLI validator before
// contacting the Hub. Matching and completeness checks stay in select().
#[cfg(unix)]
pub(crate) fn desktop_patterns(raw: &str) -> Result<Vec<String>> {
    if raw.len() > 4096 || raw.lines().count() > 32 {
        return Err(Fault::Invalid);
    }
    let values = raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    filters(&values)?;
    Ok(values)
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

fn select(
    s: &mut Snapshot,
    include: &[String],
    exclude: &[String],
    variant: &str,
) -> Result<RemotePlan> {
    let first = s.files.first().ok_or(Fault::Invalid)?;
    let gguf = !matches!(variant, "archive" | "original");
    let primary = if gguf {
        rlq_model::choose_gguf(s.files.iter().map(|f| f.path.as_str()), variant)
            .map_err(|_| Fault::Invalid)?
            .into_iter()
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    } else {
        Default::default()
    };
    let has_safe = s
        .files
        .iter()
        .any(|f| role(&f.path, None) == Role::Weights && f.path.ends_with(".safetensors"));
    if variant == "original" && !has_safe {
        return Err(Fault::Invalid);
    }
    let mut plan = RemotePlan {
        reuse: None,
        creator: Guide::load()?.creator(&first.repo, &first.revision),
        source_url: format!(
            "https://huggingface.co/{}/tree/{}",
            first.repo, first.revision
        ),
        variant: if gguf {
            if variant.contains('/')
                || variant.to_ascii_lowercase().ends_with(".gguf")
                || matches!(
                    rlq_vault::paths::slug(variant).as_str(),
                    "original" | "archive"
                )
            {
                "gguf".into()
            } else {
                rlq_vault::paths::slug(variant)
            }
        } else {
            variant.into()
        },
        missing: vec![],
        protected_bytes: 0,
        index_bytes: 0,
        recovery_bytes: 0,
        retry_allowance_bytes: 0,
        revision: first.revision.clone(),
        licence_review: crate::licences::review(s.licence.as_deref())?,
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
        let r = role(&f.path, None);
        let chosen = primary.contains(&f.path);
        let companion = matches!(
            r,
            Role::Licence | Role::Card | Role::Tokenizer | Role::Config | Role::Template
        );
        let reason = if variant == "archive" {
            (!include.is_empty() && !want).then_some("unselected")
        } else if gguf {
            if chosen || companion {
                None
            } else {
                Some("other_variant_or_optional")
            }
        } else if r == Role::Weights && f.path.ends_with(".safetensors")
            || companion
            || f.path.ends_with(".safetensors.index.json")
        {
            None
        } else {
            match rlq_model::original(&f.path, true, false) {
                rlq_model::Selection::Keep if r == Role::Optional => None,
                rlq_model::Selection::Redundant => Some("redundant"),
                _ => Some("other_variant_or_optional"),
            }
        };
        if variant != "archive"
            && skip
            && (chosen || companion || reason.is_none() && matches!(r, Role::Weights | Role::Index))
        {
            return Err(Fault::Invalid);
        }
        if gguf && want && !skip && !chosen && r == Role::Weights {
            return Err(Fault::Invalid);
        }
        if skip || (!want && reason.is_some()) {
            plan.excluded.push((
                f.path,
                f.size,
                if skip {
                    "excluded"
                } else {
                    reason.ok_or(Fault::Invalid)?
                }
                .into(),
            ));
        } else {
            selected.push(f);
        }
    }
    s.files = selected;
    if wanted.iter().chain(&skipped).any(|(_, hit)| !*hit)
        || !rlq_vault::paths::payload_set(s.files.iter().map(|file| file.path.as_str()))
    {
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
            role: role(&f.path, None).label().into(),
            path: f.path.clone(),
            size: f.size,
            algorithm: algorithm.into(),
            hash: hash.clone(),
        });
    }
    for r in [
        Role::Weights,
        Role::Licence,
        Role::Card,
        Role::Tokenizer,
        Role::Config,
        Role::Template,
    ] {
        if !plan.selected.iter().any(|f| f.role == r.label()) {
            plan.missing.push(r.label().to_owned());
        }
    }
    let sizes = plan.selected.iter().map(|f| f.size).collect::<Vec<_>>();
    (plan.recovery_bytes, plan.index_bytes) = rlq_vault::protection(&sizes)?;
    plan.protected_bytes = plan
        .bytes
        .checked_add(plan.recovery_bytes)
        .and_then(|n| n.checked_add(plan.index_bytes))
        .ok_or(Fault::Invalid)?;
    plan.retry_allowance_bytes = plan.bytes;
    Ok(plan)
}

#[cfg(unix)]
pub(crate) fn batch(input: &Input) -> Result<Vec<Input>> {
    match input {
        Input::PackSave { pack } => pack.requests(),
        Input::Family { alias, variant } => crate::catalogue::family_requests(alias, variant),
        _ => Err(Fault::Invalid),
    }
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
            let p = select(&mut s, &["weights".into()], &[], "archive")?;
            assert_eq!(p.licence, licence);
            assert_eq!(p.bytes, 22);
            assert_eq!(s.files.len(), 1);
            assert_eq!(p.excluded, vec![("notes".into(), 22, "unselected".into())]);
            assert_eq!(
                select(&mut s, &["typo".into()], &[], "archive"),
                Err(Fault::Invalid)
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod variant_tests {
    use super::*;
    fn sample() -> Snapshot {
        Snapshot {
            licence: None,
            files: [
                "a-Q4_K_M-00001-of-00002.gguf",
                "a-Q4_K_M-00002-of-00002.gguf",
                "a-Q8.gguf",
                "mmproj-F16.gguf",
                "mtp.gguf",
                "model.safetensors",
                "pytorch_model.bin",
                "config.json",
                "tokenizer.model",
                "LICENSE",
                "README.md",
                "chat_template.jinja",
            ]
            .into_iter()
            .map(|p| rlq_source::RemoteFile {
                repo: "a/b".into(),
                revision: "a".repeat(40),
                path: p.into(),
                size: 11,
                hash: Some(Evidence::Sha256("b".repeat(64))),
            })
            .collect(),
        }
    }
    #[test]
    fn exported_gguf_keeps_the_exact_nondefault_weights_and_all_shards() -> Result<()> {
        for split in [false, true] {
            let source = || {
                let mut snapshot = sample();
                if split {
                    for file in &mut snapshot.files {
                        file.path = match file.path.as_str() {
                            "a-Q8.gguf" => "a-Q4_K_M.gguf".into(),
                            path => path.replace("a-Q4_K_M-", "sub/a-Q8-"),
                        };
                    }
                }
                snapshot
            };
            let chosen = if split {
                "sub/a-Q8-00002-of-00002.gguf"
            } else {
                "a-Q8.gguf"
            };
            let exported = select(&mut source(), &["mmproj-F16.gguf".into()], &[], chosen)?;
            assert_eq!(exported.variant, "gguf");
            let files = exported
                .selected
                .iter()
                .rev()
                .map(|f| PackFile {
                    path: f.path.clone(),
                    size: f.size,
                    sha256: f.hash.clone(),
                })
                .collect::<Vec<_>>();
            let revision = &exported.revision;
            let restore = |s: &mut Snapshot, expected: &[PackFile]| {
                let include = expected.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
                select_reviewed(s, &include, &[], Some("gguf"), revision, expected)
            };
            // Ordinary automatic selection still prefers Q4. Re-running it
            // with the exported inventory used to reject the requested Q8.
            let auto = restore(&mut source(), &[])?;
            assert!(
                auto.selected
                    .iter()
                    .any(|file| file.path.contains("Q4_K_M"))
            );
            let include = files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
            assert_eq!(
                select(&mut source(), &include, &[], "gguf"),
                Err(Fault::Invalid)
            );
            assert_eq!(restore(&mut source(), &files)?, exported);

            let mut changed = files.clone();
            changed
                .iter_mut()
                .find(|f| f.path == chosen)
                .ok_or(Fault::Invalid)?
                .sha256 = "c".repeat(64);
            assert_eq!(restore(&mut source(), &changed), Err(Fault::Changed));
            let mut missing = source();
            missing.files.retain(|f| f.path != chosen);
            assert!(restore(&mut missing, &files).is_err());
            let mut partial = files.clone();
            partial.retain(|f| f.path != chosen);
            assert_eq!(restore(&mut source(), &partial), Err(Fault::Changed));
            let mut mixed = files;
            mixed.extend(
                auto.selected
                    .into_iter()
                    .filter(|f| f.role == "weights")
                    .map(|f| PackFile {
                        path: f.path,
                        size: f.size,
                        sha256: f.hash,
                    }),
            );
            assert!(restore(&mut source(), &mixed).is_err());
        }
        Ok(())
    }
    #[test]
    fn selected_paths_must_fit_the_sealed_tree() -> Result<()> {
        for bad in [
            format!("{}weights.bin", "a/".repeat(64)),
            format!("{}/", "a".repeat(255))
                .repeat(16)
                .trim_end_matches('/')
                .to_owned(),
        ] {
            let mut snapshot = sample();
            snapshot.files.first_mut().ok_or(Fault::Invalid)?.path = bad.clone();
            let mut all = sample();
            all.files.first_mut().ok_or(Fault::Invalid)?.path = bad;
            assert_eq!(select(&mut all, &[], &[], "archive"), Err(Fault::Invalid));
            let plan = select(&mut snapshot, &["README.md".to_owned()], &[], "archive")?;
            assert_eq!(plan.selected.len(), 1);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn desktop_patterns_bound_raw_text_and_reuse_cli_selection() -> Result<()> {
        assert!(desktop_patterns("  \r\n\t\n")?.is_empty());
        assert_eq!(desktop_patterns(&"a\n".repeat(32))?.len(), 32);
        assert_eq!(desktop_patterns(&" ".repeat(4096))?, Vec::<String>::new());
        for bad in [
            "\n".repeat(33),
            "é".repeat(2049),
            "a".repeat(1025),
            "../a".into(),
            "foo\\bar".into(),
            "a\0b".into(),
        ] {
            assert_eq!(desktop_patterns(&bad), Err(Fault::Invalid));
        }
        let include = desktop_patterns("  a-*.gguf \r\n\n LICENSE \n")?;
        let exclude = desktop_patterns(" a-Q8.gguf\n")?;
        assert_eq!(include, ["a-*.gguf", "LICENSE"]);
        let review = select(&mut sample(), &include, &exclude, "archive")?;
        assert_eq!(review.bytes, 33);
        assert_eq!(review.excluded.len(), 9);
        assert!(
            review
                .excluded
                .contains(&("a-Q8.gguf".into(), 11, "excluded".into()))
        );
        assert!(
            review
                .excluded
                .contains(&("README.md".into(), 11, "unselected".into()))
        );
        assert_eq!(
            select(&mut sample(), &desktop_patterns("missing")?, &[], "archive"),
            Err(Fault::Invalid)
        );
        assert_eq!(
            select(
                &mut sample(),
                &[],
                &desktop_patterns("*00002-of-*")?,
                "gguf"
            ),
            Err(Fault::Invalid)
        );
        Ok(())
    }

    #[test]
    fn f05_pinned_selection_keeps_roles_and_reports_omissions() -> Result<()> {
        let p = select(&mut sample(), &[], &[], "gguf")?;
        assert_eq!(p.selected.len(), 7);
        assert_eq!(p.excluded.len(), 5);
        assert_eq!(p.bytes, 77);
        assert_eq!(p.selected.iter().filter(|f| f.role == "weights").count(), 2);
        assert!(p.missing.is_empty());
        assert_eq!(
            p.protected_bytes,
            p.bytes + p.recovery_bytes + p.index_bytes
        );
        assert!(select(&mut sample(), &[], &["*00002-of-*".into()], "gguf").is_err());
        assert!(select(&mut sample(), &[], &["LICENSE".into()], "original").is_err());
        let original = select(&mut sample(), &[], &[], "original")?;
        assert_eq!(original.selected.len(), 6);
        assert!(
            original
                .excluded
                .contains(&("pytorch_model.bin".into(), 11, "redundant".into()))
        );
        assert_eq!(
            select(&mut sample(), &[], &[], "archive")?.selected.len(),
            12
        );
        Ok(())
    }
}

#[test]
fn checkpoint_storage_diagnostics_match_local_writes() {
    use std::io::ErrorKind::*;
    for (kind, code) in [
        (StorageFull, 8),
        (FileTooLarge, 8),
        (QuotaExceeded, 8),
        (ReadOnlyFilesystem, 6),
        (PermissionDenied, 6),
        (UnexpectedEof, 6),
    ] {
        let failure = rlq_vault::fsx::Failure::io(kind);
        let received = fault(Error::from(failure));
        assert_eq!(received, Fault::from(failure));
        assert_eq!(received.status().0, code);
    }
}
