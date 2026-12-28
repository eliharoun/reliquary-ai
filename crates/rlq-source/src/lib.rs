#![forbid(unsafe_code)]
//! Offline Hub contract and bounded transfer protocol. No ambient network access.
use rlq_vault::{
    paths,
    records::{self, hex_digest},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Restricted,
    Throttled,
    Unavailable,
    Interrupted,
    Replan,
    Restart,
    Storage,
    InsufficientSpace,
    StorageIssue(rlq_vault::fsx::StorageIssue),
    Cancelled,
    Mismatch,
}
impl From<rlq_vault::fsx::Failure> for Error {
    fn from(failure: rlq_vault::fsx::Failure) -> Self {
        if let Some(issue) = failure.storage_issue() {
            Self::StorageIssue(issue)
        } else if failure.capacity_limit() {
            Self::InsufficientSpace
        } else {
            Self::Storage
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, PartialEq, Eq, Clone, Serialize)]
pub enum Evidence {
    Sha256(String),
    Git1(String),
    Git256(String),
}
#[derive(Debug, PartialEq, Eq, Clone, Serialize)]
pub struct RemoteFile {
    pub repo: String,
    pub revision: String,
    pub path: String,
    pub size: u64,
    pub hash: Option<Evidence>,
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn escape(s: &str) -> String {
    let mut result = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            result.push(b as char)
        } else {
            result.push_str(&format!("%{b:02X}"))
        }
    }
    result
}
impl RemoteFile {
    pub fn request(&self) -> Result<String> {
        if self.repo.split('/').count() != 2
            || !paths::valid(&self.repo)
            || !paths::valid(&self.path)
            || !hex(&self.revision, 40)
        {
            return Err(Error::Invalid);
        }
        Ok(format!(
            "/{}/resolve/{}/{}",
            escape(&self.repo),
            self.revision,
            escape(&self.path)
        ))
    }
}
pub fn resolve(repo: &str, bytes: &[u8]) -> Result<Vec<RemoteFile>> {
    let v = records::parse(bytes).map_err(|_| Error::Invalid)?;
    if v.get("gated").and_then(|v| v.as_bool()) != Some(false)
        || v.get("private").is_some_and(|x| x.as_bool() != Some(false))
    {
        return Err(Error::Restricted);
    }
    if v.get("id").is_some_and(|id| id.as_str() != Some(repo)) {
        return Err(Error::Replan);
    }
    let revision = v
        .get("sha")
        .and_then(|v| v.as_str())
        .ok_or(Error::Invalid)?;
    let mut files = Vec::new();
    for entry in v
        .get("siblings")
        .and_then(|v| v.as_array())
        .ok_or(Error::Invalid)?
    {
        let path = entry
            .get("rfilename")
            .and_then(|v| v.as_str())
            .ok_or(Error::Invalid)?;
        let size = entry
            .get("size")
            .and_then(|v| v.as_u64())
            .ok_or(Error::Invalid)?;
        let hash = if let Some(lfs) = entry.get("lfs").filter(|v| !v.is_null()) {
            let value = lfs
                .get("sha256")
                .and_then(|v| v.as_str())
                .ok_or(Error::Invalid)?;
            if !hex(value, 64) || lfs.get("size").is_some_and(|n| n.as_u64() != Some(size)) {
                return Err(Error::Invalid);
            }
            Some(Evidence::Sha256(value.into()))
        } else {
            match entry.get("blobId").and_then(|v| v.as_str()) {
                Some(s) if hex(s, 40) => Some(Evidence::Git1(s.into())),
                Some(s) if hex(s, 64) => Some(Evidence::Git256(s.into())),
                _ => None,
            }
        };
        let file = RemoteFile {
            repo: repo.into(),
            revision: revision.into(),
            path: path.into(),
            size,
            hash,
        };
        file.request()?;
        files.push(file);
    }
    if files.is_empty() || !paths::distinct(files.iter().map(|f| f.path.as_str())) {
        return Err(Error::Invalid);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub struct Response<'a> {
    pub status: u16,
    pub restriction: bool,
    pub encoding: Option<String>,
    pub range: Option<String>,
    pub body: Box<dyn Read + 'a>,
}
pub trait RangeSource<F = RemoteFile> {
    /// Only transports that can reopen the same immutable suffix may retry.
    fn interrupted(&mut self) -> Result<()> {
        Err(Error::Interrupted)
    }
    fn committed(&mut self) {}
    /// A retry directory may have been created by a server ignoring ranges.
    fn isolated_retry(&mut self, _file: &F) -> Result<()> {
        Ok(())
    }
    /// Only recheck the exact approved revision. Never follow a moving branch.
    fn revalidate(&mut self, _file: &F) -> Result<()> {
        Ok(())
    }
    /// Only sources that can constrain the wire request to the damaged range
    /// may replace bytes inside a committed prefix.
    fn replacement(&mut self, _file: &F, _range: Range<u64>) -> Result<Response<'_>> {
        Err(Error::Restart)
    }
    fn open(&mut self, file: &F, range: Range<u64>) -> Result<Response<'_>>;
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub identity: String,
    pub start: u64,
    pub end: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer: Option<TransferRecord>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferRecord {
    job_id: String,
    revision: String,
    validator: String,
    size: u64,
    generation: u64,
}
pub trait Sink {
    fn checkpoints(&self) -> Result<Vec<Checkpoint>>;
    /// Sinks without a separate length check must read every claimed range.
    fn stored_limit(&self) -> Result<u64> {
        Ok(u64::MAX)
    }
    /// Only credit these bytes after successful rehash and file verification.
    fn present_end(&self) -> Result<u64> {
        let limit = self.stored_limit()?;
        Ok(self
            .checkpoints()?
            .iter()
            .take_while(|p| p.end <= limit)
            .last()
            .map_or(0, |p| p.end))
    }
    fn read(&self, start: u64, buf: &mut [u8]) -> Result<()>;
    /// Persist bytes, sync, then replace the checkpoint atomically.
    fn commit(&mut self, part: Checkpoint, data: &[u8]) -> Result<()>;
}
const CHUNK: u64 = 8 << 20;

pub fn validate(response: &Response<'_>, range: Range<u64>, size: u64) -> Result<()> {
    if response.restriction || matches!(response.status, 401 | 403 | 407 | 451) {
        return Err(Error::Restricted);
    }
    if range.start >= range.end || range.end > size {
        return Err(Error::Invalid);
    }
    match response.status {
        206 => {}
        200 => return Err(Error::Restart),
        416 => return Err(Error::Replan),
        429 => return Err(Error::Throttled),
        _ => return Err(Error::Unavailable),
    }
    let expected = format!("bytes {}-{}/{}", range.start, range.end - 1, size);
    if response.range.as_ref() != Some(&expected)
        || response
            .encoding
            .as_deref()
            .is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// One active range per worker. Each part belongs to one approved immutable file.
/// Require a trusted publisher digest for this resumable path.
pub fn transfer(
    file: &RemoteFile,
    source: &mut impl RangeSource,
    sink: &mut impl Sink,
    poll: impl FnMut() -> Result<()>,
) -> Result<String> {
    transfer_reporting(uuid::Uuid::now_v7(), file, source, sink, poll, |_| {})
        .map(|(_, digest)| digest)
}

fn transfer_reporting(
    job: uuid::Uuid,
    file: &RemoteFile,
    source: &mut impl RangeSource,
    sink: &mut impl Sink,
    poll: impl FnMut() -> Result<()>,
    report: impl FnMut(u64),
) -> Result<(u64, String)> {
    file.request()?;
    let evidence = file.hash.as_ref().ok_or(Error::Restart)?;
    let identity = records::digest(&serde_json::to_vec(file).map_err(|_| Error::Invalid)?);
    transfer_pinned(
        Pinned {
            file,
            evidence,
            identity,
            revision: &file.revision,
            validator: records::digest(&serde_json::to_vec(evidence).map_err(|_| Error::Invalid)?),
            job,
            size: file.size,
        },
        source,
        sink,
        poll,
        report,
    )
}
struct Pinned<'a, F> {
    file: &'a F,
    evidence: &'a Evidence,
    identity: String,
    revision: &'a str,
    validator: String,
    job: uuid::Uuid,
    size: u64,
}
fn transfer_pinned<F>(
    pinned: Pinned<'_, F>,
    source: &mut impl RangeSource<F>,
    sink: &mut impl Sink,
    mut poll: impl FnMut() -> Result<()>,
    mut report: impl FnMut(u64),
) -> Result<(u64, String)> {
    let Pinned {
        file,
        evidence,
        identity,
        revision,
        validator,
        job,
        size,
    } = pinned;
    let job_id = job.to_string();
    records::id(&job_id).map_err(|_| Error::Invalid)?;
    let mut digests = FileDigests::new(size, evidence);
    let mut buf = vec![0; CHUNK as usize];
    let mut start = 0u64;
    let limit = sink.stored_limit()?;
    let mut claimed = 0;
    let mut generation = 0u64;
    let parts = sink.checkpoints()?;
    let mut reused = 0;
    let mut damaged = false;
    let mut any_intact = false;
    for part in &parts {
        poll()?;
        generation = generation.checked_add(1).ok_or(Error::Invalid)?;
        if let Some(previous) = &part.transfer {
            if records::id(&previous.job_id).is_err()
                || previous.revision != revision
                || previous.validator != validator
                || previous.size != size
                || previous.generation < generation
                || previous.generation == u64::MAX
            {
                return Err(Error::Replan);
            }
            generation = previous.generation;
        }
        if part.identity != identity
            || !hex(&part.sha256, 64)
            || part.start != claimed
            || part.end <= claimed
            || part.end != claimed.saturating_add(CHUNK).min(size)
        {
            return Err(Error::Replan);
        }
        // Check identity and geometry even for a missing suffix. Only fully
        // present ranges can contribute to the running file digest.
        claimed = part.end;
        if claimed > limit {
            continue;
        }
        let bytes = buf
            .get_mut(..(part.end - part.start) as usize)
            .ok_or(Error::Invalid)?;
        sink.read(part.start, bytes)?;
        if records::digest(bytes) != part.sha256 {
            damaged = true;
            continue;
        }
        any_intact = true;
        if !damaged {
            reused += part.end - part.start;
            digests.update(bytes);
            start = part.end;
            report(start);
        }
    }
    if damaged && !any_intact {
        return Err(Error::Restart);
    }
    // Revisit the suffix in file order. Only a matching replacement can
    // advance the digest past a gap. Rehash later claims before using them.
    let mut suffix = parts
        .iter()
        .skip_while(move |part| part.end <= start)
        .take_while(|part| part.end <= limit);
    while start < size {
        poll()?;
        let end = start.saturating_add(CHUNK).min(size);
        let bytes = buf
            .get_mut(..(end - start) as usize)
            .ok_or(Error::Invalid)?;
        let replacement = suffix.next();
        if let Some(previous) = replacement {
            sink.read(start, bytes)?;
            if records::digest(bytes) == previous.sha256 {
                reused += end - start;
                digests.update(bytes);
                report(end);
                start = end;
                continue;
            }
        }
        generation = generation
            .checked_add(1)
            .filter(|n| *n < u64::MAX)
            .ok_or(Error::Replan)?;
        loop {
            let outcome = (|| {
                let mut response = if replacement.is_some() {
                    source.replacement(file, start..end)?
                } else {
                    source.open(file, start..end)?
                };
                validate(&response, start..end, size)?;
                for piece in bytes.chunks_mut(65536) {
                    poll()?;
                    response
                        .body
                        .read_exact(piece)
                        .map_err(|_| Error::Interrupted)?;
                }
                if response
                    .body
                    .read(&mut [0])
                    .map_err(|_| Error::Interrupted)?
                    != 0
                {
                    return Err(Error::Invalid);
                }
                Ok(())
            })();
            match outcome {
                Err(Error::Replan) => {
                    poll()?;
                    source.revalidate(file)?;
                    return Err(Error::Replan);
                }
                Err(Error::Interrupted) => {
                    poll()?;
                    source.interrupted()?;
                }
                other => {
                    other?;
                    break;
                }
            }
        }
        // The final read can block after the previous writer check.
        poll()?;
        let sha256 = records::digest(bytes);
        if replacement.is_some_and(|part| part.sha256 != sha256) {
            return Err(Error::Restart);
        }
        digests.update(bytes);
        sink.commit(
            Checkpoint {
                identity: identity.clone(),
                start,
                end,
                sha256,
                transfer: Some(TransferRecord {
                    job_id: job_id.clone(),
                    revision: revision.to_owned(),
                    validator: validator.clone(),
                    size,
                    generation,
                }),
            },
            bytes,
        )?;
        source.committed();
        report(end);
        start = end;
    }
    Ok((reused, digests.finish()?))
}

struct FileDigests<'a> {
    evidence: &'a Evidence,
    local: Sha256,
    git1: sha1::Sha1,
    git256: Sha256,
}
impl<'a> FileDigests<'a> {
    fn new(size: u64, evidence: &'a Evidence) -> Self {
        let prefix = format!("blob {size}\0");
        Self {
            local: Sha256::new(),
            git1: sha1::Sha1::new_with_prefix(&prefix),
            git256: Sha256::new_with_prefix(&prefix),
            evidence,
        }
    }
    fn update(&mut self, bytes: &[u8]) {
        self.local.update(bytes);
        match self.evidence {
            Evidence::Git1(_) => self.git1.update(bytes),
            Evidence::Git256(_) => self.git256.update(bytes),
            _ => {}
        }
    }
    fn finish(self) -> Result<String> {
        self.finish_bytes().map(hex_digest)
    }
    fn finish_bytes(self) -> Result<[u8; 32]> {
        let Self {
            local,
            git1,
            git256,
            evidence,
        } = self;
        let digest = local.finalize().into();
        let matched = match evidence {
            Evidence::Sha256(s) => s == &hex_digest(digest),
            Evidence::Git256(s) => s == &hex_digest(git256.finalize().into()),
            Evidence::Git1(s) => {
                s == &git1
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            }
        };
        if !matched {
            return Err(Error::Mismatch);
        }
        Ok(digest)
    }
}

