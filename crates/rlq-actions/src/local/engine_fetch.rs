//! Fetch a signed external input set. Installation needs its own offline approval.
use super::*;
use engine_cache::fault;
use rlq_engine::{
    archive::stored::{FetchSet, FetchSnapshot},
    release::{Comparison, Release},
};
use rlq_source::hub;
use rlq_vault::fsx::Stamp;
use std::collections::BTreeMap;

// Absolute handles survive a rename. Bind both ends to the paths the user
// selected, including across metadata lookups and delivery redirects.
fn locations(input: &Directory, path: &Path, output: &Directory, to: &str) -> Result<()> {
    let (named, leaf) = parent(Path::new(to)).map_err(|_| Fault::Changed)?;
    if named.identity() != output.identity()
        || Directory::absolute(path)
            .map_err(|_| Fault::Changed)?
            .identity()
            != input.identity()
    {
        return Err(Fault::Changed);
    }
    output.require_local_write().map_err(|_| Fault::Changed)?;
    output
        .require_restore_location(leaf)
        .map_err(|_| Fault::Changed)
}

#[derive(Default)]
struct Prior {
    staging: Option<(Directory, FetchSnapshot)>,
    complete: BTreeMap<String, Stamp>,
}
impl Prior {
    fn review(
        parent: &Directory,
        from: Option<&str>,
        set: &FetchSet,
        version: &str,
        key: &str,
    ) -> Result<Self> {
        let Some(name) = from else {
            return Ok(Self::default());
        };
        let id = name
            .strip_prefix(".fetch-")
            .and_then(|n| n.strip_suffix(".partial"))
            .ok_or(Fault::Invalid)?;
        records::id(id).map_err(|_| Fault::Invalid)?;
        if !parent.entries()?.contains(&(name.to_owned(), true)) {
            return Err(Fault::Invalid);
        }
        let root = parent.child(name)?;
        if root.identity().device != parent.identity().device {
            return Err(Fault::Invalid);
        }
        let (complete, snapshot) = set
            .review_partial(&root, parent, version, key)
            .map_err(fault)?;
        if complete.is_empty() {
            return Err(Fault::Missing);
        }
        Ok(Self {
            staging: Some((root, snapshot)),
            complete,
        })
    }
    fn verify(&self, set: &FetchSet) -> Result<()> {
        if let Some((root, snapshot)) = &self.staging {
            set.verify_snapshot(root, snapshot)
                .map_err(|_| Fault::Changed)?;
        }
        Ok(())
    }
    fn names(&self) -> Vec<String> {
        self.complete.keys().cloned().collect()
    }
    fn copy(
        &self,
        path: &str,
        to: &Directory,
        name: &str,
        sha: &str,
        current: &dyn Fn() -> Result<()>,
    ) -> Result<bool> {
        let Some(stamp) = self.complete.get(path) else {
            return Ok(false);
        };
        let (root, _) = self.staging.as_ref().ok_or(Fault::Changed)?;
        root.verify()?;
        let source = root.read_path(path)?;
        if Stamp::read(&source)? != *stamp {
            return Err(Fault::Changed);
        }
        guarded_reuse(to, name, source, stamp.len, sha, current)?;
        root.verify()?;
        if Stamp::read(&root.read_path(path)?)? != *stamp {
            return Err(Fault::Changed);
        }
        Ok(true)
    }
}

fn guarded_reuse(
    to: &Directory,
    name: &str,
    source: std::fs::File,
    size: u64,
    sha: &str,
    current: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let refusal = std::cell::Cell::new(None);
    to.copy_private_data_guarded(name, source, size, sha, &|| {
        current().map_err(|reason| {
            refusal.set(Some(reason));
            Failure::io(ErrorKind::Interrupted)
        })
    })
    .map_err(|error| refusal.take().unwrap_or_else(|| error.into()))
}

#[test]
fn runtime_reuse_stops_during_copy() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-reuse-{}", Uuid::now_v7());
    let dir = Directory::absolute(&root)?.mkdir(&name)?;
    let bytes = vec![42; (8 << 20) + 1];
    let sha = records::digest(&bytes);
    dir.put_new("archive", &bytes)?;
    let source = dir.read("archive")?;
    let size = Stamp::read(&source)?.len;
    for reason in [Fault::Expired, Fault::Cancelled, Fault::Changed] {
        let stage = dir.mkdir(&Uuid::now_v7().to_string())?;
        let result = guarded_reuse(&stage, "copy", dir.read("archive")?, size, &sha, &|| {
            if let Some(file) = optional(stage.read("copy"))?
                && Stamp::read(&file)?.len > 0
            {
                return Err(reason.clone());
            }
            Ok(())
        });
        assert_eq!(result, Err(reason));
        let copied = Stamp::read(&stage.read("copy")?)?.len;
        assert!(copied > 0 && copied < size);
    }
    std::fs::remove_dir_all(root.join(name)).map_err(|_| Fault::Storage)
}

