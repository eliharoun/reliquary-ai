//! Read-only assessment over an immutable snapshot. No path opens or writes.
use crate::records::{self, Manifest, Pin};
use rlq_repair::{BLOCK, Hash, Index, Shard};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{self, Read, Seek},
};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Record(records::Fault),
    Io(io::ErrorKind),
    Os(i32),
    Conflict,
    Index,
    Cancelled,
    Insufficient(u64),
}
type Result<T> = std::result::Result<T, Error>;
impl From<records::Fault> for Error {
    fn from(e: records::Fault) -> Self {
        Self::Record(e)
    }
}
impl From<rlq_repair::Error> for Error {
    fn from(e: rlq_repair::Error) -> Self {
        match e {
            rlq_repair::Error::Io(k) => Self::Io(k),
            rlq_repair::Error::Os(n) => Self::Os(n),
            rlq_repair::Error::Cancelled => Self::Cancelled,
            _ => Self::Index,
        }
    }
}
pub const RECOVERY: &str = "repair/recovery.bin";

/// Only confirmed absence may return None. Propagate device and permission faults.
pub trait Snapshot {
    fn payload_names(&self) -> Result<BTreeSet<String>>;
    fn length(&self, path: &str) -> Result<Option<u64>>;
    fn read_exact(&self, path: &str, offset: u64, out: &mut [u8]) -> Result<()>;
}
/// Zero-based index position and the remaining distinct blocks needed there.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WindowDeficit {
    pub window: u64,
    pub blocks: u64,
}

fn note_deficit(rows: &mut Vec<WindowDeficit>, window: u64, blocks: usize) -> Result<()> {
    if blocks > 0 {
        rows.try_reserve(1)
            .map_err(|_| Error::Io(io::ErrorKind::OutOfMemory))?;
        rows.push(WindowDeficit {
            window,
            blocks: blocks as u64,
        });
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Assessment {
    pub affected_files: Vec<FileDifference>,
    pub omitted_files: u64,
    pub identity_confirmed: bool,
    pub index_valid: [bool; 2],
    pub sums_match: bool,
    pub extra: bool,
    pub lengths_changed: u64,
    pub long_files: u64,
    pub differing_files: u64,
    pub damaged_blocks: u64,
    pub damaged_recovery: u64,
    pub recovery_length_changed: bool,
    pub deficit: u64,
    pub deficit_windows: Vec<WindowDeficit>,
    pub windows: u64,
}
#[derive(Debug, PartialEq, Eq)]
pub struct FileDifference {
    pub path: String,
    pub expected_bytes: u64,
    pub actual_bytes: Option<u64>,
}
impl Assessment {
    // Retain bounded signed paths only. Length changes take precedence over
    // hash failures so a file is counted once, including empty files.
    fn note_file(&mut self, path: &str, expected_bytes: u64, actual_bytes: Option<u64>) {
        if self.affected_files.len() < 32 {
            self.affected_files.push(FileDifference {
                path: path.to_owned(),
                expected_bytes,
                actual_bytes,
            });
        } else {
            self.omitted_files += 1;
        }
    }
}
#[derive(Debug)]
pub struct Damage {
    pub window: u64,
    pub missing: Vec<usize>,
    pub recovery: Vec<usize>,
}
impl Damage {
    pub fn deficit(&self) -> usize {
        self.missing.len().saturating_sub(self.recovery.len())
    }
}
pub(crate) struct Entry {
    path: String,
    length: u64,
    hash: Hash,
}
#[cfg(unix)]
impl Entry {
    pub(crate) fn asset(path: String, length: u64, digest: &str) -> Result<Self> {
        Ok(Self {
            path,
            length,
            hash: hash(digest)?,
        })
    }
}
// Share the authenticated geometry without giving runtime files model pins.
pub(crate) struct Integrity<'a> {
    pub(crate) confirmed: bool,
    pub(crate) sums: &'a str,
    pub(crate) layout: rlq_repair::Layout,
    pub(crate) files: &'a [Entry],
    pub(crate) index: Hash,
    pub(crate) recovery: Hash,
}
pub struct Reference {
    pin: Pin,
    confirmed: bool,
    manifest: Manifest,
    files: Vec<Entry>,
    index: Hash,
    recovery: Hash,
}
pub(crate) fn hash(hex: &str) -> Result<Hash> {
    let mut out = [0; 32];
    if hex.len() != 64 {
        return Err(Error::Conflict);
    }
    for (dest, pair) in out.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
        *dest = u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| Error::Conflict)?, 16)
            .map_err(|_| Error::Conflict)?;
    }
    Ok(out)
}

