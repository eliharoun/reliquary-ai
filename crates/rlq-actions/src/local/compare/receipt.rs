//! Private ownership evidence. No report text or filesystem paths are signed.
use super::*;
use rlq_vault::fsx::{AgentRecord, Stamp};
use std::collections::BTreeMap;

const NAMES: [&str; 2] = ["report.json", "report.html"];
const MAX_BYTES: u64 = 64 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    bytes: u64,
    sha256: String,
    stamp: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    scope: String,
    files: BTreeMap<String, Member>,
}

fn private_stamp(dir: &Directory, name: &str) -> Result<Stamp> {
    dir.require_private_data(name)?;
    Ok(Stamp::read(&dir.read(name)?)?)
}

fn scope(local: &Directory, id: Uuid, folder: &Directory, partial: bool) -> Result<String> {
    local.require_local_write()?;
    folder.require_local_write()?;
    records::id(&id.to_string()).map_err(|_| Fault::Invalid)?;
    let mut matched = false;
    for prefix in ["comparison-", ".trash-comparison-", ".purging-comparison-"] {
        if let Some(current) = optional(local.child(&format!("{prefix}{id}")))? {
            if matched
                || current.identity() != folder.identity()
                || partial != (prefix == ".purging-comparison-")
            {
                return Err(Fault::Changed);
            }
            matched = true;
        }
    }
    if !matched {
        return Err(Fault::Changed);
    }
    let host = private_stamp(local, "host.id")?;
    let owner = local.local_id(false)?;
    if private_stamp(local, "host.id")? != host {
        return Err(Fault::Changed);
    }
    digest(&(
        "comparison-scope-v1",
        owner,
        host,
        local.identity(),
        id,
        folder.identity(),
    ))
}

impl Receipt {
    fn total(&self) -> Result<u64> {
        if self.files.len() != NAMES.len() {
            return Err(Fault::Damage);
        }
        let mut total = 0u64;
        for name in NAMES {
            let member = self.files.get(name).ok_or(Fault::Damage)?;
            validate_identity_digest(&member.stamp)?;
            validate_identity_digest(&member.sha256)?;
            if member.bytes == 0 || member.bytes > MAX_BYTES - total {
                return Err(Fault::Damage);
            }
            total += member.bytes;
        }
        Ok(total)
    }

    fn observe(
        &self,
        folder: &Directory,
        partial: bool,
        hash: bool,
    ) -> Result<BTreeMap<String, Stamp>> {
        let mut result = BTreeMap::new();
        let entries = folder.entries()?;
        if !partial && entries.len() != NAMES.len() {
            return Err(Fault::Changed);
        }
        for (name, is_dir) in entries {
            let expected = self.files.get(&name).ok_or(Fault::Changed)?;
            if is_dir {
                return Err(Fault::Changed);
            }
            let stamp = private_stamp(folder, &name)?;
            if stamp.len != expected.bytes || digest(&stamp)? != expected.stamp {
                return Err(Fault::Changed);
            }
            if hash && disk::checked_digest(folder.read(&name)?, stamp)? != expected.sha256 {
                return Err(Fault::Damage);
            }
            result.insert(name, stamp);
        }
        Ok(result)
    }
}

pub(super) fn issue(
    local: &Directory,
    id: Uuid,
    folder: &Directory,
    stamps: &[Stamp],
    data: &[(&str, Vec<u8>); 2],
) -> Result<()> {
    if stamps.len() != NAMES.len()
        || local.child(&delivery::name(id))?.identity() != folder.identity()
    {
        return Err(Fault::Changed);
    }
    let mut record = Receipt {
        scope: scope(local, id, folder, false)?,
        files: BTreeMap::new(),
    };
    for ((expected, (name, bytes)), stamp) in NAMES.into_iter().zip(data).zip(stamps) {
        if *name != expected || stamp.len != bytes.len() as u64 {
            return Err(Fault::Changed);
        }
        record.files.insert(
            expected.to_owned(),
            Member {
                bytes: stamp.len,
                sha256: records::digest(bytes),
                stamp: digest(stamp)?,
            },
        );
    }
    record.total()?;
    let before = folder.comparison_stamp()?;
    record.observe(folder, false, true)?;
    let body = serde_json::to_vec(&record).map_err(|_| Fault::Invalid)?;
    if scope(local, id, folder, false)? != record.scope || before != folder.comparison_stamp()? {
        return Err(Fault::Changed);
    }
    local.agent_put(id, AgentRecord::Comparison, &body)?;
    if local.agent_read(id, AgentRecord::Comparison)? != body
        || scope(local, id, folder, false)? != record.scope
        || before != folder.comparison_stamp()?
    {
        return Err(Fault::Changed);
    }
    record.observe(folder, false, false)?;
    Ok(())
}