pub(super) struct Fetch {
    pub root: Directory,
    pub vault: Uuid,
    pub files: Vec<Selection>,
    pub download: u64,
    pub copies: u64,
    pub reused: u64,
    pub peak: u64,
    pub baseline: String,
}

fn publisher(
    version: &str,
    set: &FetchSet,
    current: impl Fn() -> Result<()>,
) -> Result<(Vec<String>, Option<String>)> {
    current()?;
    let bytes = hub::llama_release(false).map_err(crate::remote::fault)?;
    let release = Release::read(&bytes).map_err(|_| Fault::Damage)?;
    if release.tag_name != version {
        return Err(Fault::Unsupported);
    }
    let inv = release.inventory(true).map_err(|e| match e {
        rlq_engine::release::Error::Unstable => Fault::Unsupported,
        _ => Fault::Damage,
    })?;
    if release.target_commitish != set.commit {
        return Err(Fault::EngineConflict);
    }
    let annotation = hub::llama_tag_guarded(false, version, &set.commit, || current().is_ok());
    current()?;
    let annotation = annotation.map_err(crate::remote::fault)?;
    let mut gaps = vec![];
    for entry in &set.archives {
        if let Some(id) = &entry.target {
            match inv
                .compare_record(id, &entry.name, entry.bytes, &entry.sha256)
                .map_err(|_| Fault::EngineConflict)?
            {
                Comparison::Sha256Matched => continue,
                Comparison::Unlisted => return Err(Fault::Unsupported),
                Comparison::NoDigest => (),
            }
        }
        gaps.push(entry.name.clone());
    }
    Ok((gaps, annotation))
}