impl Reference {
    pub fn new(
        vault: Uuid,
        public_key: &str,
        bytes: &[u8],
        signature: &str,
        known: Option<&Pin>,
    ) -> Result<Self> {
        let pin = records::authenticate(vault, &records::public(public_key)?, bytes, signature)?;
        if known.is_some() {
            pin.compare(known)?;
        }
        let manifest = Manifest::read(bytes)?;
        let mut files = Vec::new();
        for entry in manifest
            .data
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or(Error::Conflict)?
        {
            let path = entry
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or(Error::Conflict)?
                .to_owned();
            let length = entry
                .get("size")
                .and_then(|v| v.as_u64())
                .ok_or(Error::Conflict)?;
            let hash = hash(
                entry
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .ok_or(Error::Conflict)?,
            )?;
            files.push(Entry { path, length, hash });
        }
        let repair = manifest.data.get("repair").ok_or(Error::Conflict)?;
        let index = hash(
            repair
                .get("index_sha256")
                .and_then(|v| v.as_str())
                .ok_or(Error::Conflict)?,
        )?;
        let recovery = hash(
            repair
                .get("recovery_sha256")
                .and_then(|v| v.as_str())
                .ok_or(Error::Conflict)?,
        )?;
        Ok(Self {
            pin,
            confirmed: known.is_some(),
            manifest,
            files,
            index,
            recovery,
        })
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    #[cfg(any(unix, windows))]
    pub(crate) fn payload_hashes(&self) -> impl Iterator<Item = (&str, u64, Hash)> {
        self.files
            .iter()
            .map(|e| (e.path.as_str(), e.length, e.hash))
    }
    pub fn pin(&self) -> &Pin {
        &self.pin
    }
    fn integrity(&self) -> Integrity<'_> {
        Integrity {
            confirmed: self.confirmed,
            sums: &self.manifest.sums,
            layout: self.manifest.layout,
            files: &self.files,
            index: self.index,
            recovery: self.recovery,
        }
    }
    pub fn check<R: Read + Seek>(
        &self,
        source: &impl Snapshot,
        sums: Option<&[u8]>,
        indexes: [Option<R>; 2],
        report: impl FnMut(Damage) -> Result<()>,
    ) -> Result<Assessment> {
        self.integrity().check(source, sums, indexes, report)
    }
}
impl Integrity<'_> {
    pub fn check<R: Read + Seek>(
        &self,
        source: &impl Snapshot,
        sums: Option<&[u8]>,
        indexes: [Option<R>; 2],
        mut report: impl FnMut(Damage) -> Result<()>,
    ) -> Result<Assessment> {
        let mut result = Assessment {
            identity_confirmed: self.confirmed,
            sums_match: sums == Some(self.sums.as_bytes()),
            ..Assessment::default()
        };
        let mut chosen = None;
        for (slot, input) in result.index_valid.iter_mut().zip(indexes) {
            let Some(input) = input else { continue };
            match Index::verify(input, self.layout, self.index) {
                Ok(index) => {
                    *slot = true;
                    if chosen.is_none() {
                        chosen = Some(index)
                    }
                }
                Err(rlq_repair::Error::Invalid) => {}
                Err(other) => return Err(other.into()),
            }
        }
        let mut actual = source.payload_names()?;
        let mut lengths = Vec::new();
        for entry in self.files {
            let length = source.length(&entry.path)?;
            if actual.remove(&entry.path) != length.is_some() {
                return Err(Error::Conflict);
            }
            if length != Some(entry.length) {
                result.lengths_changed += 1;
                result.note_file(&entry.path, entry.length, length);
            }
            if length.is_some_and(|size| size > entry.length) {
                result.long_files += 1;
            }
            lengths.push(length);
            if entry.length == 0 && entry.hash != Hash::from(Sha256::digest([])) {
                return Err(Error::Conflict);
            }
        }
        result.extra = !actual.is_empty();
        let recovery_size = source.length(RECOVERY)?;
        result.recovery_length_changed = recovery_size != Some(self.layout.recovery_bytes());
        let Some(mut index) = chosen else {
            for (entry, len) in self.files.iter().zip(lengths) {
                if len != Some(entry.length) || whole(source, entry, &mut |_| Ok(()))? != entry.hash
                {
                    result.differing_files += 1;
                    if len == Some(entry.length) {
                        result.note_file(&entry.path, entry.length, len);
                    }
                }
            }
            // Without authenticated block hashes even intact-looking parity is untrusted.
            return Ok(result);
        };
        let mut blocks = self.files.iter().zip(lengths).flat_map(|(entry, len)| {
            (0..entry.length.div_ceil(BLOCK as u64)).map(move |i| {
                let offset = i * BLOCK as u64;
                let n = (entry.length - offset).min(BLOCK as u64);
                (entry, len, offset, n)
            })
        });
        let mut buf = [0; BLOCK];
        let mut sha = Sha256::new();
        let mut file_bad = false;
        let mut recovery_sha = Sha256::new();
        let mut recovery_offset = 0u64;
        for w in 0..self.layout.windows() {
            let window = index.window(w)?;
            let mut damage = Damage {
                window: w,
                missing: Vec::new(),
                recovery: Vec::new(),
            };
            for (id, expected) in window.iter() {
                match id {
                    Shard::Data(i) => {
                        let (entry, len, offset, n) = blocks.next().ok_or(Error::Conflict)?;
                        buf.fill(0);
                        let enough = len.is_some_and(|v| v >= offset + n);
                        if enough {
                            let part = buf.get_mut(..n as usize).ok_or(Error::Conflict)?;
                            source.read_exact(&entry.path, offset, part)?;
                            sha.update(part);
                        }
                        if !enough || blake3::hash(&buf).as_bytes() != expected {
                            damage.missing.push(i);
                            file_bad = true;
                        }
                        if offset + n == entry.length {
                            let matched = Hash::from(sha.finalize_reset()) == entry.hash;
                            if !file_bad && !matched {
                                return Err(Error::Conflict);
                            }
                            if file_bad {
                                result.differing_files += 1;
                                if len == Some(entry.length) {
                                    result.note_file(&entry.path, entry.length, len);
                                }
                            }
                            file_bad = false;
                        }
                    }
                    Shard::Recovery(j) => {
                        let end = recovery_offset
                            .checked_add(BLOCK as u64)
                            .ok_or(Error::Conflict)?;
                        if recovery_size.is_some_and(|len| len >= end) {
                            source.read_exact(RECOVERY, recovery_offset, &mut buf)?;
                            recovery_sha.update(buf);
                            if blake3::hash(&buf).as_bytes() == expected {
                                damage.recovery.push(j)
                            } else {
                                result.damaged_recovery += 1;
                            }
                        } else {
                            result.damaged_recovery += 1;
                        }
                        recovery_offset = end;
                    }
                }
            }
            result.windows += 1;
            result.damaged_blocks += damage.missing.len() as u64;
            note_deficit(&mut result.deficit_windows, damage.window, damage.deficit())?;
            result.deficit += damage.deficit() as u64;
            report(damage)?;
        }
        if blocks.next().is_some()
            || recovery_offset != self.layout.recovery_bytes()
            || (result.damaged_recovery == 0
                && Hash::from(recovery_sha.finalize()) != self.recovery)
        {
            return Err(Error::Conflict);
        }
        Ok(result)
    }
}

