//! Read-only capacity evidence for approved local archive retries.
use super::*;
const FULL: Failure = Failure::io(io::ErrorKind::StorageFull);

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ArchiveBudget {
    pub peak_bytes: u64,
    pub copy_bytes: u64,
    pub(super) unit: u64,
    pub(super) evidence: Option<String>,
}
impl ArchiveBudget {
    pub(super) fn calculate(
        plan: &Inventory,
        unit: u64,
        free: u64,
        prior: Option<(Uuid, &publish::Resume)>,
    ) -> Result<Self> {
        let mut total = cost(plan, unit, u64::MAX)?;
        let mut copy_bytes = plan.total()?;
        let mut evidence = None;
        if let Some((job, verified)) = prior {
            ensure(verified.sparse.is_empty())?;
            for stamp in verified.complete.values() {
                total = total
                    .checked_sub(stamp.len.checked_next_multiple_of(unit).ok_or(FULL)?)
                    .ok_or(BAD)?;
                copy_bytes = copy_bytes.checked_sub(stamp.len).ok_or(BAD)?;
            }
            for stamp in verified.prefixes.values() {
                // A suffix can still allocate the whole unit at its boundary.
                total = total.checked_sub(stamp.len - stamp.len % unit).ok_or(BAD)?;
                copy_bytes = copy_bytes.checked_sub(stamp.len).ok_or(BAD)?;
            }
            if !verified.complete.is_empty() || !verified.prefixes.is_empty() {
                evidence = Some(records::digest(
                    &serde_json::to_vec(&(job, &verified.complete, &verified.prefixes))
                        .map_err(|_| BAD)?,
                ));
            }
        }
        if free < total {
            return Err(FULL);
        }
        Ok(Self {
            peak_bytes: total.checked_sub(2 << 30).ok_or(BAD)?,
            copy_bytes,
            unit,
            evidence,
        })
    }
}

impl Inventory {
    pub(super) fn expected_payload(&self) -> BTreeMap<String, (u64, String)> {
        self.files
            .iter()
            .map(|(name, (stamp, hash))| (format!("files/{name}"), (stamp.len, hex_digest(*hash))))
            .collect()
    }
    pub(super) fn original(&self, source: &Directory, path: &str) -> Result<Option<File>> {
        let (stamp, _) = self.files.get(path).ok_or(BAD)?;
        let f = source.read_path(self.mapping.get(path).map_or(path, String::as_str))?;
        ensure(Stamp::read(&f)? == self.source_stamp(path, *stamp))?;
        Ok(Some(f))
    }
}

pub fn archive_budget(
    v: &Vault,
    local: Option<&Directory>,
    source: &Directory,
    plan: &Inventory,
    name: &str,
) -> Result<ArchiveBudget> {
    let (unit, free) = v.staging.available()?;
    let full = || ArchiveBudget::calculate(plan, unit, free, None);
    let Some(local) = local else { return full() };
    let (_, _, _, candidates) = archive_locations(plan, name)?;
    let parent = maybe(v.models.child(name))?;
    let inventory = records::digest(&serde_json::to_vec(plan).map_err(|_| BAD)?);
    for candidate in candidates {
        let leaf = candidate.rsplit('/').next().ok_or(BAD)?;
        if let Some(group) = &parent
            && maybe(group.child(leaf))?.is_some()
        {
            continue;
        }
        let slot = publish::slot(v, ("save", name, leaf, &inventory))?;
        let Some((job, stage)) = publish::preview_stage(v, local, "save", &slot)? else {
            return full();
        };
        let resume = publish::review_data(
            &stage,
            &plan.expected_payload(),
            |path| plan.original(source, path),
            "save",
            &|| v.unchanged(),
        )?;
        plan.verify_source(source)?;
        let (now, remaining) = v.staging.available()?;
        ensure(now == unit)?;
        return ArchiveBudget::calculate(plan, unit, remaining, resume.as_ref().map(|r| (job, r)));
    }
    full()
}