impl Context {
    fn fetch_allowed(&self) -> Result<()> {
        if !matches!(self.caller.as_str(), "cli" | "desktop") || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        if self.offline || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
            return Err(Fault::Offline);
        }
        Ok(())
    }
    pub fn select_engine_fetch(
        &mut self,
        request: EngineRequest,
        to: String,
        resume_from: Option<String>,
        saved: Option<&Input>,
    ) -> Result<Input> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.select_fetch_records(request, to, resume_from, saved)
    }

    pub(super) fn select_fetch_records(
        &mut self,
        request: EngineRequest,
        to: String,
        resume_from: Option<String>,
        saved: Option<&Input>,
    ) -> Result<Input> {
        self.fetch_allowed()?;
        let EngineRequest {
            version,
            key,
            from,
            target,
            all,
        } = request;
        if !rlq_engine::release::stable_tag(&version) {
            return Err(Fault::Invalid);
        }
        let path = host_path(from.ok_or(Fault::Invalid)?)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let (parent, _) = self.fetch_dirs(&path, &to, saved.is_some())?;
        let signer = records::digest(
            records::public(&key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        );
        let dir = Directory::absolute(&path)?;
        let set = FetchSet::review(&dir, &version, &key, all, target.as_deref()).map_err(fault)?;
        let prior = Prior::review(&parent, resume_from.as_deref(), &set, &version, &key)?;
        let reused_archives = prior.names();
        // A saved comparison is only an expectation. Recreate the input
        // locally so no request precedes validation of its approval. The
        // review below still resolves and compares the publisher afresh.
        let (missing_digests, annotation) = match saved {
            Some(Input::FetchEngine {
                missing_digests,
                annotation,
                ..
            }) => (missing_digests.clone(), annotation.clone()),
            Some(_) => return Err(Fault::Changed),
            None => publisher(&version, &set, || {
                prior.verify(&set)?;
                set.verify_records(&dir, &key).map_err(|_| Fault::Changed)?;
                generation.verify()?;
                profile.verify(self, &binding)?;
                locations(&dir, &path, &parent, &to)
            })?,
        };
        let input = Input::FetchEngine {
            resume_from,
            reused_archives,
            version,
            commit: set.commit,
            signer,
            target,
            all,
            to,
            missing_digests,
            annotation,
        };
        if saved.is_some_and(|expected| expected != &input) {
            return Err(Fault::Changed);
        }
        self.engine_source = Some(path);
        self.engine_key = Some(key);
        Ok(input)
    }

    fn fetch_dirs(&self, path: &Path, to: &str, reviewed: bool) -> Result<(Directory, String)> {
        let dst = host_path(to.into())?;
        let refusal = if reviewed {
            Fault::Changed
        } else {
            Fault::Invalid
        };
        outside_remembered(&self.raw_catalogue()?, &dst).map_err(|_| refusal.clone())?;
        let root = dst.parent().ok_or(Fault::Invalid)?;
        separate(path, root)?;
        for reserved in [&self.vault, &self.home] {
            separate(path, reserved)?;
            separate(root, reserved)?;
        }
        let (dir, name) = parent(&dst)?;
        dir.require_restore_location(name).map_err(|_| refusal)?;
        dir.require_local_write()?;
        if dir
            .entries()?
            .iter()
            .any(|(entry, _)| entry.eq_ignore_ascii_case(name))
        {
            return Err(Fault::Changed);
        }
        Ok((dir, name.into()))
    }

    pub(super) fn fetch_review(
        &self,
        input: &Input,
        catalogue: &Catalogue,
        recheck: Option<&Plan>,
        apply: Option<EngineApproval<'_>>,
    ) -> Result<Fetch> {
        self.fetch_allowed()?;
        if self.caller == "desktop" && self.desktop_engine_action.as_deref() != Some(input) {
            return Err(Fault::Restricted);
        }
        let Input::FetchEngine {
            resume_from,
            reused_archives,
            version,
            signer,
            target,
            all,
            to,
            commit,
            missing_digests,
            annotation,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        ) != *signer
        {
            return Err(Fault::UnknownIdentity);
        }
        let path = self.engine_source.as_ref().ok_or(Fault::Invalid)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let (root, name) = self.fetch_dirs(path, to, apply.is_some() || recheck.is_some())?;
        let v = self.open()?;
        let dir = Directory::absolute(path)?;
        let set = FetchSet::review(&dir, version, key, *all, target.as_deref()).map_err(fault)?;
        if set.commit != *commit {
            return Err(Fault::Changed);
        }
        let generation = v.generation(&self.vault)?;
        let prior = Prior::review(&root, resume_from.as_deref(), &set, version, key)?;
        if prior.names() != *reused_archives {
            return Err(Fault::Changed);
        }
        let expected = apply.as_ref().map(|approval| approval.plan).or(recheck);
        let current = || {
            hub::poll().map_err(crate::remote::fault)?;
            prior.verify(&set)?;
            set.verify_records(&dir, key).map_err(|_| Fault::Changed)?;
            generation.verify()?;
            profile.verify(self, &binding)?;
            if let Some(approval) = &apply {
                (approval.verify_profile)()?;
            }
            locations(&dir, path, &root, to)?;
            if let Some(p) = expected {
                let now = Timestamp::now().as_second();
                if now < p.created_at || now >= p.expires_at {
                    return Err(Fault::Expired);
                }
            }
            hub::poll().map_err(crate::remote::fault)
        };
        let (unit, free) = root.available()?;
        let mut sizes = vec![];
        let mut files = vec![];
        let mut copies = 0u64;
        let mut download = 0u64;
        let mut reused = 0u64;
        for entry in &set.archives {
            sizes.push(unit);
            let prefix = entry
                .target
                .as_ref()
                .map(|id| format!("{id}/"))
                .unwrap_or_default();
            for (file, data) in entry.records() {
                let size = data.len() as u64;
                copies = copies.checked_add(size).ok_or(Fault::Invalid)?;
                sizes.push(size);
                files.push(Selection {
                    path: format!("{prefix}{file}"),
                    size,
                    sha256: records::digest(data),
                });
            }
            if prior.complete.contains_key(&entry.path()) {
                reused = reused.checked_add(entry.bytes).ok_or(Fault::Invalid)?;
                copies = copies.checked_add(entry.bytes).ok_or(Fault::Invalid)?;
            } else {
                download = download.checked_add(entry.bytes).ok_or(Fault::Invalid)?;
            }
            sizes.push(entry.bytes);
            files.push(Selection {
                path: entry.path(),
                size: entry.bytes,
                sha256: entry.sha256.clone(),
            });
        }
        let peak = rlq_vault::fsx::space(sizes, unit, free, false)
            .map_err(|_| Fault::InsufficientSpace)?
            - (2 << 30);
        let baseline = digest(&(
            input,
            path,
            dir.identity().device,
            dir.identity().inode,
            set.record_snapshot(),
            v.descriptor_digest(),
            &files,
            prior.staging.as_ref().map(|(_, snapshot)| snapshot),
            &prior.complete,
        ))?;
        dir.verify()?;
        root.verify()?;
        v.unchanged()?;
        if let Some(p) = expected
            && (p.baseline != digest(&(&baseline, catalogue))?
                || p.device != root.identity().device
                || p.directory != root.identity().inode
                || p.vault_id != Some(v.id.to_string())
                || p.files != files
                || p.download_bytes != download
                || p.copy_bytes != copies
                || p.peak_bytes != peak
                || !p.network
                || p.execution
                || p.offline
                || !p.trust_change
                || p.destination != *to)
        {
            return Err(Fault::Changed);
        }
        let (gaps, tag) = publisher(version, &set, current)?;
        if gaps != *missing_digests || tag != *annotation {
            return Err(Fault::Changed);
        }
        if let Some(EngineApproval {
            plan: p,
            verify_profile,
            ..
        }) = &apply
        {
            current()?;
            let tmp = format!(".fetch-{}.partial", p.plan_id);
            if tmp.eq_ignore_ascii_case(&name) {
                return Err(Fault::Invalid);
            }
            let stage = root.mkdir(&tmp)?;
            stage.require_local_write()?;
            for entry in &set.archives {
                current()?;
                let child;
                let dest = if let Some(id) = &entry.target {
                    child = stage.mkdir(id)?;
                    &child
                } else {
                    &stage
                };
                dest.require_local_write()?;
                for (file, data) in entry.records() {
                    dest.put_new(file, data)?;
                }
                let transfer = || -> Result<()> {
                    current()?;
                    stage.verify().map_err(|_| Fault::Changed)?;
                    dest.verify().map_err(|_| Fault::Changed)?;
                    stage.require_local_write()?;
                    dest.require_local_write()?;
                    Ok(())
                };
                if prior.copy(&entry.path(), dest, &entry.name, &entry.sha256, &transfer)? {
                    continue;
                }
                let mut sink = dest.private_member(&entry.name, entry.bytes)?;
                let mut failed = None;
                let mut next_check = 0;
                let check_failure = std::cell::Cell::new(None);
                let result = hub::llama_archive_guarded(
                    self.offline,
                    version,
                    commit,
                    &entry.name,
                    (entry.bytes, &entry.sha256),
                    || match transfer() {
                        Ok(()) => true,
                        Err(error) => {
                            check_failure.set(Some(error));
                            false
                        }
                    },
                    |offset, bytes| {
                        if offset >= next_check {
                            if let Err(error) = transfer() {
                                failed = Some(error);
                                return Err(rlq_source::Error::Cancelled);
                            }
                            next_check = offset.saturating_add(8 << 20);
                        }
                        if Timestamp::now().as_second() >= p.expires_at {
                            failed = Some(Fault::Expired);
                            return Err(rlq_source::Error::Cancelled);
                        }
                        sink.append(offset, bytes).map_err(|e| {
                            failed = Some(e.into());
                            rlq_source::Error::Storage
                        })
                    },
                );
                if let Some(error) = failed.or_else(|| check_failure.take()) {
                    return Err(error);
                }
                result.map_err(crate::remote::fault)?;
                sink.finish()?;
            }
            verify_profile()?;
            let checked = set.audit(&stage, &root, version, key).map_err(fault)?;
            let mut refusal = None;
            let promoted = root.promote_guarded(&tmp, stage.identity(), &root, &name, || {
                current()
                    .and_then(|()| {
                        set.verify_snapshot(&stage, &checked)
                            .map_err(|_| Fault::Changed)
                    })
                    .map_err(|reason| {
                        refusal = Some(reason);
                        Failure::io(ErrorKind::Interrupted)
                    })
            });
            promoted.map_err(|error| refusal.unwrap_or_else(|| error.into()))?;
            let published = root.child(&name)?;
            if published.identity() != stage.identity() {
                return Err(Fault::Changed);
            }
            set.audit(&published, &root, version, key).map_err(fault)?;
            current()?;
            set.verify_snapshot(&published, &checked)
                .map_err(|_| Fault::Changed)?;
        }
        Ok(Fetch {
            root,
            vault: v.id,
            files,
            download,
            copies,
            reused,
            peak,
            baseline,
        })
    }
}