fn whole(
    source: &impl Snapshot,
    entry: &Entry,
    stage: &mut impl FnMut(Replacement<'_>) -> Result<()>,
) -> Result<Hash> {
    let mut buf = [0; BLOCK];
    let mut sha = Sha256::new();
    let mut offset = 0;
    while offset < entry.length {
        let n = (entry.length - offset).min(BLOCK as u64);
        let part = buf.get_mut(..n as usize).ok_or(Error::Conflict)?;
        source.read_exact(&entry.path, offset, part)?;
        sha.update(&*part);
        stage(Replacement {
            path: &entry.path,
            offset,
            bytes: part,
        })?;
        offset += n;
    }
    Ok(sha.finalize().into())
}

#[cfg(test)]
mod tests;

/// A verified original range, borrowed only for the current window.
pub struct Replacement<'a> {
    pub path: &'a str,
    pub offset: u64,
    pub bytes: &'a [u8],
}

impl Reference {
    /// Reconstruct only into a caller's private scratch sink. The snapshot and index
    /// must be stable. Approval, destination revalidation and final whole-file checks
    /// are separate requirements before committing any repair.
    pub fn reconstruct<R: Read + Seek>(
        &self,
        source: &impl Snapshot,
        sums: &[u8],
        input: R,
        emit: impl FnMut(Replacement<'_>) -> Result<()>,
    ) -> Result<Assessment> {
        self.integrity().reconstruct(source, sums, input, emit)
    }
}
impl Integrity<'_> {
    pub fn reconstruct<R: Read + Seek>(
        &self,
        source: &impl Snapshot,
        sums: &[u8],
        mut input: R,
        mut emit: impl FnMut(Replacement<'_>) -> Result<()>,
    ) -> Result<Assessment> {
        if !self.confirmed {
            return Err(Error::Record(records::Fault::Unconfirmed));
        }
        let report = self.check(source, Some(sums), [Some(&mut input), None], |_| Ok(()))?;
        if !report.index_valid.contains(&true) {
            return Err(Error::Index);
        }
        if !report.sums_match || report.long_files != 0 || report.extra {
            return Err(Error::Conflict);
        }
        if report.deficit != 0 {
            return Err(Error::Insufficient(report.deficit));
        }
        if report.damaged_blocks == 0 {
            return Ok(report);
        }
        let mut index = Index::verify(input, self.layout, self.index)?;
        let mut lengths = Vec::new();
        for entry in self.files {
            lengths.push(source.length(&entry.path)?);
        }
        let recovery = source.length(RECOVERY)?.unwrap_or(0);
        let mut positions = self.files.iter().zip(lengths).flat_map(|(entry, len)| {
            (0..entry.length.div_ceil(BLOCK as u64)).map(move |i| {
                let offset = i * BLOCK as u64;
                let n = (entry.length - offset).min(BLOCK as u64);
                (entry, offset, n, len.is_some_and(|v| v >= offset + n))
            })
        });
        let mut restored = 0u64;
        let mut scratch = [0; BLOCK];
        let mut base = 0u64;
        for w in 0..self.layout.windows() {
            let window = index.window(w)?;
            let mut rows = Vec::new();
            let mut damaged = false;
            let mut parity = 0u64;
            for (id, expected) in window.iter() {
                match id {
                    Shard::Data(_) => {
                        let (entry, offset, n, exists) = positions.next().ok_or(Error::Conflict)?;
                        if !exists {
                            damaged = true;
                        } else if !damaged {
                            scratch.fill(0);
                            source.read_exact(
                                &entry.path,
                                offset,
                                scratch.get_mut(..n as usize).ok_or(Error::Conflict)?,
                            )?;
                            damaged = blake3::hash(&scratch).as_bytes() != expected;
                        }
                        rows.push((entry, offset, n, exists));
                    }
                    Shard::Recovery(_) => parity += BLOCK as u64,
                }
            }
            if damaged {
                let read = |path: &str, offset: u64, out: &mut [u8]| {
                    source.read_exact(path, offset, out).map_err(decoder_error)
                };
                let fixed = window.restore(|id, buf| {
                    match id {
                        Shard::Data(i) => {
                            let (entry, offset, n, exists) =
                                *rows.get(i).ok_or(rlq_repair::Error::Invalid)?;
                            if !exists {
                                return Ok(false);
                            }
                            read(
                                &entry.path,
                                offset,
                                buf.get_mut(..n as usize)
                                    .ok_or(rlq_repair::Error::Invalid)?,
                            )?;
                        }
                        Shard::Recovery(j) => {
                            let offset = base
                                .checked_add(j as u64 * BLOCK as u64)
                                .ok_or(rlq_repair::Error::Overflow)?;
                            if recovery.saturating_sub(offset) < BLOCK as u64 {
                                return Ok(false);
                            }
                            read(RECOVERY, offset, buf)?;
                        }
                    }
                    Ok(true)
                })?;
                for (i, bytes) in fixed {
                    let (entry, offset, n, _) = *rows.get(i).ok_or(Error::Conflict)?;
                    emit(Replacement {
                        path: &entry.path,
                        offset,
                        bytes: bytes.get(..n as usize).ok_or(Error::Conflict)?,
                    })?;
                    restored += 1;
                }
            }
            base = base.checked_add(parity).ok_or(Error::Conflict)?;
        }
        if restored != report.damaged_blocks {
            return Err(Error::Conflict);
        }
        Ok(report)
    }
}

/// Results of verifying redundant metadata. A readable invalid copy remains
/// an authentication fault even when a different copy can support diagnosis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replica {
    Valid,
    Absent,
    Altered,
}
pub struct Evidence<'a> {
    pub record: Option<&'a [u8]>,
    pub signature: Option<&'a str>,
    pub record_copy: Option<&'a [u8]>,
    pub signature_copy: Option<&'a str>,
}
impl Evidence<'_> {
    pub fn diagnose(
        &self,
        vault: Uuid,
        key: &str,
        pin: Option<&Pin>,
    ) -> Result<(Reference, [Replica; 4])> {
        let mut chosen = None;
        for bytes in [self.record, self.record_copy].into_iter().flatten() {
            for sig in [self.signature, self.signature_copy].into_iter().flatten() {
                if let Ok(candidate) = Reference::new(vault, key, bytes, sig, None) {
                    if pin.is_some_and(|expected| expected != candidate.pin()) {
                        return Err(Error::Record(records::Fault::Conflict));
                    }
                    if chosen.is_some_and(|(old, _)| old != bytes) {
                        return Err(Error::Conflict);
                    }
                    chosen = Some((bytes, sig));
                }
            }
        }
        let (bytes, sig) = chosen.ok_or(Error::Record(records::Fault::Authentication))?;
        let compare = |value: Option<&[u8]>, expected: &[u8]| match value {
            None => Replica::Absent,
            Some(v) if v == expected => Replica::Valid,
            _ => Replica::Altered,
        };
        let status = [
            compare(self.record, bytes),
            compare(self.signature.map(str::as_bytes), sig.as_bytes()),
            compare(self.record_copy, bytes),
            compare(self.signature_copy.map(str::as_bytes), sig.as_bytes()),
        ];
        let trusted = if status.contains(&Replica::Altered) {
            None
        } else {
            pin
        };
        Ok((Reference::new(vault, key, bytes, sig, trusted)?, status))
    }
}

