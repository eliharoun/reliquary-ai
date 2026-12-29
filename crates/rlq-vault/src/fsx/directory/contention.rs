//! Parse the local writer record and report contention without exposing host IDs.
use super::*;
use crate::records;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    pid: std::num::NonZeroU32,
    host: String,
    instance: String,
    started_at: String,
}

pub(super) fn writer_record(bytes: &[u8]) -> Result<(uuid::Uuid, uuid::Uuid, jiff::Timestamp)> {
    let record: Record = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let Record {
        pid: _pid,
        host,
        instance,
        started_at,
    } = record;
    let host = records::id(&host).map_err(|_| INVALID)?;
    let id = records::id(&instance).map_err(|_| INVALID)?;
    let started: jiff::Timestamp = started_at.parse().map_err(|_| INVALID)?;
    ensure(started.to_string() == started_at)?;
    Ok((host, id, started))
}

impl Directory {
    pub(super) fn contended_writer(&self, file: &File) -> Result<super::super::WriterInfo> {
        self.same("lock", file)?;
        let before = Stamp::read(file)?;
        ensure((1..=4096).contains(&before.len))?;
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        ensure(bytes.len() as u64 == before.len)?;
        let (_, id, started) = writer_record(&bytes)?;
        // A new pseudonym per acquisition avoids tracking a host across vaults.
        let digest = records::digest(id.as_bytes());
        let owner =
            u64::from_str_radix(digest.get(..16).ok_or(INVALID)?, 16).map_err(|_| INVALID)?;
        // Recheck contention on the very same description. If released, drop
        // the temporary guard immediately and never write or retry the action.
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => (),
            Ok(()) => {
                file.unlock()?;
                return Err(INVALID);
            }
            Err(_) => return Err(INVALID),
        }
        ensure(before == Stamp::read(file)?)?;
        self.same("lock", file)?;
        self.verify()?;
        Ok(super::super::WriterInfo {
            owner,
            started_at: started,
        })
    }
}