pub(super) fn verify(
    local: &Directory,
    id: Uuid,
    folder: &Directory,
    partial: bool,
) -> Result<(u64, String, BTreeMap<String, Stamp>)> {
    let expected = scope(local, id, folder, partial)?;
    let before = folder.comparison_stamp()?;
    let evidence = || -> Result<_> {
        let stamp = private_stamp(local, &format!("comparison-{id}.receipt"))?;
        if stamp.len > 4096 {
            return Err(Fault::Damage);
        }
        Ok((stamp, private_stamp(local, "agent-signing.key")?))
    };
    let receipt = evidence()?;
    let raw = local.agent_read(id, AgentRecord::Comparison)?;
    let record: Receipt = serde_json::from_slice(&raw).map_err(|_| Fault::Damage)?;
    if record.scope != expected || serde_json::to_vec(&record).map_err(|_| Fault::Damage)? != raw {
        return Err(Fault::Changed);
    }
    let total = record.total()?;
    let files = record.observe(folder, partial, true)?;
    if expected != scope(local, id, folder, partial)?
        || evidence()? != receipt
        || record.observe(folder, partial, false)? != files
        || before != folder.comparison_stamp()?
    {
        return Err(Fault::Changed);
    }
    let binding = digest(&(
        "comparison-binding-v1",
        records::digest(&raw),
        receipt,
        &files,
    ))?;
    Ok((total, binding, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(test: impl FnOnce(&Directory, &Path, Uuid, Directory) -> Result<()>) -> Result<()> {
        let tmp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| Fault::Storage)?;
        let id = Uuid::now_v7();
        let name = format!("rlq-receipt-{id}");
        let local = Directory::absolute(&tmp)?.mkdir(&name)?;
        local.local_id(true)?;
        let folder = local.mkdir(&delivery::name(id))?;
        let data = [
            ("report.json", b"{}".to_vec()),
            ("report.html", b"private".to_vec()),
        ];
        let mut stamps = Vec::new();
        for (name, bytes) in &data {
            folder.put_new(name, bytes)?;
            stamps.push(private_stamp(&folder, name)?);
        }
        assert!(verify(&local, id, &folder, false).is_err());
        let mut wrong = data.clone();
        if let Some((_, bytes)) = wrong.last_mut() {
            bytes.fill(0);
        }
        assert!(issue(&local, id, &folder, &stamps, &wrong).is_err());
        issue(&local, id, &folder, &stamps, &data)?;
        assert!(issue(&local, id, &folder, &stamps, &data).is_err());
        let path = tmp.join(name);
        let result = test(&local, &path, id, folder);
        std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)?;
        result
    }

    #[test]
    fn signed_comparison_resume_preserves_original_total() -> Result<()> {
        fixture(|local, _, id, saved| {
            let seen = verify(local, id, &saved, false)?;
            assert_eq!(seen.0, 9);
            assert!(saved.purge_comparison(&seen.2, || Ok(())).is_err());
            let trash = format!(".trash-comparison-{id}");
            local.promote(&delivery::name(id), saved.identity(), local, &trash)?;
            let folder = local.child(&trash)?;
            assert_eq!(verify(local, id, &folder, false)?, seen);
            let pending = format!(".purging-comparison-{id}");
            local.promote(&trash, folder.identity(), local, &pending)?;
            let folder = local.child(&pending)?;
            assert_eq!(verify(local, id, &folder, true)?, seen);
            let mut files = seen.2;
            for remaining in [1, 0] {
                assert!(
                    folder
                        .purge_comparison(&files, || {
                            if folder.entries()?.len() == remaining {
                                return Err(Failure::io(ErrorKind::Interrupted));
                            }
                            Ok(())
                        })
                        .is_err()
                );
                assert!(verify(local, id, &folder, false).is_err());
                let (total, binding, subset) = verify(local, id, &folder, true)?;
                assert_eq!(total, 9);
                assert_ne!(binding, seen.1);
                assert_eq!(subset.len(), remaining);
                files = subset;
            }
            folder.purge_comparison(&files, || Ok(()))?;
            assert!(optional(local.child(&pending))?.is_none());
            local.agent_read(id, AgentRecord::Comparison)?;
            Ok(())
        })
    }

    #[test]
    fn signed_comparison_rejects_unreviewed_and_replaced_data() -> Result<()> {
        for changed in ["report.json", "host.id", "extra", "signature", "folder"] {
            fixture(|local, path, id, folder| {
                let saved = delivery::name(id);
                let replace =
                    |dir: &Directory, root: &Path, name: &str, raw: &[u8]| -> Result<()> {
                        std::fs::rename(root.join(name), path.join("old"))
                            .map_err(|_| Fault::Storage)?;
                        dir.put_new(name, raw)?;
                        Ok(())
                    };
                match changed {
                    "extra" => folder.put_new("unreviewed", b"extra")?,
                    "host.id" => replace(
                        local,
                        path,
                        changed,
                        local.local_id(false)?.to_string().as_bytes(),
                    )?,
                    "signature" => {
                        let name = format!("comparison-{id}.receipt");
                        let raw = local.agent_read(id, AgentRecord::Comparison)?;
                        local.agent_put(id, AgentRecord::Request, &raw)?;
                        let other = std::fs::read(path.join(format!("agent-{id}.request")))
                            .map_err(|_| Fault::Storage)?;
                        replace(local, path, &name, &other)?;
                    }
                    "folder" => {
                        local.promote(&saved, folder.identity(), local, "old")?;
                        let replacement = local.mkdir(&saved)?;
                        for name in NAMES {
                            std::fs::rename(
                                path.join("old").join(name),
                                path.join(&saved).join(name),
                            )
                            .map_err(|_| Fault::Storage)?;
                        }
                        assert!(verify(local, id, &replacement, false).is_err());
                    }
                    _ => replace(&folder, &path.join(&saved), changed, b"{}")?,
                }
                assert!(verify(local, id, &folder, false).is_err(), "{changed}");
                Ok(())
            })?;
        }
        Ok(())
    }
}