/// Independent incoming evidence. A failure leaves all sinks uncommitted.
pub struct Incoming<'a> {
    pub path: &'a str,
    pub length: u64,
    pub sha256: Hash,
}
pub fn protect(
    source: &impl Snapshot,
    expected: &[Incoming<'_>],
    recovery: &mut impl io::Write,
    index: &mut impl io::Write,
    spool: &mut (impl io::Write + Read + Seek),
) -> Result<rlq_repair::Seal> {
    let mut names = source.payload_names()?;
    if !crate::paths::distinct(expected.iter().map(|f| f.path))
        || !expected
            .windows(2)
            .all(|w| matches!(w,[a,b] if a.path<b.path))
    {
        return Err(Error::Conflict);
    }
    let mut lengths = Vec::new();
    for e in expected {
        if !e.path.starts_with("files/")
            || !names.remove(e.path)
            || source.length(e.path)? != Some(e.length)
            || (e.length == 0 && e.sha256 != Hash::from(Sha256::digest([])))
        {
            return Err(Error::Conflict);
        }
        lengths.push(e.length);
    }
    if !names.is_empty() {
        return Err(Error::Conflict);
    }
    let mut sha = Sha256::new();
    let result = rlq_repair::encode(
        &lengths,
        |i, offset, buf| {
            let e = expected.get(i).ok_or(rlq_repair::Error::Invalid)?;
            source
                .read_exact(e.path, offset, buf)
                .map_err(decoder_error)?;
            sha.update(&*buf);
            if offset.checked_add(buf.len() as u64) == Some(e.length)
                && Hash::from(sha.finalize_reset()) != e.sha256
            {
                return Err(rlq_repair::Error::Invalid);
            }
            Ok(())
        },
        recovery,
        index,
        spool,
    );
    match result {
        Err(rlq_repair::Error::Invalid) => Err(Error::Conflict),
        other => Ok(other?),
    }
}

impl Reference {
    /// Rebuild into fresh private sinks only. A mismatch invalidates both outputs.
    pub fn rebuild(
        &self,
        source: &impl Snapshot,
        recovery: &mut impl io::Write,
        index: &mut impl io::Write,
        spool: &mut (impl io::Write + Read + Seek),
    ) -> Result<()> {
        if !self.confirmed {
            return Err(Error::Record(records::Fault::Unconfirmed));
        }
        let files = self
            .files
            .iter()
            .map(|f| Incoming {
                path: &f.path,
                length: f.length,
                sha256: f.hash,
            })
            .collect::<Vec<_>>();
        let seal = protect(source, &files, recovery, index, spool)?;
        if self.index != seal.index_hash || self.recovery != seal.recovery_hash {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

// Keep at most 16 MiB of donor bytes per window. Larger deficits only
// need the chosen donor and authenticated digest for each further position.
// The sliced decoder can reread these positions without adding new donors.
enum DonorBlock<'a, S> {
    Cached(Vec<u8>),
    Reread(&'a S, Hash),
}

pub(crate) fn decoder_error(error: Error) -> rlq_repair::Error {
    match error {
        Error::Io(k) => rlq_repair::Error::Io(k),
        Error::Os(n) => rlq_repair::Error::Os(n),
        Error::Cancelled => rlq_repair::Error::Cancelled,
        _ => rlq_repair::Error::Invalid,
    }
}

#[derive(Debug, Default)]
pub struct Rescue {
    pub source_bytes: u64,
    pub donor_bytes: u64,
    pub reconstructed: u64,
}
impl Reference {
    /// Only for an unpublished destination. Recheck every signed length and
    /// SHA-256 as bytes are staged, without consulting unauthenticated parity.
    #[cfg(unix)]
    pub(crate) fn copy_whole(
        &self,
        source: &impl Snapshot,
        mut stage: impl FnMut(Replacement<'_>) -> Result<()>,
    ) -> Result<Rescue> {
        if !self.confirmed {
            return Err(Error::Record(records::Fault::Unconfirmed));
        }
        for file in &self.files {
            if source.length(&file.path)? != Some(file.length)
                || whole(source, file, &mut stage)? != file.hash
            {
                return Err(Error::Conflict);
            }
        }
        Ok(Rescue {
            source_bytes: self
                .files
                .iter()
                .try_fold(0u64, |n, f| n.checked_add(f.length).ok_or(Error::Conflict))?,
            ..Rescue::default()
        })
    }

    #[cfg(unix)]
    pub(crate) fn valid_index(&self, reader: impl Read + Seek) -> Result<bool> {
        match Index::verify(reader, self.manifest.layout, self.index) {
            Ok(_) => Ok(true),
            Err(rlq_repair::Error::Invalid) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Count distinct positions across all windows without staging or decoding.
    #[cfg(any(unix, windows))]
    pub(crate) fn deficit<S: Snapshot>(
        &self,
        source: &S,
        donors: &[&S],
        reader: impl Read + Seek,
    ) -> Result<Vec<WindowDeficit>> {
        let mut shortages = Vec::new();
        self.traverse::<false, _, _>(source, donors, reader, Some(&mut shortages), |_| Ok(()))?;
        Ok(shortages)
    }

    /// Donor metadata and identities must be checked by the host. This method
    /// verifies every supplied byte against the reference index independently.
    /// The sink must be a fresh unpublished staging tree, verified before promotion.
    pub fn rescue<R: Read + Seek, S: Snapshot>(
        &self,
        source: &S,
        donors: &[&S],
        reader: R,
        stage: impl FnMut(Replacement<'_>) -> Result<()>,
    ) -> Result<Rescue> {
        self.traverse::<false, _, _>(source, donors, reader, None, stage)
    }

    /// Stream authenticated, unpadded output in manifest order. Keep only
    /// the running digest across windows. Empty files have no index rows.
    #[cfg(any(unix, windows))]
    pub(crate) fn verify_rescue<R: Read + Seek, S: Snapshot>(
        &self,
        source: &S,
        donors: &[&S],
        reader: R,
    ) -> Result<Rescue> {
        let empty = Hash::from(Sha256::digest([]));
        if self.files.iter().any(|f| f.length == 0 && f.hash != empty) {
            return Err(Error::Conflict);
        }
        let mut files = self.files.iter().filter(|f| f.length != 0);
        let mut current = files.next();
        let mut offset = 0u64;
        let mut sha = Sha256::new();
        let report = self.traverse::<true, _, _>(source, donors, reader, None, |part| {
            let file = current.ok_or(Error::Conflict)?;
            if part.path != file.path || part.offset != offset {
                return Err(Error::Conflict);
            }
            offset = offset
                .checked_add(part.bytes.len() as u64)
                .filter(|&n| n <= file.length)
                .ok_or(Error::Conflict)?;
            sha.update(part.bytes);
            if offset == file.length {
                if Hash::from(sha.finalize_reset()) != file.hash {
                    return Err(Error::Conflict);
                }
                current = files.next();
                offset = 0;
            }
            Ok(())
        })?;
        if current.is_some() {
            return Err(Error::Conflict);
        }
        Ok(report)
    }

    fn traverse<const ORDERED: bool, R: Read + Seek, S: Snapshot>(
        &self,
        source: &S,
        donors: &[&S],
        mut reader: R,
        mut measure: Option<&mut Vec<WindowDeficit>>,
        mut stage: impl FnMut(Replacement<'_>) -> Result<()>,
    ) -> Result<Rescue> {
        if !self.confirmed {
            return Err(Error::Record(records::Fault::Unconfirmed));
        }
        let mut result = Rescue::default();
        let mut index = Index::verify(&mut reader, self.manifest.layout, self.index)?;
        let mut positions = self.files.iter().flat_map(|e| {
            (0..e.length.div_ceil(BLOCK as u64)).map(move |i| {
                let offset = i * BLOCK as u64;
                (
                    e.path.as_str(),
                    offset,
                    (e.length - offset).min(BLOCK as u64) as usize,
                )
            })
        });
        let mut parity_base = 0;
        for w in 0..self.manifest.layout.windows() {
            let window = index.window(w)?;
            let mut rows = Vec::new();
            let mut missing = Vec::new();
            let mut good = 0usize;
            let mut buf = [0; BLOCK];
            let mut parity_bytes = 0;
            let mut prefix = 0;
            for (id, hash) in window.iter() {
                let (path, offset, n) = match id {
                    Shard::Data(_) => {
                        let row = positions.next().ok_or(Error::Conflict)?;
                        rows.push(row);
                        row
                    }
                    Shard::Recovery(_) => {
                        let pos = parity_base + parity_bytes;
                        parity_bytes += BLOCK as u64;
                        (RECOVERY, pos, BLOCK)
                    }
                };
                buf.fill(0);
                let present = source
                    .length(path)?
                    .is_some_and(|len| len >= offset + n as u64);
                if present {
                    source.read_exact(path, offset, buf.get_mut(..n).ok_or(Error::Conflict)?)?;
                    result.source_bytes = result
                        .source_bytes
                        .checked_add(n as u64)
                        .ok_or(Error::Conflict)?;
                }
                if present && blake3::hash(&buf).as_bytes() == hash {
                    good += 1;
                    if let Shard::Data(i) = id
                        && (!ORDERED || i == prefix)
                    {
                        stage(Replacement {
                            path,
                            offset,
                            bytes: buf.get(..n).ok_or(Error::Conflict)?,
                        })?;
                        prefix += 1;
                    }
                } else {
                    missing.push((id, path, offset, n, *hash));
                }
            }
            let mut replacements = std::collections::BTreeMap::new();
            let mut parity_replacements = std::collections::BTreeMap::new();
            let mut missing_data = missing
                .iter()
                .filter(|r| matches!(r.0, Shard::Data(_)))
                .count();
            for (id, path, offset, n, hash) in missing {
                if good >= rows.len() {
                    break;
                }
                for donor in donors {
                    if donor
                        .length(path)?
                        .is_none_or(|len| len < offset + n as u64)
                    {
                        continue;
                    }
                    buf.fill(0);
                    donor.read_exact(path, offset, buf.get_mut(..n).ok_or(Error::Conflict)?)?;
                    result.donor_bytes = result
                        .donor_bytes
                        .checked_add(n as u64)
                        .ok_or(Error::Conflict)?;
                    if blake3::hash(&buf).as_bytes() != &hash {
                        continue;
                    }
                    if measure.is_some() {
                        good += 1;
                        break;
                    }
                    let block = if replacements.len() + parity_replacements.len() < 256 {
                        let mut bytes = Vec::new();
                        bytes
                            .try_reserve_exact(BLOCK)
                            .map_err(|_| Error::Io(io::ErrorKind::OutOfMemory))?;
                        bytes.extend_from_slice(&buf);
                        DonorBlock::Cached(bytes)
                    } else {
                        DonorBlock::Reread(*donor, hash)
                    };
                    match id {
                        Shard::Data(i) => {
                            missing_data -= 1;
                            if !ORDERED {
                                stage(Replacement {
                                    path,
                                    offset,
                                    bytes: buf.get(..n).ok_or(Error::Conflict)?,
                                })?;
                            }
                            replacements.insert(i, block);
                        }
                        Shard::Recovery(i) => {
                            parity_replacements.insert(i, block);
                        }
                    }
                    good += 1;
                    break;
                }
            }
            if let Some(shortages) = measure.as_deref_mut() {
                note_deficit(shortages, w, rows.len().saturating_sub(good))?;
                parity_base += parity_bytes;
                continue;
            }
            if good < rows.len() {
                return Err(Error::Insufficient((rows.len() - good) as u64));
            }
            if missing_data > 0 {
                let recovered = window.restore(|id, out| {
                    let cached = match id {
                        Shard::Data(i) => replacements.get(&i),
                        Shard::Recovery(i) => parity_replacements.get(&i),
                    };
                    if let Some(DonorBlock::Cached(bytes)) = cached {
                        out.copy_from_slice(bytes);
                        return Ok(true);
                    }
                    let file = match cached {
                        Some(DonorBlock::Reread(donor, _)) => *donor,
                        _ => source,
                    };
                    let (path, offset, n) = match id {
                        Shard::Data(i) => *rows.get(i).ok_or(rlq_repair::Error::Invalid)?,
                        Shard::Recovery(j) => {
                            (RECOVERY, parity_base + j as u64 * BLOCK as u64, BLOCK)
                        }
                    };
                    if file
                        .length(path)
                        .map_err(decoder_error)?
                        .is_none_or(|len| len < offset + n as u64)
                    {
                        if cached.is_some() {
                            return Err(rlq_repair::Error::Invalid);
                        }
                        return Ok(false);
                    }
                    file.read_exact(
                        path,
                        offset,
                        out.get_mut(..n).ok_or(rlq_repair::Error::Invalid)?,
                    )
                    .map_err(decoder_error)?;
                    if let Some(DonorBlock::Reread(_, hash)) = cached {
                        result.donor_bytes = result
                            .donor_bytes
                            .checked_add(n as u64)
                            .ok_or(rlq_repair::Error::Overflow)?;
                        if blake3::hash(out).as_bytes() != hash {
                            return Err(rlq_repair::Error::Invalid);
                        }
                    } else {
                        result.source_bytes = result
                            .source_bytes
                            .checked_add(n as u64)
                            .ok_or(rlq_repair::Error::Overflow)?;
                    }
                    Ok(true)
                })?;
                if ORDERED && recovered.len() != missing_data {
                    return Err(Error::Conflict);
                }
                for (i, bytes) in recovered {
                    if ORDERED {
                        if i < prefix || replacements.insert(i, DonorBlock::Cached(bytes)).is_some()
                        {
                            return Err(Error::Conflict);
                        }
                    } else {
                        let (path, offset, n) = *rows.get(i).ok_or(Error::Conflict)?;
                        stage(Replacement {
                            path,
                            offset,
                            bytes: bytes.get(..n).ok_or(Error::Conflict)?,
                        })?;
                    }
                    result.reconstructed += 1;
                }
            }
            if ORDERED && prefix < rows.len() {
                // Everything before the first gap has already been hashed.
                // Reuse the decoder's output and bounded donor cache. Re-read
                // other blocks rather than buffering an entire 256 MiB window.
                for (id, hash) in window.iter().skip(prefix) {
                    let Shard::Data(i) = id else { break };
                    let (path, offset, n) = *rows.get(i).ok_or(Error::Conflict)?;
                    let padded = match replacements.get(&i) {
                        Some(DonorBlock::Cached(bytes)) => bytes.as_slice(),
                        block => {
                            let (file, count) = match block {
                                Some(DonorBlock::Reread(donor, _)) => {
                                    (*donor, &mut result.donor_bytes)
                                }
                                _ => (source, &mut result.source_bytes),
                            };
                            buf.fill(0);
                            file.read_exact(
                                path,
                                offset,
                                buf.get_mut(..n).ok_or(Error::Conflict)?,
                            )?;
                            *count = count.checked_add(n as u64).ok_or(Error::Conflict)?;
                            buf.as_slice()
                        }
                    };
                    if padded.len() != BLOCK
                        || padded
                            .get(n..)
                            .ok_or(Error::Conflict)?
                            .iter()
                            .any(|&b| b != 0)
                        || blake3::hash(padded).as_bytes() != hash
                    {
                        return Err(Error::Conflict);
                    }
                    stage(Replacement {
                        path,
                        offset,
                        bytes: padded.get(..n).ok_or(Error::Conflict)?,
                    })?;
                }
            }
            parity_base += parity_bytes;
        }
        Ok(result)
    }
}

#[cfg(unix)]
impl Reference {
    pub(crate) fn compatible(&self, other: &Self) -> bool {
        self.pin.content == other.pin.content
            && self.index == other.index
            && self.manifest.sums == other.manifest.sums
            && self
                .files
                .iter()
                .map(|e| e.length)
                .eq(other.files.iter().map(|e| e.length))
    }
    pub(crate) fn recovery_digest(&self) -> Hash {
        self.recovery
    }
    pub(crate) fn index_digest(&self) -> Hash {
        self.index
    }
    pub(crate) fn empty_paths(&self) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .filter(|f| f.length == 0)
            .map(|f| f.path.as_str())
    }
}