impl RemoteFile {
    /// Check a sealed file against the same publisher evidence as the
    /// download, including the Git object header. Return the raw SHA-256.
    pub fn verify_existing(
        &self,
        mut reader: impl Read,
        mut poll: impl FnMut() -> Result<()>,
    ) -> Result<String> {
        let mut digests = FileDigests::new(self.size, self.hash.as_ref().ok_or(Error::Invalid)?);
        let mut remaining = self.size;
        let mut buffer = [0; 65536];
        while remaining > 0 {
            poll()?;
            let count = remaining.min(buffer.len() as u64) as usize;
            let part = buffer.get_mut(..count).ok_or(Error::Invalid)?;
            reader.read_exact(part).map_err(|_| Error::Storage)?;
            digests.update(part);
            remaining -= count as u64;
        }
        if reader.read(&mut [0]).map_err(|_| Error::Storage)? != 0 {
            return Err(Error::Mismatch);
        }
        digests.finish()
    }
}

#[cfg(unix)]
impl Sink for rlq_vault::fsx::Part<'_> {
    fn stored_limit(&self) -> Result<u64> {
        self.stored_len().map_err(Error::from)
    }
    fn checkpoints(&self) -> Result<Vec<Checkpoint>> {
        let Some(raw) = self.sidecar()? else {
            return Ok(Vec::new());
        };
        serde_json::from_slice(&raw).map_err(|_| Error::Invalid)
    }
    fn read(&self, start: u64, buf: &mut [u8]) -> Result<()> {
        self.read(start, buf).map_err(Error::from)
    }
    fn commit(&mut self, part: Checkpoint, data: &[u8]) -> Result<()> {
        let mut parts = self.checkpoints()?;
        let limit = self.stored_limit()?;
        // Keep the old sidecar until the replacement range has synced.
        if let Some(i) = parts.iter().position(|p| p.end > limit) {
            parts.truncate(i);
        }
        let start = part.start;
        if part.end.checked_sub(start) != Some(data.len() as u64)
            || part.sha256 != records::digest(data)
        {
            return Err(Error::Invalid);
        }
        let mut part = part;
        let transfer = part.transfer.take();
        if parts.last().map_or(0, |p| p.end) == start {
            parts.push(part);
        } else if !parts.iter().any(|old| {
            old.start == start
                && old.end == part.end
                && old.identity == part.identity
                && old.sha256 == part.sha256
        }) {
            return Err(Error::Invalid);
        }
        // A repaired interior range preserves every later complete claim.
        for old in &mut parts {
            old.transfer = None;
        }
        parts.last_mut().ok_or(Error::Invalid)?.transfer = transfer;
        let raw = serde_json::to_vec(&parts).map_err(|_| Error::Invalid)?;
        self.commit(start, data, &raw).map_err(Error::from)
    }
}

#[cfg(unix)]
pub mod import;
pub mod web;

#[cfg(feature = "https")]
pub mod hub;

#[cfg(feature = "https")]
pub mod local_chat;
