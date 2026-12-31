mod adoption;
mod drill_export;
pub use drill_export::{DrillExport, DrillSnapshot};
mod backup_check;
mod conversion;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use desktop::OllamaAttempt;
mod desktop;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod diagnostic;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use diagnostic::{validate_gallery_prompt, verify_consent_helper};
mod inspect_all;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
pub use diagnostic::{
    DiagnosticReview, ServingPair, ServingReview, ServingSelection, diagnostic_worker,
    relay_worker, serving_worker,
};
mod organizer;
mod vault_trash;
pub use desktop::{DesktopEmergency, DesktopPack, DesktopReview, desktop_history};
#[cfg(feature = "https")]
pub use desktop::{desktop_repository, desktop_search};

mod engine_add;
pub use engine_add::EngineRequest;
mod engine_cache;
mod engine_evidence;
#[cfg(feature = "https")]
mod engine_fetch;
#[cfg(feature = "https")]
mod engine_release;
mod engine_remove;
mod engine_repair;
mod journal;
mod kit_remove;
#[cfg(feature = "https")]
mod lmstudio;
#[cfg(feature = "https")]
mod loaded;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use loaded::DesktopConversation;
#[cfg(feature = "https")]
pub use loaded::DesktopLoaded;
mod ollama;
mod resume;
#[cfg(feature = "https")]
mod reuse;
mod storage;
pub use storage::{StorageHint, storage_hints};
mod transcripts;
pub use transcripts::{
    clear_history, clear_history_plan, desktop_chat_binding, desktop_clear_plan,
    desktop_remove_chat_plan, remove_chat_plan, saved_chats,
};
mod catalogue_writer;
use catalogue_writer::CatalogueWriter;
mod profile;
use profile::Profile;

struct EngineApproval<'a> {
    persist: &'a dyn Fn(&Catalogue) -> Result<()>,
    plan: &'a Plan,
    verify_profile: &'a dyn Fn() -> Result<()>,
}

mod preferences;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
pub use compare::comparison_worker;
pub use preferences::settings;
mod compare;
pub use compare::{Comparison, Measurement, ReportChange, Reports, Runner, Settings, Tasks};
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use compare::{DesktopComparison, desktop_comparison_worker};
mod clients;
#[cfg(feature = "https")]
mod disclosure;
pub(crate) mod helper;
pub(crate) mod helper_evidence;
pub use clients::{Client, ClientChange};
#[cfg(feature = "https")]
pub use disclosure::{Disclosure, ExternalTarget};
#[cfg(feature = "https")]
pub use helper::{AskConsent, AskScope};
mod agent;
pub use agent::{DeclineReview, Look, Reservation, Review, ToolSpec};
mod disposal;
mod file_limits;
mod fit;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use fit::quantize_worker;
pub use fit::{ConversionReview, SizingReview};
mod pack;
pub use pack::pack_input;
pub(crate) mod planner;
mod wishes;
use crate::contract::*;
use crate::{evidence_error, select_model, validate_identity_digest};
use jiff::Timestamp;
use rlq_vault::{
    disk::{self, Check},
    fsx::{Directory, Failure, shared_backing},
    layout::Vault,
    records::{self, Manifest},
};
use std::{
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub struct Context {
    provider_folder: Option<PathBuf>,
    desktop_candidate: Option<String>,
    desktop_adoption: Option<Box<Input>>,
    desktop_alerts: Option<Box<wishes::Alerts>>,
    #[cfg(target_os = "macos")]
    desktop_install: Option<Box<clients::DesktopInstall>>,
    engine_evidence: Option<PathBuf>,
    engine_source: Option<PathBuf>,
    removal_key: Option<(String, String)>,
    engine_key: Option<String>,
    desktop_engine_selection: Option<String>,
    desktop_engine_action: Option<Box<Input>>,
    report: Option<compare::delivery::Bundle>,
    caller: String,
    kit: Option<(PathBuf, String)>,
    desktop_kit_source: Option<String>,
    #[cfg(feature = "https")]
    web: Option<String>,
    #[cfg(feature = "https")]
    desktop_alternative: Option<Box<desktop::AlternateArchive>>,
    pub(crate) home: PathBuf,
    pub(crate) vault: PathBuf,
    offline: bool,
}
fn parent(path: &Path) -> Result<(Directory, &str)> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::Invalid)?;
    if !rlq_vault::paths::component(name) {
        return Err(Fault::Invalid);
    }
    Ok((
        Directory::absolute(path.parent().ok_or(Fault::Invalid)?)?,
        name,
    ))
}
fn optional<T>(value: std::result::Result<T, Failure>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(Failure(ErrorKind::NotFound, ..)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn host_path(path: PathBuf) -> Result<PathBuf> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(Fault::Invalid);
    }
    Ok(path)
}
fn info(
    dir: &Directory,
    vault: &Vault,
    local: Option<&Directory>,
    location: String,
) -> Result<Model> {
    Ok(describe(dir, vault, local, location)?.0)
}
fn describe(
    dir: &Directory,
    vault: &Vault,
    local: Option<&Directory>,
    location: String,
) -> Result<(Model, FileEvidence)> {
    let (reference, replicas) = disk::metadata(vault, dir).map_err(|e| {
        if e.0 == ErrorKind::InvalidData {
            Fault::Damage
        } else {
            e.into()
        }
    })?;
    let pin = reference.pin();
    let confirmed = match local {
        Some(local) => match local.pin(vault.id, pin.model)? {
            Some(known) => {
                pin.compare(Some(&known)).map_err(|_| Fault::Damage)?;
                true
            }
            None => false,
        },
        None => false,
    };
    let manifest = reference.manifest();
    let name = manifest
        .data
        .get("slug")
        .and_then(|v| v.as_str())
        .ok_or(Fault::Damage)?
        .to_string();
    let total_bytes = manifest
        .data
        .get("total_bytes")
        .and_then(|v| v.as_u64())
        .ok_or(Fault::Damage)?;
    let confirmed = confirmed && !replicas.contains(&rlq_vault::inspect::Replica::Altered);
    let evidence = FileEvidence::from(&manifest.file_summary().map_err(|_| Fault::Damage)?);
    Ok((
        Model {
            id: pin.model.to_string(),
            content_id: pin.content.clone(),
            name,
            location,
            total_bytes,
            confirmed,
        },
        evidence,
    ))
}
pub fn verify_programs(
    root: PathBuf,
    evidence: PathBuf,
    signer: &str,
) -> Result<rlq_vault::kit::programs::Observation> {
    let root = host_path(root)?;
    let evidence = host_path(evidence)?;
    separate(&root, &evidence)?;
    let result =
        rlq_vault::kit::programs::verify(&root, &evidence, signer).map_err(crate::media_error)?;
    separate(&root, &evidence)?;
    Ok(result)
}

use crate::kits::{kit_error, kit_identity_error};

#[test]
fn kit_device_faults_do_not_hide_behind_identity_or_plan_errors() {
    for fallback in [Fault::UnknownIdentity, Fault::Changed] {
        assert_eq!(
            kit_error(Failure::io(ErrorKind::PermissionDenied), fallback.clone()),
            fallback
        );
        // ENXIO on Linux and macOS
        let detached = std::io::Error::from_raw_os_error(6);
        assert_eq!(
            kit_error(detached.into(), fallback),
            Fault::StorageIssue(StorageIssue::DeviceUnavailable)
        );
    }
}

fn outside_remembered(catalogue: &Catalogue, to: &Path) -> Result<()> {
    separate_registered(catalogue, to, None)
}

fn separate_registered(catalogue: &Catalogue, to: &Path, target: Option<Uuid>) -> Result<()> {
    // Compare remembered paths as data, including alternate case and Unicode
    // spellings on portable media. Never open disconnected drive paths.
    let output = PathBuf::from(rlq_vault::paths::comparison_key(
        to.to_str().ok_or(Fault::Invalid)?,
    ));
    for (id, drive) in &catalogue.drives {
        let path = host_path(rlq_vault::paths::comparison_key(&drive.path).into())?;
        if output == path && target.is_some_and(|expected| expected.to_string() == *id) {
            continue;
        }
        if output.starts_with(&path) || path.starts_with(&output) {
            return Err(Fault::Invalid);
        }
    }
    Ok(())
}

pub(super) fn separate(a: &Path, b: &Path) -> Result<()> {
    for (ancestor, child) in [(a, b), (b, a)] {
        if child.starts_with(ancestor) {
            return Err(Fault::Invalid);
        }
        if let Some(base) = optional(Directory::absolute(ancestor))? {
            for path in child.ancestors() {
                if let Some(part) = optional(Directory::absolute(path))?
                    && base.identity() == part.identity()
                {
                    return Err(Fault::Invalid);
                }
            }
        }
    }
    Ok(())
}
impl Plan {
    /// Both front ends accept redirected stdin or a single-link regular file.
    pub fn read_path(path: &Path) -> Result<Self> {
        let absolute = if path.is_absolute() {
            path.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|_| Fault::Storage)?
                .join(path)
        };
        let absolute = host_path(absolute)?;
        let (folder, leaf) = parent(&absolute).map_err(|_| Fault::Invalid)?;
        let file = folder.read(leaf).map_err(|_| Fault::Invalid)?;
        let mut bytes = Vec::new();
        file.take((16 << 20) + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Fault::Invalid)?;
        Self::parse(&bytes)
    }
}

pub enum VaultChoice {
    None,
    Known(PathBuf),
    Ambiguous(Vec<String>),
}
/// Read local history without probing historical drive paths or creating state.
pub fn history(home: &Path) -> Result<Catalogue> {
    let Some(local) = optional(Directory::absolute(&host_path(home.to_owned())?))? else {
        return Ok(Catalogue::default());
    };
    local.require_local_write()?;
    read_catalogue(&local)
}
fn historical_health(h: &disk::History, now: i64) -> Health {
    if h.unresolved_fault {
        Health::UnresolvedFault
    } else if h.incomplete_scan {
        Health::Unconfirmed
    } else {
        pass_age(h.last_full, now)
    }
}

fn pinned_history(
    local: &Directory,
    vault: Uuid,
    model: &Model,
    fingerprint: &str,
) -> Result<Option<(records::Pin, disk::History)>> {
    let mid = records::id(&model.id).map_err(|_| Fault::Damage)?;
    if !model.confirmed {
        return Ok(None);
    }
    let Some(pin) = local.pin(vault, mid)? else {
        return Ok(None);
    };
    if pin.vault != vault
        || pin.model != mid
        || pin.content != model.content_id
        || pin.fingerprint != fingerprint
    {
        return Err(Fault::Damage);
    }
    let h = disk::check_history(local, &pin)?;
    Ok(Some((pin, h)))
}

// Only the private catalogue and local check records. Opening another vault
// here would silently widen the scope of a destructive action.
fn removal_history(
    local: &Directory,
    catalogue: &Catalogue,
    plan: &Plan,
) -> Result<Vec<RemovalHistory>> {
    let current = plan.vault_id.as_deref().ok_or(Fault::Changed)?;
    let contents = plan
        .removal
        .iter()
        .map(|p| &p.content_id)
        .chain(plan.deletions.iter().map(|d| &d.model.content_id))
        .collect::<std::collections::BTreeSet<_>>();
    let now = Timestamp::now().as_second();
    let mut rows = vec![];
    for (id, drive) in &catalogue.drives {
        if id == current {
            continue;
        }
        let mut matches = drive
            .models
            .iter()
            .filter(|m| contents.contains(&m.content_id))
            .peekable();
        if matches.peek().is_none() {
            continue;
        }
        let vault = records::id(id).map_err(|_| Fault::Damage)?;
        let fingerprint = records::digest(
            records::public(&drive.key)
                .map_err(|_| Fault::Damage)?
                .as_bytes(),
        );
        for model in matches {
            let record = pinned_history(local, vault, model, &fingerprint)?;
            let h = record.as_ref().map(|(_, h)| h);
            rows.push(RemovalHistory {
                content_id: model.content_id.clone(),
                vault_id: id.clone(),
                model_id: model.id.clone(),
                same_volume_history: drive.device == plan.device,
                last_seen: drive.seen,
                last_full: h.and_then(|h| h.last_full),
                last_fault: h.and_then(|h| h.last_fault.as_ref().map(|f| f.time)),
                incomplete_scan: h.is_some_and(|h| h.incomplete_scan),
                status: h.map_or(Health::Unconfirmed, |h| historical_health(h, now)),
            });
        }
    }
    Ok(rows)
}

/// Read historical evidence without probing a remembered filesystem path.
pub fn historical_checks(
    home: &Path,
    catalogue: &Catalogue,
    selection: Option<(&Path, Option<&str>)>,
) -> Result<Vec<HistoricalCheck>> {
    let mut rows = Vec::new();
    if catalogue.drives.is_empty() {
        return Ok(rows);
    }
    let local = Directory::absolute(&host_path(home.to_owned())?)?;
    local.require_local_write()?;
    let now = Timestamp::now().as_second();
    let date = |seconds| {
        Timestamp::from_second(seconds)
            .map(|ts| ts.to_string())
            .map_err(|_| Fault::Damage)
    };
    for (id, drive) in &catalogue.drives {
        if selection.is_some_and(|(path, _)| Path::new(&drive.path) != path) {
            continue;
        }
        let vault = records::id(id).map_err(|_| Fault::Damage)?;
        let public = records::public(&drive.key).map_err(|_| Fault::Damage)?;
        let fingerprint = records::digest(public.as_bytes());
        let selected = selection
            .and_then(|(_, s)| s)
            .map(|s| select_model(&drive.models, s))
            .transpose()?;
        for model in &drive.models {
            if !model.confirmed || selected.as_ref().is_some_and(|id| id != &model.id) {
                continue;
            }
            let (pin, h) = pinned_history(&local, vault, model, &fingerprint)?
                .ok_or(Fault::UnknownIdentity)?;
            let status = historical_health(&h, now);
            let last_fault = if let Some(d) = h.last_fault {
                Some(HistoricalFault {
                    time: date(d.time)?,
                    damaged_blocks: d.damaged_blocks,
                    damaged_recovery: d.damaged_recovery,
                    lengths_changed: d.lengths_changed,
                    differing_files: d.differing_files,
                    metadata_changed: d.metadata_changed,
                    extra: d.extra,
                    recovery_length_changed: d.recovery_length_changed,
                })
            } else {
                None
            };
            rows.push(HistoricalCheck {
                status,
                vault_id: id.clone(),
                model_id: model.id.clone(),
                record_id: pin.record,
                last_full: h.last_full.map(date).transpose()?,
                last_fault,
                incomplete_scan: h.incomplete_scan,
            });
        }
    }
    Ok(rows)
}
/// A terminal selection is scoped to the verified registration that was
/// displayed, including the root directory on this particular attachment.
pub struct ConnectedVault {
    pub id: String,
    pub label: String,
    pub free_bytes: u64,
    path: PathBuf,
    binding: String,
}
impl ConnectedVault {
    fn inspect(c: &Catalogue, id: &str) -> Result<Self> {
        records::id(id).map_err(|_| Fault::Damage)?;
        let record = c.drives.get(id).ok_or(Fault::Changed)?;
        let path = host_path(record.path.clone().into())?;
        let vault = Vault::open(Directory::absolute(&path)?).map_err(|_| Fault::Damage)?;
        if vault.needs_upgrade() {
            return Err(Fault::Unsupported);
        }
        if vault.id.to_string() != id
            || record.key != vault.public_key
            || record.descriptor.as_deref() != Some(vault.descriptor_digest())
        {
            return Err(Fault::Damage);
        }
        let root = vault.root.identity();
        let binding = digest(&(
            id,
            &path,
            vault.descriptor_digest(),
            root.device,
            root.inode,
        ))?;
        let free_bytes = vault.root.available()?.1;
        vault.unchanged()?;
        Ok(Self {
            id: id.to_string(),
            label: vault.label.unwrap_or_default(),
            free_bytes,
            path,
            binding,
        })
    }
    pub fn confirm(&self, home: &Path) -> Result<PathBuf> {
        let current = Self::inspect(&history(home)?, &self.id)?;
        if current.binding != self.binding {
            return Err(Fault::Changed);
        }
        Ok(current.path)
    }
}
pub fn connected_vaults(home: &Path, ids: &[String]) -> Result<Vec<ConnectedVault>> {
    let known = history(home)?;
    ids.iter()
        .map(|id| ConnectedVault::inspect(&known, id))
        .collect()
}
/// Only an already registered, matching descriptor may supply an implicit vault.
/// An occupied but invalid path is a conflict, never a reason to choose another.
pub fn select_vault(home: &Path, executable: &Path, historical: bool) -> Result<VaultChoice> {
    let Some(local) = optional(Directory::absolute(&host_path(home.to_owned())?))? else {
        return Ok(VaultChoice::None);
    };
    local.require_local_write()?;
    let known = read_catalogue(&local)?;
    let mut connected = Vec::new();
    let containing = known
        .drives
        .iter()
        .filter(|(_, drive)| executable.starts_with(&drive.path))
        .max_by_key(|(_, drive)| drive.path.len())
        .map(|(id, _)| id);
    let configured = if containing.is_none() {
        preferences::read(&local)?
    } else {
        None
    };
    let preferred = containing.or(configured.as_ref());
    if let Some(id) = preferred {
        records::id(id).map_err(|_| Fault::Invalid)?;
        if !known.drives.contains_key(id) {
            return Err(Fault::Missing);
        }
    }
    for (id, drive) in &known.drives {
        if preferred.is_some_and(|root| root != id) {
            continue;
        }
        let path = host_path(PathBuf::from(&drive.path))?;
        let Some(root) = optional(Directory::absolute(&path))? else {
            if preferred.is_some() {
                return if historical {
                    Ok(VaultChoice::Known(path))
                } else {
                    Err(Fault::Missing)
                };
            }
            continue;
        };
        let v = Vault::open(root).map_err(|_| Fault::Damage)?;
        if v.id.to_string() != *id
            || v.public_key != drive.key
            || drive.descriptor.as_deref() != Some(v.descriptor_digest())
        {
            return Err(Fault::Damage);
        }
        if v.needs_upgrade() {
            return Err(Fault::Unsupported);
        }
        connected.push((id, path));
    }
    Ok(match connected.as_slice() {
        [(_, path)] => VaultChoice::Known(path.clone()),
        [] if historical && known.drives.len() == 1 => VaultChoice::Known(PathBuf::from(
            &known.drives.values().next().ok_or(Fault::Missing)?.path,
        )),
        [] => VaultChoice::None,
        _ => VaultChoice::Ambiguous(connected.into_iter().map(|(id, _)| id.clone()).collect()),
    })
}

impl Context {
    pub fn new(home: PathBuf, vault: PathBuf, offline: bool) -> Result<Self> {
        let home = host_path(home)?;
        let vault = host_path(vault)?;
        separate(&home, &vault)?;
        Ok(Self {
            #[cfg(feature = "https")]
            web: None,
            #[cfg(feature = "https")]
            desktop_alternative: None,
            caller: "cli".into(),
            provider_folder: None,
            desktop_candidate: None,
            desktop_adoption: None,
            desktop_alerts: None,
            #[cfg(target_os = "macos")]
            desktop_install: None,
            engine_evidence: None,
            engine_source: None,
            removal_key: None,
            engine_key: None,
            desktop_engine_selection: None,
            desktop_engine_action: None,
            report: None,
            kit: None,
            desktop_kit_source: None,
            home,
            vault,
            offline,
        })
    }
    /// Key comes only from the invocation, never the supplied archive or plan.
    pub fn select_kit(&mut self, source: PathBuf, key: String) -> Result<()> {
        let source = host_path(source)?;
        separate(&self.vault, &source)?;
        separate(&self.home, &source)?;
        if self.caller != "cli" {
            if !self.offline_desktop() {
                return Err(Fault::Restricted);
            }
            self.desktop_kit_source = Some(Self::kit_source_binding(&source, &key)?);
        }
        self.kit = Some((source, key));
        Ok(())
    }
    fn media(&self) -> Result<(rlq_vault::kit::Media, KitPlan)> {
        let (source, key) = self.kit.as_ref().ok_or(Fault::Invalid)?;
        let dir = Directory::absolute(source).map_err(kit_identity_error)?;
        let obj = dir.identity();
        let media = rlq_vault::kit::Media::verify(dir, key).map_err(kit_identity_error)?;
        media
            .check_source(source)
            .map_err(|e| kit_error(e, Fault::Changed))?;
        if let Some(binding) = &self.desktop_kit_source
            && *binding != Self::kit_source_binding(source, key)?
        {
            return Err(Fault::Changed);
        }
        let targets = media.targets().to_vec();
        let missing = rlq_vault::kit::TARGETS
            .into_iter()
            .map(String::from)
            .filter(|s| !targets.contains(s))
            .collect();
        let plan = KitPlan {
            source: source.to_str().ok_or(Fault::Invalid)?.into(),
            key: key.clone(),
            id: media.id(),
            targets,
            missing,
            bytes: media.bytes(),
            present: false,
            device: obj.device,
            directory: obj.inode,
        };
        Ok((media, plan))
    }
    /// Inspect installed archives without consulting the installation source or running tools.
    pub fn recovery_kits(&self, id: Option<&str>, key: Option<&str>) -> Result<serde_json::Value> {
        use rlq_vault::kit::Media;
        let desktop = self.offline_desktop();
        if self.kit.is_some()
            || (self.caller != "cli" && (!desktop || id.is_some() != key.is_some()))
        {
            return Err(Fault::Invalid);
        }
        crate::kits::validate(id, key)?;
        let v = self.open()?;
        let generation = v.generation(&self.vault)?;
        let list = || Media::installed_ids(&v.recovery).map_err(kit_identity_error);
        let ids = list()?;
        let mut verified = None;
        let pending = if id.is_none() && key.is_none() {
            self.pending_kits(&v)?
        } else {
            Vec::new()
        };
        let mut report = if (desktop || !pending.is_empty())
            && ids.is_empty()
            && id.is_none()
            && key.is_none()
        {
            serde_json::json!({"recovery_kits":[]})
        } else {
            crate::kits::report(&ids, id, key, |selected, key| {
                let media = Media::verify_installed(&v.recovery, selected, key)
                    .map_err(kit_identity_error)?;
                let contents = rlq_vault::KitContents {
                    targets: media.targets().to_vec(),
                    archive_sha256: media.archive_sha256().to_owned(),
                    archive_bytes: media.archive_bytes(),
                };
                verified = Some(media);
                Ok(contents)
            })?
        };
        if !pending.is_empty() {
            if self.pending_kits(&v)? != pending {
                return Err(Fault::Changed);
            }
            report
                .as_object_mut()
                .ok_or(Fault::Changed)?
                .insert("pending_kit_removals".into(), serde_json::json!(pending));
        }
        if list()? != ids {
            return Err(Fault::Changed);
        }
        generation.verify_vault(&v, &self.vault)?;
        v.unchanged()?;
        if let Some(media) = verified {
            media
                .recheck_installed(&v.recovery)
                .map_err(|e| kit_error(e, Fault::Changed))?;
        }
        Ok(report)
    }
    fn kit_destination(&self) -> Result<(Vault, String)> {
        if self.kit.is_none() || (self.caller != "cli" && !self.desktop_kit_selected()) {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        file_limits::writer(&v)?;
        let recovery = v.recovery.identity();
        let baseline = digest(&(v.descriptor_digest(), recovery.device, recovery.inode))?;
        Ok((v, baseline))
    }
    fn install_kit(
        &self,
        v: &Vault,
        p: &Plan,
        host: Uuid,
        authority: &dyn Fn() -> std::result::Result<(), Failure>,
    ) -> Result<()> {
        if let Some(expected) = &p.kit {
            let (media, mut observed) = self.media()?;
            if self.pending_kits(v)?.contains(&observed.id) {
                return Err(Fault::Changed);
            }
            observed.present = media.present(&v.recovery).map_err(kit_identity_error)?;
            if observed != *expected {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            let expired = std::cell::Cell::new(false);
            let current = || {
                authority()?;
                if Timestamp::now().as_second() >= p.expires_at {
                    expired.set(true);
                    return Err(Failure::io(ErrorKind::InvalidData));
                }
                Ok(())
            };
            let result = v
                .guarded_writer(host, &current)
                .and_then(|tx| media.install(&tx, observed.present, Path::new(&observed.source)));
            if expired.get() {
                return Err(Fault::Expired);
            }
            result?;
        }
        Ok(())
    }
    fn local(&self, create: bool) -> Result<Option<Directory>> {
        let local = match optional(Directory::absolute(&self.home))? {
            Some(dir) => dir,
            None if create => {
                let (p, name) = parent(&self.home)?;
                p.mkdir(name)?
            }
            None => return Ok(None),
        };
        local.require_local_write()?;
        Ok(Some(local))
    }
    fn open(&self) -> Result<Vault> {
        let v = Vault::open(Directory::absolute(&self.vault)?)?;
        if v.needs_upgrade() {
            return Err(Fault::Unsupported);
        }
        let catalogue = self.raw_catalogue()?;
        for (id, known) in &catalogue.drives {
            if (known.path == self.vault.to_str().ok_or(Fault::Invalid)? && id != &v.id.to_string())
                || (id == &v.id.to_string()
                    && (known.path != self.vault.to_str().ok_or(Fault::Invalid)?
                        || known.key != v.public_key
                        || known
                            .descriptor
                            .as_deref()
                            .is_some_and(|hash| hash != v.descriptor_digest())))
            {
                return Err(Fault::Damage);
            }
        }
        Ok(v)
    }
    pub fn free_space(&self) -> Result<u64> {
        Ok(self.open()?.root.available()?.1)
    }
    pub fn unfinished(&self) -> Result<Vec<Unfinished>> {
        let local = self.local(false)?;
        Ok(disk::unfinished(&self.open()?, local.as_ref())?
            .into_iter()
            .map(|(id, action)| Unfinished {
                operation_id: id.to_string(),
                action,
            })
            .collect())
    }
    pub fn engines(&self, check: bool, verify_key: Option<&str>) -> Result<serde_json::Value> {
        use rlq_engine::release;
        use serde_json::json;
        let desktop = self.caller == "desktop";
        let limit = if desktop {
            desktop::ENGINE_LIMIT
        } else {
            usize::MAX
        };
        #[cfg(feature = "https")]
        let observer = if check {
            let profile = Profile::capture(self)?;
            let binding = profile.binding(self)?;
            Some((profile, binding))
        } else {
            None
        };
        let v = self.open()?;
        let generation = v.generation(&self.vault)?;
        if let Some(key) = verify_key {
            records::public(key).map_err(|_| Fault::UnknownIdentity)?;
        }
        let mut stored = vec![];
        if let Some(root) = optional(v.root.child("engines"))?
            && let Some(engine) = optional(root.child("llama.cpp"))?
        {
            let versions = engine.entries()?;
            if versions.len() > limit {
                return Err(Fault::Damage);
            }
            for (version, dir) in versions {
                if !dir || !release::stable_tag(&version) {
                    return Err(Fault::Damage);
                }
                let dir = engine.child(&version)?;
                let entries = dir.entries()?;
                let mut targets = Vec::new();
                let mut source_present = false;
                for (name, folder) in &entries {
                    match (name.as_str(), folder) {
                        ("repair", true)
                        | (
                            "source.json" | "source.json.sig" | "source.tar.gz" | "SHA256SUMS",
                            false,
                        ) => source_present = true,
                        (_, true)
                            if !desktop
                                || release::STANDARD
                                    .iter()
                                    .chain(release::EXTRA)
                                    .any(|(id, _)| *id == name) =>
                        {
                            targets.push(name.clone())
                        }
                        _ => return Err(Fault::Damage),
                    }
                }
                let mut inventories = Vec::new();
                let mut source = None;
                if let Some(key) = verify_key {
                    use rlq_engine::archive::stored::{CachePlan, verify, verify_source};
                    if source_present {
                        source =
                            Some(verify_source(&dir, &version, key).map_err(engine_cache::fault)?);
                    }
                    let mut commit = source.as_ref().map(|s| s.commit.clone());
                    let home = self.local(false)?;
                    for name in &targets {
                        let target = dir.child(name)?;
                        let inspected = match &home {
                            Some(dir) => CachePlan::review(&target, dir, &version, name, key)
                                .map(|p| json!(p)),
                            None => verify(&target, &version, name, key).map(|e| json!(e)),
                        };
                        let item = inspected.map_err(engine_cache::fault)?;
                        let id = item
                            .get("commit")
                            .and_then(|v| v.as_str())
                            .ok_or(Fault::Damage)?;
                        if commit.as_ref().is_some_and(|expected| expected != id) {
                            return Err(Fault::Damage);
                        }
                        commit = Some(id.to_owned());
                        inventories.push(item);
                    }
                    if dir.entries()? != entries {
                        return Err(Fault::Damage);
                    }
                    dir.verify()?;
                }
                stored.push(json!({"version":version,"directories":targets,"verified":false,"inventories":inventories,"source_present":source_present,"source":source}));
            }
        }
        // Report local leads only. Reauthenticate the entire ticket in the removal action.
        let catalogue = self.raw_catalogue()?;
        let pending: Vec<_> = catalogue
            .engine_removals
            .get(&v.id.to_string())
            .into_iter()
            .flat_map(|m| m.keys())
            .filter(|version| release::stable_tag(version))
            .collect();
        if pending.len() > limit {
            return Err(Fault::Damage);
        }
        let kits = conversion::inventory(&v, verify_key, limit)?;
        let result = json!({"engine_versions":stored,"conversion_kits":kits,"checked_online":check,"pending_removals":pending});
        #[cfg(feature = "https")]
        let mut result = result;
        if check {
            #[cfg(not(feature = "https"))]
            return Err(Fault::Offline);
            #[cfg(feature = "https")]
            {
                let (profile, binding) = observer.ok_or(Fault::Invalid)?;
                let current = || -> Result<()> {
                    generation.verify()?;
                    profile.verify(self, &binding)
                };
                current()?;
                let bytes =
                    rlq_source::hub::llama_release(self.offline).map_err(crate::remote::fault)?;
                let r = release::Release::read(&bytes).map_err(|_| Fault::Damage)?;
                let standard = r.inventory(false).map_err(|error| match error {
                    release::Error::Unstable => Fault::Unsupported,
                    _ => Fault::Damage,
                })?;
                let annotation = rlq_source::hub::llama_tag_guarded(
                    self.offline,
                    &r.tag_name,
                    &r.target_commitish,
                    || current().is_ok(),
                );
                current()?;
                let annotation = annotation.map_err(crate::remote::fault)?;
                let extended = engine_release::compare(&mut result, &r)?;
                result.as_object_mut().ok_or(Fault::Invalid)?.insert(
                    "latest".into(),
                    json!({
                        "tag":r.tag_name,"commit":r.target_commitish,"tag_commit_checked":true,
                        "annotation_sha":annotation,"standard":standard,"extended":extended
                    }),
                );
            }
        }
        generation.verify_vault(&v, &self.vault)?;
        v.unchanged()?;
        Ok(result)
    }
    pub fn list(&self) -> Result<Vec<Model>> {
        Ok(self.inventory()?.0)
    }
    pub fn inventory(
        &self,
    ) -> Result<(Vec<Model>, std::collections::BTreeMap<String, FileEvidence>)> {
        let (models, evidence, _) = self.inventory_with_signer()?;
        Ok((models, evidence))
    }
    pub fn inventory_with_signer(
        &self,
    ) -> Result<(
        Vec<Model>,
        std::collections::BTreeMap<String, FileEvidence>,
        String,
    )> {
        let mut evidence = std::collections::BTreeMap::new();
        let mut ids = std::collections::BTreeSet::new();
        let v = self.open()?;
        let local = self.local(false)?;
        let mut out = Vec::new();
        for (name, is_dir) in v.models.entries()? {
            if !is_dir {
                return Err(Fault::Damage);
            }
            let group = v.models.child(&name)?;
            for (leaf, dir) in group.entries()? {
                if !dir {
                    return Err(Fault::Damage);
                }
                let (model, facts) = describe(
                    &group.child(&leaf)?,
                    &v,
                    local.as_ref(),
                    format!("{name}/{leaf}"),
                )?;
                if !ids.insert(model.id.clone()) {
                    return Err(Fault::Damage);
                }
                if model.confirmed {
                    evidence.insert(model.id.clone(), facts);
                }
                out.push(model);
            }
        }
        v.unchanged()?;
        let public = records::public(&v.public_key).map_err(|_| Fault::Damage)?;
        Ok((out, evidence, records::digest(public.as_bytes())))
    }
    fn resolve(&self, selector: &str) -> Result<(Vault, Directory, Model)> {
        let models = self.list()?;
        let id = select_model(&models, selector)?;
        let model = models
            .into_iter()
            .find(|m| m.id == id)
            .ok_or(Fault::Missing)?;
        let v = self.open()?;
        let (name, leaf) = model.location.split_once('/').ok_or(Fault::Invalid)?;
        let dir = v.models.child(name)?.child(leaf)?;
        Ok((v, dir, model))
    }
    fn scan(&self, selector: &str) -> Result<(Vault, Directory, Model, Check)> {
        let (v, dir, model) = self.resolve(selector)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let check = disk::inspect(&v, &local, &dir)?;
        if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        Ok((v, dir, model, check))
    }
    pub fn quick(&self, selector: &str) -> Result<QuickInspection> {
        let (v, dir, model) = self.resolve(selector)?;
        let q = disk::quick(
            &v,
            self.local(false)?.as_ref(),
            &dir,
            records::id(&model.id).map_err(|_| Fault::Damage)?,
        )?;
        Ok(QuickInspection {
            status: health(model.confirmed, &q, Timestamp::now().as_second()),
            incomplete_scan: q.incomplete_scan,
            model,
            quick: true,
            complete: q.complete,
            unchanged: q.unchanged,
            last_full: q.last_full,
        })
    }
    pub fn inspect(&self, selector: &str) -> Result<Inspection> {
        let (v, dir, model) = self.resolve(selector)?;
        let generation = v.generation(&self.vault)?;
        let c = match self.local(false)? {
            Some(local) => disk::inspect(&v, &local, &dir),
            None if self.caller == "cli" => disk::inspect_unconfirmed(&v, &dir),
            None => return Err(Fault::UnknownIdentity),
        }
        .map_err(evidence_error)?;
        if c.pin.model.to_string() != model.id
            || c.pin.content != model.content_id
            || model.confirmed != c.report.identity_confirmed
        {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        Ok(crate::inspection(model, &c))
    }
    pub fn plan(&self, input: Input) -> Result<Plan> {
        self.build(input, Uuid::now_v7(), Timestamp::now().as_second(), None)
    }
    fn build(
        &self,
        input: Input,
        id: Uuid,
        now: i64,
        approval: Option<(&Plan, &str)>,
    ) -> Result<Plan> {
        if self
            .desktop_engine_action
            .as_deref()
            .is_some_and(|action| action != &input)
        {
            return Err(Fault::Restricted);
        }
        if self.desktop_engine_selection.is_some() && !matches!(input, Input::AddEngine { .. }) {
            return Err(Fault::Restricted);
        }
        if let Some(alerts) = &self.desktop_alerts {
            alerts.verify(self, &input)?;
        } else if matches!(input, Input::SourceAlerts { .. }) && self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        #[cfg(feature = "https")]
        if let Some(selection) = &self.desktop_alternative {
            selection.verify(self, &input)?;
        } else if self.caller != "cli"
            && matches!(
                input,
                Input::Web {
                    alternative: Some(_),
                    ..
                }
            )
        {
            return Err(Fault::Restricted);
        }
        #[cfg(target_os = "macos")]
        if self.desktop_install.is_some() && !matches!(input, Input::InstallClient { .. }) {
            return Err(Fault::Restricted);
        }
        if self.kit.is_some()
            && self.caller != "cli"
            && (!self.desktop_kit_selected() || input != Input::AddKit)
        {
            return Err(Fault::Restricted);
        }
        if self.kit.is_some()
            && !matches!(
                input,
                Input::AddKit | Input::Create { .. } | Input::Copy { .. } | Input::CopyAll { .. }
            )
        {
            return Err(Fault::Invalid);
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        if approval.is_some_and(|(_, expected)| expected != binding) {
            return Err(Fault::Changed);
        }
        #[cfg(feature = "https")]
        let allowed = |v: &Vault| {
            let identity = v.root.identity();
            approval.is_none_or(|(plan, _)| {
                plan.vault_id.as_ref() == Some(&v.id.to_string())
                    && (plan.device, plan.directory) == (identity.device, identity.inode)
                    && Timestamp::now().as_second() < plan.expires_at
            }) && profile.verify(self, &binding).is_ok()
                && self.open().is_ok_and(|named| {
                    named.root.identity() == identity
                        && named.descriptor_digest() == v.descriptor_digest()
                })
        };
        #[cfg(feature = "https")]
        let resolve = |v: &Vault, request: &Input, scoped| {
            let result =
                crate::remote::resolve_guarded(request, self.offline, scoped, &|| allowed(v));
            if !allowed(v) {
                return Err(Fault::Changed);
            }
            result
        };
        let mut engine_damage = vec![];
        let mut dependent_kits = vec![];
        let mut cache_destination = None;
        let mut client_destination = None;
        let mut cleanup_destination = None;
        let mut vault_contents = std::collections::BTreeMap::new();
        let mut copy_bytes = 0u64;
        #[cfg(feature = "https")]
        let mut fetch_bytes = 0u64;
        #[cfg(not(feature = "https"))]
        let fetch_bytes = 0u64;
        #[cfg(feature = "https")]
        let mut web_retry_bytes = None;
        #[cfg(not(feature = "https"))]
        let web_retry_bytes = None;
        let mut backup = None;
        let mut evidence_storage = None;
        let mut kit_removal = None;
        let mut adoption = None;
        #[cfg(feature = "https")]
        let mut pack_items = vec![];
        #[cfg(not(feature = "https"))]
        let pack_items = vec![];
        let mut batch = vec![];
        let mut removal = None;
        let mut deletions = vec![];
        let mut files = vec![];
        let mut effect = Effect::Change;
        #[cfg(feature = "https")]
        let mut remote: Option<RemotePlan> = None;
        #[cfg(not(feature = "https"))]
        let remote: Option<RemotePlan> = None;
        let mut catalogue = self.catalogue()?;
        let destination_error = |error| {
            if approval.is_some() {
                Fault::Changed
            } else {
                error
            }
        };
        if let Input::Copy { to, .. } | Input::CopyAll { to } = &input {
            let target = self.other(to)?;
            let vault = target.open()?;
            separate_registered(&catalogue, &target.vault, Some(vault.id))
                .and_then(|()| {
                    vault
                        .root
                        .require_vault_location()
                        .map_err(|_| Fault::Invalid)
                })
                .map_err(destination_error)?;
        }
        if let Input::Export { to, .. } | Input::ExportTails { to, .. } | Input::PackExport { to } =
            &input
        {
            let path = host_path(to.into())?;
            outside_remembered(&catalogue, &path)
                .and_then(|()| {
                    let (dest, leaf) = parent(&path)?;
                    dest.require_restore_location(leaf)
                        .map_err(|_| Fault::Invalid)
                })
                .map_err(destination_error)?;
        }
        if matches!(input, Input::Undo) {
            let vault = self.open()?;
            if let Some(inverse) = catalogue.inverse.get(&vault.id.to_string()) {
                let action = inverse.input();
                match inverse {
                    Inverse::ChatHistory { current, .. } => {
                        let local = self.local(false)?.ok_or(Fault::Missing)?;
                        if preferences::history_flag(&local)? != *current {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::GatewayIdle { previous, current } => {
                        let local = self.local(false)?.ok_or(Fault::Missing)?;
                        if !valid_idle(*previous) || !valid_idle(*current) || previous == current {
                            return Err(Fault::Damage);
                        }
                        if preferences::idle_minutes(&local)? != *current {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::GatewayPort { current, .. } => {
                        let local = self.local(false)?.ok_or(Fault::Missing)?;
                        if preferences::port(&local)? != *current {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::DefaultVault { current, .. } => {
                        let local = self.local(false)?.ok_or(Fault::Missing)?;
                        if preferences::read(&local)? != *current {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::Added { model, record } => {
                        let (_, _, m, check) = self.scan(model)?;
                        if m.id != *model || check.pin.record != *record {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::CopyGoal {
                        model,
                        content,
                        current,
                        ..
                    } => {
                        let (_, _, m) = self.resolve(model)?;
                        if m.id != *model
                            || m.content_id != *content
                            || catalogue.goals.get(content).copied() != *current
                        {
                            return Err(Fault::Changed);
                        }
                    }
                    Inverse::Priority {
                        model,
                        content,
                        current,
                        ..
                    } => {
                        let (_, _, m) = self.resolve(model)?;
                        if m.id != *model
                            || m.content_id != *content
                            || catalogue.high.get(content) != Some(current)
                        {
                            return Err(Fault::Changed);
                        }
                    }
                }
                let mut plan = self.build(action, id, now, approval)?;
                plan.input = input;
                plan.inverse = Some(inverse.clone());
                plan.plan_hash = plan.digest()?;
                return Ok(plan);
            }
        }
        let (root, vault_id, baseline, peak) = match &input {
            Input::Organize { revision, edit } => {
                if self.caller != "cli" {
                    return Err(Fault::Restricted);
                }
                let v = self.open()?;
                let preview = self.preview_organization(revision, edit.clone())?;
                (v.root, Some(v.id.to_string()), digest(&preview)?, 0)
            }
            Input::UpdateWish { repo, replacement } => {
                wishes::validate(repo)?;
                if !catalogue.wishes.contains(repo) {
                    return Err(Fault::Missing);
                }
                if let Some(new) = replacement {
                    wishes::validate(new)?;
                    if catalogue.wishes.contains(new) {
                        return Err(Fault::Invalid);
                    }
                }
                let v = self.open()?;
                (v.root, Some(v.id.to_string()), digest(&input)?, 0)
            }
            Input::TrashVault { vault }
            | Input::RestoreVault { vault }
            | Input::PurgeVault { vault } => {
                let r = self.vault_review(&catalogue, vault, &input, id)?;
                if matches!(input, Input::PurgeVault { .. }) {
                    effect = Effect::Permanent;
                }
                vault_contents = r.tree.sizes().map(|(k, v)| (k.to_owned(), v)).collect();
                cleanup_destination =
                    Some(r.destination.to_str().ok_or(Fault::Invalid)?.to_owned());
                (r.root, Some(vault.clone()), r.baseline, 0)
            }
            Input::DiscardRepair { job } => {
                if !matches!(self.caller.as_str(), "cli" | "desktop") {
                    return Err(Fault::Invalid);
                }
                let id = records::id(job).map_err(|_| Fault::Invalid)?;
                let v = self.open()?;
                file_limits::writer(&v)?;
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let review = disk::RetainedRepair::review(&v, &local, id)?;
                effect = Effect::Permanent;
                files = repair_files(&review);
                (v.root, Some(v.id.to_string()), review.binding()?, 0)
            }
            Input::FinishDeletion { model } => {
                if !self.can_finish_deletion() {
                    return Err(Fault::Invalid);
                }
                let v = self.open()?;
                if self.caller == "desktop" {
                    file_limits::writer(&v)?;
                }
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let review = disposal::review(&v, &local, &catalogue, model)?;
                cleanup_destination = Some(review.destination);
                effect = Effect::Permanent;
                files = review.files;
                (v.root, Some(v.id.to_string()), review.baseline, 0)
            }
            Input::RemoveKit { .. } => {
                let review = self.kit_removal(&input, &mut catalogue, None)?;
                cleanup_destination = Some(review.destination);
                kit_removal = Some(review.detail);
                effect = Effect::Permanent;
                files = review.files;
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    0,
                )
            }
            Input::RemoveEngine { .. } => {
                let review = self.runtime_removal(&input, &mut catalogue, None)?;
                dependent_kits = review.dependent_kits;
                cleanup_destination = review.cleanup;
                effect = Effect::Permanent;
                files = review.files;
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    0,
                )
            }
            Input::ExportEngineRecovery { .. } => {
                let export = self.runtime_export(&input, &catalogue, None)?;
                copy_bytes = export.file.size;
                files.push(export.file);
                (
                    export.dir,
                    Some(export.vault.to_string()),
                    export.baseline,
                    export.peak,
                )
            }
            Input::RepairEngine { .. } => {
                let review = self.runtime_repair(&input, &catalogue, None)?;
                engine_damage = review.damage;
                effect = Effect::Costly;
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    review.peak,
                )
            }
            #[cfg(not(feature = "https"))]
            Input::FetchEngine { .. } => return Err(Fault::Offline),
            #[cfg(feature = "https")]
            Input::FetchEngine { .. } => {
                let fetch =
                    self.fetch_review(&input, &catalogue, approval.map(|(plan, _)| plan), None)?;
                files = fetch.files;
                copy_bytes = fetch.copies;
                fetch_bytes = fetch.download;
                effect = Effect::Costly;
                (
                    fetch.root,
                    Some(fetch.vault.to_string()),
                    fetch.baseline,
                    fetch.peak,
                )
            }
            Input::AddConversion { .. } => {
                let review = self.conversion_review(&input, None)?;
                copy_bytes = review.bytes;
                files = review.files;
                effect = Effect::Costly;
                cache_destination = Some(review.destination);
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    review.peak,
                )
            }
            Input::AddEngine { version, .. } => {
                let review = self.bundle_review(&input, None)?;
                if catalogue
                    .engine_removals
                    .get(&review.vault.to_string())
                    .is_some_and(|m| m.contains_key(version))
                {
                    return Err(Fault::Changed);
                }
                copy_bytes = review.bytes;
                files = review.files;
                effect = Effect::Costly;
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    review.peak,
                )
            }
            Input::ImportOllama { .. } => {
                let review = self.ollama_review(&input, id, None)?;
                copy_bytes = review.bytes;
                files = review.files;
                effect = Effect::Costly;
                cache_destination = Some(review.destination);
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    review.peak,
                )
            }
            Input::CacheEngine { clear, .. } => {
                let review = self.cache_review(&input, None)?;
                copy_bytes = review.bytes;
                files = review.files;
                effect = if *clear {
                    Effect::Permanent
                } else {
                    Effect::Costly
                };
                cache_destination = Some(review.destination);
                (
                    review.root,
                    Some(review.vault.to_string()),
                    review.baseline,
                    review.peak,
                )
            }
            Input::SaveComparison { .. } => {
                let local = self.local(false)?.ok_or(Fault::Missing)?;
                let (selection, bytes, peak) = self.report_bundle(&input)?.review(&local, id)?;
                copy_bytes = bytes;
                files = selection;
                let vault = self.open()?;
                (
                    local,
                    Some(vault.id.to_string()),
                    compare::delivery::baseline(&vault, &files)?,
                    peak,
                )
            }
            Input::InstallClient { registration } => {
                let review = self.install_review(registration)?;
                client_destination = Some(review.destination);
                (review.dir, Some(review.vault), review.baseline, review.peak)
            }
            Input::Restore { .. }
            | Input::SaveChat
            | Input::ClearHistory
            | Input::RemoveChat { .. } => {
                return Err(Fault::Invalid);
            }
            Input::Adopt { .. } => {
                let review = self.adoption(&input, &catalogue)?;
                adoption = Some(review.details);
                (
                    review.destination,
                    Some(review.pin.vault.to_string()),
                    review.baseline,
                    65536,
                )
            }
            Input::DiscardTails { model } => {
                effect = Effect::Permanent;
                let (v, d, c, tails) = self.tail_discard(model)?;
                file_limits::writer(&v)?;
                files = tail_files(&tails);
                (
                    d,
                    Some(v.id.to_string()),
                    digest(&(c.pin.record, c.observation, tails.items()))?,
                    0,
                )
            }
            Input::ExportTails { model, to } => {
                effect = Effect::Costly;
                let (v, d, m, c, dest, tails) = self.tail_export(model, to)?;
                let (unit, free) = dest.available()?;
                let peak = rlq_vault::fsx::space(tails.sizes().chain([unit]), unit, free, false)
                    .map_err(|_| Fault::InsufficientSpace)?
                    .checked_sub(2u64 << 30)
                    .ok_or(Fault::Invalid)?;
                copy_bytes = tails
                    .sizes()
                    .try_fold(0u64, |n, b| n.checked_add(b))
                    .ok_or(Fault::Invalid)?;
                files = tail_files(&tails);
                (
                    dest,
                    Some(v.id.to_string()),
                    digest(&(m, c.observation, d.identity().inode, tails.items()))?,
                    peak,
                )
            }
            Input::Export { model, to, index } => {
                let (v, d, m, c) = self.scan(model)?;
                if !c.intact() {
                    return Err(Fault::Damage);
                }
                let path = host_path(to.into())?;
                separate(&path, &self.vault)?;
                separate(&path, &self.home)?;
                let (dest, leaf) = parent(&path)?;
                dest.require_local_write()?;
                if optional(dest.child(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                evidence_storage = Some(evidence_location(&v, &dest)?);
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let review = disk::EvidenceExport::review(&v, &self.vault, &d, &local, &c, *index)
                    .map_err(evidence_error)?;
                files = evidence_files(&review);
                copy_bytes = files
                    .iter()
                    .try_fold(0u64, |sum, f| sum.checked_add(f.size))
                    .ok_or(Fault::Invalid)?;
                let peak = review.peak(&dest)?;
                (
                    dest,
                    Some(v.id.to_string()),
                    digest(&(m, &c.observation, &files, evidence_storage))?,
                    peak,
                )
            }
            #[cfg(not(feature = "https"))]
            Input::Web { .. }
            | Input::Hub { .. }
            | Input::PackSave { .. }
            | Input::Family { .. } => {
                return Err(Fault::Offline);
            }
            #[cfg(feature = "https")]
            Input::Web { .. } => {
                let v = self.open()?;
                file_limits::before_resolution(&v)?;
                let permitted = || allowed(&v);
                let result = self.probe(&input, &permitted);
                if !permitted() {
                    return Err(Fault::Changed);
                }
                let web = result?;
                effect = Effect::Costly;
                copy_bytes = web.size();
                file_limits::archive(v.staging.fat_file_limit()?, &[copy_bytes])?;
                web_retry_bytes = Some(copy_bytes);
                let peak = copy_bytes
                    .checked_mul(3)
                    .and_then(|n| n.checked_add(web_retry_bytes.unwrap_or(0)))
                    .and_then(|n| n.checked_add(64 << 20))
                    .ok_or(Fault::Invalid)?;
                let baseline = digest(&(
                    web.size(),
                    web.validator(),
                    web.ranges(),
                    v.descriptor_digest(),
                ))?;
                (v.root, Some(v.id.to_string()), baseline, peak)
            }
            #[cfg(feature = "https")]
            Input::PackSave { .. } | Input::Family { .. } => {
                let v = self.open()?;
                file_limits::before_resolution(&v)?;
                let mut peak = 0u64;
                let mut remaining = 16usize << 20;
                for request in crate::remote::batch(&input)? {
                    let (_, snapshot, mut details) = resolve(&v, &request, self.caller != "cli")?;
                    self.review_reuse(&v, &catalogue, &input, &request, &snapshot, &mut details)?;
                    file_limits::remote(&v.staging, &details)?;
                    if let Input::Family { alias, variant } = &input
                        && variant == "images"
                    {
                        planner::ratings::Guide::verify_image_pair(alias, &details)?;
                    }
                    peak = peak
                        .checked_add(pack::peak(&details)?)
                        .ok_or(Fault::Invalid)?;
                    copy_bytes = copy_bytes
                        .checked_add(details.download_bytes())
                        .ok_or(Fault::Invalid)?;
                    remaining = remaining
                        .checked_sub(
                            serde_json::to_vec(&details)
                                .map_err(|_| Fault::Invalid)?
                                .len(),
                        )
                        .ok_or(Fault::Unsupported)?;
                    pack_items.push(details);
                }
                let baseline = digest(&(&pack_items, v.descriptor_digest()))?;
                effect = Effect::Costly;
                (v.root, Some(v.id.to_string()), baseline, peak)
            }
            #[cfg(feature = "https")]
            Input::Hub { .. } => {
                let v = self.open()?;
                file_limits::before_resolution(&v)?;
                let (_, snapshot, mut details) = resolve(&v, &input, self.caller != "cli")?;
                self.review_reuse(&v, &catalogue, &input, &input, &snapshot, &mut details)?;
                file_limits::remote(&v.staging, &details)?;
                let peak = pack::peak(&details)?;
                copy_bytes = details.download_bytes();
                effect = Effect::Costly;
                let baseline = digest(&(&details, v.descriptor_digest()))?;
                remote = Some(details);
                (v.root, Some(v.id.to_string()), baseline, peak)
            }
            Input::Add {
                name,
                source,
                kind,
                item,
            } => {
                if name.is_empty() || rlq_vault::paths::slug(name) != *name {
                    return Err(Fault::Invalid);
                }
                let (dir, inv, baseline) = self.import(source, kind, item.as_deref())?;
                let v = self.open()?;
                effect = Effect::Costly;
                let generation = v.generation(&self.vault)?;
                if v.staging.fat_file_limit()? {
                    file_limits::archive(true, &inv.sizes())?
                }
                file_limits::writer(&v)?;
                let budget =
                    disk::archive_budget(&v, self.local(false)?.as_ref(), &dir, &inv, name)?;
                generation.verify_vault(&v, &self.vault)?;
                copy_bytes = budget.copy_bytes;
                let baseline = digest(&(baseline, &budget))?;
                let peak = budget.peak_bytes;
                files = selections(&inv);
                (v.root, Some(v.id.to_string()), baseline, peak)
            }
            Input::CopyAll { to } => {
                let src = self.open()?;
                let dst = self.other(to)?.open()?;
                let mut models = self.list()?;
                if models.is_empty() {
                    return Err(Fault::Missing);
                }
                models.sort_by(|a, b| a.location.cmp(&b.location));
                let mut peak = 0u64;
                effect = Effect::Costly;
                let mut seen = std::collections::BTreeSet::new();
                let shared = shared_backing(&src.root, &dst.root)?;
                for model in models {
                    if !seen.insert(model.id.clone()) {
                        return Err(Fault::Damage);
                    }
                    let b = self.batch_backup(&model, to)?;
                    if b.m != model
                        || b.src.root.identity() != src.root.identity()
                        || b.dst.root.identity() != dst.root.identity()
                        || b.dst.id != dst.id
                        || b.src.id != src.id
                    {
                        return Err(Fault::Changed);
                    }
                    let item = b.summary(shared)?;
                    if item.backup.mode == CopyMode::Create && !b.check.intact() {
                        return Err(Fault::Damage);
                    }
                    copy_bytes = copy_bytes
                        .checked_add(item.copy_bytes)
                        .ok_or(Fault::Invalid)?;
                    peak = peak.checked_add(item.peak_bytes).ok_or(Fault::Invalid)?;
                    batch.push(item);
                }
                src.unchanged()?;
                dst.unchanged()?;
                (dst.root, Some(dst.id.to_string()), digest(&batch)?, peak)
            }
            Input::Copy { model, to, from } => {
                let b = self.backup(model, to, from)?;
                effect = Effect::Costly;
                let item = b.summary(shared_backing(&b.src.root, &b.dst.root)?)?;
                copy_bytes = item.copy_bytes;
                let peak = item.peak_bytes;
                backup = Some(item.backup);
                (b.dst.root, Some(b.dst.id.to_string()), b.baseline, peak)
            }
            Input::ChatHistory { .. }
            | Input::GatewayIdle { .. }
            | Input::GatewayPort { .. }
            | Input::DefaultVault { .. } => {
                let change = self.preference_change(&catalogue, &input)?;
                (change.local, Some(change.scope), change.baseline, 0)
            }
            Input::Forget { vault } => {
                let local = self.local(false)?.ok_or(Fault::Missing)?;
                if catalogue.vault_trash.contains_key(vault)
                    || catalogue.requires_drive_record(vault)
                    || preferences::read(&local)?.as_ref() == Some(vault)
                {
                    return Err(Fault::Changed);
                }
                if !catalogue.drives.contains_key(vault) {
                    return Err(Fault::Missing);
                }
                (
                    self.local(false)?.ok_or(Fault::Missing)?,
                    Some(vault.clone()),
                    digest(&catalogue)?,
                    0,
                )
            }
            Input::PackExport { to } => {
                let path = host_path(to.into())?;
                let (dir, leaf) = parent(&path)?;
                dir.require_local_write()?;
                // An occupied leaf is a conflict, not an ancestor directory.
                // Never publish before checking both protected trees below.
                if optional(dir.read(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                separate(&path, &self.vault)?;
                separate(&path, &self.home)?;
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let export = self.pack_export(&local)?;
                copy_bytes = export.bytes.len() as u64;
                (
                    dir,
                    Some(export.vault.to_string()),
                    export.baseline,
                    copy_bytes,
                )
            }
            Input::SourceAlerts { targets } => {
                let (id, scope) = self.alert_scope(&catalogue, targets.as_deref())?;
                (
                    self.local(false)?.ok_or(Fault::Missing)?,
                    Some(id.to_string()),
                    scope,
                    0,
                )
            }
            Input::ProbeNvidia { .. } => {
                let probe = self.prepare_probe(&input)?;
                let v = self.open()?;
                effect = Effect::Costly;
                (v.root, Some(v.id.to_string()), probe.baseline, 0)
            }
            Input::ClearFit => {
                let (vault, baseline) = self.capacity_reset(&catalogue)?;
                (
                    self.local(false)?.ok_or(Fault::Missing)?,
                    Some(vault.to_string()),
                    baseline,
                    0,
                )
            }
            Input::RememberFit => {
                let snapshot = self.capacity(&catalogue)?;
                (
                    self.local(false)?.ok_or(Fault::Missing)?,
                    Some(snapshot.vault.to_string()),
                    snapshot.baseline,
                    0,
                )
            }
            Input::Wish { repo } => {
                wishes::validate(repo)?;
                if catalogue.wishes.len() >= 1024 || catalogue.wishes.contains(repo) {
                    return Err(Fault::Invalid);
                }
                let v = self.open()?;
                (v.root, Some(v.id.to_string()), digest(&repo)?, 0)
            }
            Input::Sources { targets } => {
                if self.offline || !cfg!(feature = "https") {
                    return Err(Fault::Offline);
                }
                if *targets != self.source_targets()? {
                    return Err(Fault::Changed);
                }
                let v = self.open()?;
                (v.root, Some(v.id.to_string()), digest(targets)?, 0)
            }
            Input::Register => {
                self.remember(&mut catalogue)?;
                let v = self.open()?;
                (
                    v.root,
                    Some(v.id.to_string()),
                    digest(&(v.public_key, self.list()?))?,
                    0,
                )
            }
            Input::Destroy { .. } | Input::EmptyTrash { .. } => {
                let v = self.open()?;
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let (selected, _) = self.deletion_set(&v, &local, &catalogue, &input)?;
                file_limits::writer(&v)?;
                deletions = selected;
                effect = Effect::Permanent;
                let baseline = digest(&(&deletions, v.descriptor_digest()))?;
                (v.root, Some(v.id.to_string()), baseline, 0)
            }
            Input::CopyGoal {
                copies: Some(0), ..
            } => return Err(Fault::Invalid),
            Input::CopyGoal { model, .. }
            | Input::Priority { model, .. }
            | Input::Remove { model } => {
                let (v, d, m, c) = self.scan(model)?;
                if !c.intact() {
                    return Err(Fault::Damage);
                }
                if matches!(input, Input::Remove { .. }) {
                    file_limits::writer(&v)?;
                    let same = self
                        .list()?
                        .into_iter()
                        .filter(|item| item.content_id == m.content_id)
                        .collect::<Vec<_>>();
                    removal = Some(
                        self.protection(&same, &catalogue)?
                            .into_iter()
                            .next()
                            .ok_or(Fault::Changed)?,
                    );
                }
                (d, Some(v.id.to_string()), digest(&(m, c.observation))?, 0)
            }
            Input::Undo | Input::RestoreTrash { .. } => {
                let v = self.open()?;
                let item = catalogue
                    .trash
                    .iter()
                    .rev()
                    .find(|x| {
                        x.vault == v.id.to_string()
                            && match &input {
                                Input::RestoreTrash { model } => x.original.id == *model,
                                _ => !x.from_add,
                            }
                    })
                    .ok_or(Fault::Missing)?;
                let (group, leaf) = item
                    .original
                    .location
                    .split_once('/')
                    .ok_or(Fault::Invalid)?;
                if optional(v.models.child(group)?.child(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                let d = v.trash.child(&item.leaf)?;
                file_limits::writer(&v)?;
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let check = disk::inspect(&v, &local, &d)?;
                if check.observation != item.observation
                    || !check.intact()
                    || info(&d, &v, Some(&local), item.original.location.clone())? != item.original
                {
                    return Err(Fault::Changed);
                }
                (d, Some(v.id.to_string()), digest(item)?, 0)
            }
            Input::AddKit => {
                let (v, baseline) = self.kit_destination()?;
                (v.root, Some(v.id.to_string()), baseline, 0)
            }
            Input::Create { name } => {
                if catalogue.vault_trash.keys().any(|id| {
                    catalogue
                        .drives
                        .get(id)
                        .is_some_and(|d| Path::new(&d.path) == self.vault)
                }) {
                    return Err(Fault::Changed);
                }
                if !rlq_vault::paths::component(name) {
                    return Err(Fault::Invalid);
                }
                let (p, leaf) = parent(&self.vault)?;
                if optional(p.child(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                outside_remembered(&catalogue, &self.vault)
                    .and_then(|()| p.require_restore_location(leaf).map_err(|_| Fault::Invalid))
                    .map_err(destination_error)?;
                let key = match self.local(false)? {
                    Some(dir) => optional(dir.identity_key(false))?.map(|k| k.public_key()),
                    None => None,
                };
                (p, None, key.unwrap_or_default(), 65536)
            }
            Input::Check { model } => {
                let (v, dir, _, c) = self.scan(model)?;
                let size = repair_cost(&v, &dir, &c)?;
                file_limits::writer(&v)?;
                (
                    dir,
                    Some(v.id.to_string()),
                    format!("{}-{}", c.pin.record, c.observation),
                    size,
                )
            }
        };
        if !files.is_empty() && peak > 0 {
            file_limits::files(root.fat_file_limit()?, files.iter().map(|f| f.size))?;
        }
        let (unit, free) = root.available()?;
        let mut peak = peak;
        let mut kit = None;
        if self.kit.is_some() {
            let (media, mut detail) = self.media()?;
            if let Input::Copy { to, .. } | Input::CopyAll { to } = &input {
                separate(Path::new(to), Path::new(&detail.source))?;
            }
            if !matches!(input, Input::Create { .. }) {
                let destination = match &input {
                    Input::Copy { to, .. } | Input::CopyAll { to } => self.other(to)?.open()?,
                    _ => self.open()?,
                };
                if destination.root.identity() != root.identity() {
                    return Err(Fault::Changed);
                }
                if self.pending_kits(&destination)?.contains(&detail.id) {
                    return Err(Fault::Changed);
                }
                detail.present = media
                    .present(&root.child("recovery")?)
                    .map_err(kit_identity_error)?;
            }
            if !detail.present {
                file_limits::files(root.fat_file_limit()?, [media.archive_bytes()])?;
                peak = peak
                    .checked_add(media.cost(unit, free)?)
                    .ok_or(Fault::Invalid)?;
                copy_bytes = copy_bytes.checked_add(detail.bytes).ok_or(Fault::Invalid)?;
            }
            effect = Effect::Costly;
            kit = Some(detail);
        }
        if peak > 0 && root.fat_file_limit()? {
            return Err(Fault::FatWrite);
        }
        if matches!(input, Input::Create { .. }) {
            root.require_vault_mount()
                .map_err(file_limits::writer_fault)?;
        }
        check_plan_space(peak, free)?;
        let direct = matches!(
            input,
            Input::Web { .. } | Input::PackSave { .. } | Input::Family { .. }
        );
        let mut p = Plan {
            kit_removal,
            adoption,
            vault_contents,
            removal_history: vec![],
            evidence_storage,
            trust_change: kit.is_some()
                || matches!(
                    input,
                    Input::Adopt { .. }
                        | Input::InstallClient { .. }
                        | Input::RepairEngine {
                            recovery_sha256: Some(_),
                            ..
                        }
                        | Input::FetchEngine { .. }
                        | Input::AddEngine { .. }
                        | Input::AddConversion { .. }
                        | Input::ChatHistory {
                            enabled: Some(true)
                        }
                ),
            kit,
            inverse: None,
            permanent: effect == Effect::Permanent,
            deletions,
            version: 1,
            plan_id: id.to_string(),
            created_at: now,
            expires_at: now.checked_add(1800).ok_or(Fault::Invalid)?,
            caller: self.caller.clone(),
            private_context: binding,
            destination: match &input {
                Input::Organize { .. } => "RELIQUARY_HOME/organizer.json".into(),
                Input::UpdateWish { .. }
                | Input::Wish { .. }
                | Input::ClearFit
                | Input::RememberFit => "RELIQUARY_HOME/drives.json".into(),
                Input::DiscardRepair { job } => format!("VAULT/.reliquary/staging/{job}"),
                Input::DiscardTails { .. } if self.offline_desktop() => "VAULT".into(),
                Input::Adopt { .. } if self.offline_desktop() => "RELIQUARY_HOME".into(),
                Input::Adopt { .. } => self.home.to_str().ok_or(Fault::Invalid)?.into(),
                Input::TrashVault { .. }
                | Input::RestoreVault { .. }
                | Input::PurgeVault { .. }
                | Input::FinishDeletion { .. }
                | Input::RemoveKit { .. }
                | Input::RemoveEngine { .. }
                    if cleanup_destination.is_some() =>
                {
                    cleanup_destination.ok_or(Fault::Changed)?
                }
                Input::RemoveEngine { version, .. }
                | Input::RepairEngine { version, .. }
                | Input::AddEngine { version, .. } => {
                    format!("VAULT/engines/llama.cpp/{version}")
                }
                Input::AddConversion { .. }
                | Input::ImportOllama { .. }
                | Input::CacheEngine { .. } => cache_destination.ok_or(Fault::Invalid)?,
                Input::SaveComparison { .. } => {
                    format!("RELIQUARY_HOME/{}", compare::delivery::name(id))
                }
                Input::ChatHistory { .. }
                | Input::GatewayIdle { .. }
                | Input::GatewayPort { .. }
                | Input::DefaultVault { .. } => "RELIQUARY_HOME/config.toml".into(),
                Input::InstallClient { .. } => client_destination.ok_or(Fault::Invalid)?.into(),
                Input::SourceAlerts { .. } if self.desktop_alerts.is_some() => {
                    "RELIQUARY_HOME/drives.json".into()
                }
                Input::SourceAlerts { .. } => self.home.to_str().ok_or(Fault::Invalid)?.into(),
                Input::FetchEngine { to, .. }
                | Input::ExportEngineRecovery { to, .. }
                | Input::PackExport { to }
                | Input::ExportTails { to, .. }
                | Input::Export { to, .. }
                | Input::Copy { to, .. }
                | Input::CopyAll { to } => to.clone(),
                _ => self.vault.to_str().ok_or(Fault::Invalid)?.into(),
            },
            vault_id,
            device: root.identity().device,
            directory: root.identity().inode,
            baseline: digest(&(baseline, self.catalogue()?))?,
            effect,
            offline: self.offline,
            network: matches!(
                input,
                Input::FetchEngine { .. } | Input::ImportOllama { .. }
            ) || !pack_items.is_empty()
                || remote.is_some()
                || matches!(input, Input::Web { .. } | Input::Sources { .. }),
            execution: matches!(
                input,
                Input::ImportOllama { .. } | Input::ProbeNvidia { .. }
            ),
            disclosure: matches!(
                input,
                Input::ImportOllama { .. }
                    | Input::InstallClient { .. }
                    | Input::ExportTails { .. }
                    | Input::Export { .. }
                    | Input::ExportEngineRecovery { .. }
                    | Input::Sources { .. }
                    | Input::SourceAlerts { targets: Some(_) }
            ) || matches!(
                &input,
                Input::Hub {
                    use_hf_token: true,
                    ..
                }
            ),
            input,

            download_bytes: if fetch_bytes > 0 {
                fetch_bytes
            } else if direct {
                copy_bytes
            } else {
                remote.as_ref().map_or(0, RemotePlan::download_bytes)
            },
            engine_damage,
            dependent_kits,
            pack_items,
            remote,
            removal,
            backup,
            batch,
            web_retry_bytes,
            copy_bytes,
            peak_bytes: peak,
            free_bytes: free,
            files,
            plan_hash: String::new(),
        };
        profile.verify(self, &p.private_context)?;
        if p.removal.is_some() || !p.deletions.is_empty() {
            let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
            p.removal_history = removal_history(&local, &catalogue, &p)?;
        }
        p.plan_hash = p.digest()?;
        if !p.pack_items.is_empty() || !p.removal_history.is_empty() {
            let raw = serde_json::to_vec(&p).map_err(|_| Fault::Invalid)?;
            records::parse(&raw).map_err(|_| Fault::Unsupported)?;
        }
        Ok(p)
    }
    pub fn apply(
        &self,
        input: &Input,
        p: &Plan,
        approval: Approval,
        events: impl FnMut(Event),
    ) -> Result<Output> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.apply_guarded(input, p, approval, events, |_| Ok(()), &|_| Ok(()))
    }
    fn apply_guarded(
        &self,
        input: &Input,
        p: &Plan,
        approval: Approval,
        mut events: impl FnMut(Event),
        before_commit: impl FnOnce(&Directory) -> Result<()>,
        transfer: disk::Transfer<'_>,
    ) -> Result<Output> {
        let now = Timestamp::now().as_second();
        if p.expires_at <= now || p.created_at > now {
            return Err(Fault::Expired);
        }
        if p.input != *input || p.plan_hash != p.digest()? || !approval.matches(p) {
            return Err(Fault::Changed);
        }
        if p.engine_damage.iter().any(|d| !d.repairable) {
            return Err(Fault::Damage);
        }
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let key = format!("{}.receipt", p.plan_id);
        if let Some(local) = self.local(false)?
            && optional(local.read(&key))?.is_some()
        {
            return Err(Fault::Replay);
        }
        let profile = Profile::capture(self)?;
        profile.verify(self, &p.private_context)?;
        let current = self.build(
            input.clone(),
            id,
            p.created_at,
            Some((p, &p.private_context)),
        )?;
        if current.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        let (local, host, active_context) = profile.activate(self, p)?;
        if let Some(alerts) = &self.desktop_alerts {
            alerts.activated(&local, host)?;
        }
        if matches!(
            input,
            Input::Adopt {
                initialize: false,
                ..
            }
        ) && (p.device, p.directory) != (local.identity().device, local.identity().inode)
        {
            return Err(Fault::Changed);
        }
        let _lock = local.lock(host)?;
        let verify_profile = || {
            _lock.verify().map_err(|_| Fault::Changed)?;
            if Profile::capture(self)?.binding(self)? != active_context {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        if optional(local.read(&key))?.is_some() {
            return Err(Fault::Replay);
        }
        verify_profile()?;
        let maintenance = |v: &Vault, dir: &Directory, check: &Check| {
            let invalid = Failure::io(ErrorKind::InvalidData);
            verify_profile().map_err(|_| invalid)?;
            if Directory::absolute(&self.vault)?.identity() != v.root.identity()
                || p.vault_id != Some(v.id.to_string())
                || (p.device, p.directory) != (dir.identity().device, dir.identity().inode)
                || local.pin(v.id, check.pin.model)?.as_ref() != Some(&check.pin)
            {
                return Err(invalid);
            }
            Ok(())
        };
        let named = |path: &Path, v: &Vault| {
            let invalid = Failure::io(ErrorKind::InvalidData);
            verify_profile().map_err(|_| invalid)?;
            if Directory::absolute(path)?.identity() != v.root.identity() {
                return Err(invalid);
            }
            v.unchanged()
        };
        let copy = |b: &Backup, to: &str, from: &[String]| -> Result<_> {
            let verify = || {
                named(&self.vault, &b.src)?;
                named(Path::new(to), &b.dst)?;
                b.dst.root.require_vault_location()?;
                b.dir.verify()?;
                if b.donors.len() != from.len()
                    || local.pin(b.src.id, b.check.pin.model)?.as_ref() != Some(&b.check.pin)
                {
                    return Err(Failure::io(ErrorKind::InvalidData));
                }
                for ((v, dir), path) in b.donors.iter().zip(from) {
                    named(Path::new(path), v)?;
                    dir.verify()?;
                }
                Ok(())
            };
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            verify().map_err(|_| Fault::Changed)?;
            let tx = b.dst.guarded_writer(host, &verify)?;
            let result = b.execute(&local, &tx, transfer);
            verify().map_err(|_| Fault::Changed)?;
            result
        };
        let records = CatalogueWriter::capture(&local, &_lock, &verify_profile)?;
        let persist = |c: &Catalogue| records.save(c);
        let mut locked = self.build(input.clone(), id, p.created_at, Some((p, &active_context)))?;
        if locked.private_context != active_context {
            return Err(Fault::Changed);
        }
        // Only our own exclusive initialization can change this binding.
        // Compare every other approved field under the profile lock.
        locked.private_context.clone_from(&p.private_context);
        if locked.digest()? != p.plan_hash {
            return Err(Fault::Changed);
        }
        if Timestamp::now().as_second() >= p.expires_at {
            return Err(Fault::Expired);
        }
        before_commit(&local)?;
        records.verify()?;
        if Timestamp::now().as_second() >= p.expires_at {
            return Err(Fault::Expired);
        }
        local.put_new(&key, p.plan_hash.as_bytes())?;
        let total = p.download_bytes.max(p.copy_bytes);
        let mut sequence = 0;
        let mut emit = |phase: &str, file: Option<u64>, completed: u64| {
            sequence += 1;
            events(Event {
                operation_id: p.plan_id.clone(),
                sequence,
                file,
                completed_bytes: (total > 0).then_some(completed),
                total_bytes: (total > 0).then_some(total),
                phase: phase.into(),
                message_key: phase.into(),
            });
        };
        emit("started", None, 0);
        verify_profile()?;
        #[cfg(feature = "https")]
        let mut source_watch = if matches!(input, Input::Sources { .. }) {
            Some(wishes::Watch::new(self, &local, &_lock, host, Some(p))?)
        } else {
            None
        };
        let mut catalogue = self.catalogue()?;
        records.verify()?;
        #[cfg(feature = "https")]
        let mut reused_bytes = None;
        #[cfg(not(feature = "https"))]
        let reused_bytes = None;
        let inverse = p.inverse.as_ref().map(Inverse::input);
        let effective = inverse.as_ref().unwrap_or(input);
        #[cfg(feature = "https")]
        let observations = if let Input::Sources { targets } = input {
            if digest(&(digest(targets)?, &catalogue))? != p.baseline {
                return Err(Fault::Changed);
            }
            let watch = source_watch.as_mut().ok_or(Fault::Changed)?;
            watch.bind(targets)?;
            wishes::check(targets, &mut catalogue, watch)?
        } else {
            vec![]
        };
        #[cfg(not(feature = "https"))]
        let observations = vec![];
        let bound = |s: String| digest(&(s, &catalogue));
        let setting_target = |model: &str| -> Result<(Vault, Model)> {
            let (v, d, m, c) = self.scan(model)?;
            if bound(digest(&(&m, &c.observation))?)? != p.baseline
                || !c.intact()
                || d.identity().device != p.device
                || d.identity().inode != p.directory
                || p.vault_id != Some(v.id.to_string())
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            Ok((v, m))
        };
        #[cfg(feature = "https")]
        let mut model_ids = Vec::new();
        #[cfg(not(feature = "https"))]
        let model_ids = Vec::new();
        let mut newly_fitting = None;
        let mut fitting_models = Vec::new();
        let mut devices = None;
        let mut fit = None;
        let mut rescue = None;
        let mut identity_sha256 = None;
        let vault_authority = |v: &Vault| {
            named(&self.vault, v)?;
            if p.vault_id != Some(v.id.to_string())
                || (p.device, p.directory) != (v.root.identity().device, v.root.identity().inode)
            {
                return Err(Failure::io(ErrorKind::InvalidData));
            }
            Ok(())
        };
        let (vault_id, model_id) = match effective {
            Input::Organize { revision, edit } => {
                let v = self.open()?;
                vault_authority(&v)?;
                let preview = self.preview_organization(revision, edit.clone())?;
                if bound(digest(&preview)?)? != p.baseline {
                    return Err(Fault::Changed);
                }
                self.edit_organization(&local, revision, edit.clone(), Some(&_lock))?;
                (v.id, None)
            }
            Input::UpdateWish { repo, replacement } => {
                let v = self.open()?;
                vault_authority(&v)?;
                if bound(digest(input)?)? != p.baseline || !catalogue.wishes.remove(repo) {
                    return Err(Fault::Changed);
                }
                if let Some(new) = replacement {
                    catalogue.wishes.insert(new.clone());
                }
                (v.id, None)
            }
            Input::TrashVault { vault }
            | Input::RestoreVault { vault }
            | Input::PurgeVault { vault } => {
                self.apply_vault_review(
                    &mut catalogue,
                    vault,
                    p,
                    &local,
                    &verify_profile,
                    &persist,
                )?;
                (records::id(vault).map_err(|_| Fault::Invalid)?, None)
            }
            Input::DiscardRepair { job } => {
                let v = self.open()?;
                let verify = || {
                    vault_authority(&v)?;
                    let now = Timestamp::now().as_second();
                    if now < p.created_at || now >= p.expires_at {
                        return Err(Failure::io(ErrorKind::TimedOut));
                    }
                    Ok(())
                };
                let tx = v.guarded_writer(host, &verify)?;
                let review = disk::RetainedRepair::review(
                    &v,
                    &local,
                    records::id(job).map_err(|_| Fault::Invalid)?,
                )?;
                if !matches!(self.caller.as_str(), "cli" | "desktop")
                    || !p.permanent
                    || p.effect != Effect::Permanent
                    || p.confirmation()? != job
                    || p.files != repair_files(&review)
                    || p.baseline != bound(review.binding()?)?
                    || p.destination != format!("VAULT/.reliquary/staging/{job}")
                {
                    return Err(Fault::Changed);
                }
                review.apply(&tx, &local, id)?;
                (v.id, None)
            }
            Input::FinishDeletion { model } => {
                let v = self.open()?;
                let verify = || vault_authority(&v);
                let tx = v.guarded_writer(host, &verify)?;
                let review = disposal::review(&v, &local, &catalogue, model)?;
                if !self.can_finish_deletion()
                    || !p.permanent
                    || p.effect != Effect::Permanent
                    || p.confirmation()? != model
                    || p.destination != review.destination
                    || p.files != review.files
                    || p.baseline != bound(review.baseline)?
                    || p.vault_id != Some(v.id.to_string())
                    || p.device != v.root.identity().device
                    || p.directory != v.root.identity().inode
                {
                    return Err(Fault::Changed);
                }
                review.target.apply(&v, &tx, id, || {
                    tx.verify()?;
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Failure::io(ErrorKind::TimedOut));
                    }
                    persist(&catalogue).map_err(|_| Failure::io(ErrorKind::InvalidData))
                })?;
                catalogue
                    .model_removals
                    .remove(&format!("{}/{model}", v.id))
                    .ok_or(Fault::Changed)?;
                emit("delete-finished", None, 0);
                (v.id, None)
            }
            Input::RemoveKit { .. } => {
                let review = self.kit_removal(
                    effective,
                    &mut catalogue,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        host,
                        id,
                        &local,
                    )),
                )?;
                emit("delete-finished", None, 0);
                (review.vault, None)
            }
            Input::RemoveEngine { .. } => {
                let review = self.runtime_removal(
                    effective,
                    &mut catalogue,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        host,
                        id,
                        &local,
                    )),
                )?;
                emit("delete-finished", None, 0);
                (review.vault, None)
            }
            Input::ExportEngineRecovery { .. } => {
                let export = self.runtime_export(
                    effective,
                    &catalogue,
                    Some(EngineApproval {
                        plan: p,
                        verify_profile: &verify_profile,
                        persist: &persist,
                    }),
                )?;
                (export.vault, None)
            }
            Input::RepairEngine { .. } => {
                if p.engine_damage.iter().any(|d| !d.intact) {
                    emit("repairing", None, 0);
                }
                let review = self.runtime_repair(
                    effective,
                    &catalogue,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        host,
                        id,
                    )),
                )?;
                (review.vault, None)
            }
            #[cfg(not(feature = "https"))]
            Input::FetchEngine { .. } => return Err(Fault::Offline),
            #[cfg(feature = "https")]
            Input::FetchEngine { .. } => {
                let fetch = self.fetch_review(
                    effective,
                    &catalogue,
                    None,
                    Some(EngineApproval {
                        plan: p,
                        verify_profile: &verify_profile,
                        persist: &persist,
                    }),
                )?;
                reused_bytes = Some(fetch.reused);
                emit("promoted", None, total);
                (fetch.vault, None)
            }
            Input::AddConversion { .. } => {
                let review = self.conversion_review(
                    effective,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        host,
                        id,
                        &catalogue,
                    )),
                )?;
                emit("promoted", None, review.bytes);
                (review.vault, None)
            }
            Input::AddEngine { .. } => {
                let review = self.bundle_review(
                    effective,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        &mut catalogue,
                        host,
                        id,
                        &local,
                    )),
                )?;
                emit("promoted", None, review.bytes);
                (review.vault, None)
            }
            Input::ImportOllama { model, .. } => {
                let review =
                    self.ollama_review(effective, id, Some((p, &catalogue, &local, &_lock)))?;
                emit("promoted", None, review.bytes);
                (review.vault, Some(model.clone()))
            }
            Input::CacheEngine { .. } => {
                let review = self.cache_review(
                    effective,
                    Some((
                        EngineApproval {
                            plan: p,
                            verify_profile: &verify_profile,
                            persist: &persist,
                        },
                        &catalogue,
                        &local,
                        &_lock,
                    )),
                )?;
                emit(
                    if p.permanent {
                        "delete-finished"
                    } else {
                        "promoted"
                    },
                    None,
                    review.bytes,
                );
                (review.vault, None)
            }
            Input::SaveComparison { .. } => {
                let vault = self.open()?;
                if p.vault_id != Some(vault.id.to_string())
                    || p.baseline != bound(compare::delivery::baseline(&vault, &p.files)?)?
                {
                    return Err(Fault::Changed);
                }
                self.report_bundle(effective)?.publish(&local, id, p, &|| {
                    verify_profile()?;
                    named(&self.vault, &vault).map_err(|_| Fault::Changed)?;
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    Ok(())
                })?;
                emit("promoted", None, total);
                (vault.id, None)
            }
            Input::InstallClient { registration } => {
                let review = self.install_review(registration)?;
                if p.baseline != bound(review.baseline.clone())?
                    || p.vault_id.as_ref() != Some(&review.vault)
                    || p.device != review.dir.identity().device
                    || p.directory != review.dir.identity().inode
                    || Timestamp::now().as_second() >= p.expires_at
                {
                    return Err(Fault::Changed);
                }
                review.apply(|| {
                    let fresh = self.install_review(registration)?;
                    verify_profile()?;
                    if fresh.baseline != review.baseline
                        || fresh.dir.identity() != review.dir.identity()
                    {
                        return Err(Fault::Changed);
                    }
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    Ok(())
                })?;
                (
                    records::id(&review.vault).map_err(|_| Fault::Invalid)?,
                    None,
                )
            }
            #[cfg(not(feature = "https"))]
            Input::Web { .. }
            | Input::Hub { .. }
            | Input::PackSave { .. }
            | Input::Family { .. } => {
                return Err(Fault::Offline);
            }
            #[cfg(feature = "https")]
            Input::Web {
                file,
                name,
                sha256,
                between,
                alternative,
                source_digest,
                ..
            } => {
                use rlq_vault::fsx::Phase;
                let v = self.open()?;
                let verify = || named(&self.vault, &v);
                let tx = v.guarded_writer(host, &verify)?;
                let mut retry = false;
                let mut transfer = rlq_source::hub::direct::Transfer::new(
                    id,
                    p.download_bytes,
                    p.web_retry_bytes.ok_or(Fault::Changed)?,
                )
                .map_err(crate::remote::fault)?;
                let mut streams = 0u32;
                let mut checkpoints = std::collections::BTreeMap::new();
                let mut hint = None;
                let revoked = std::cell::Cell::new(false);
                let permitted = || {
                    revoked.set(revoked.get() || tx.verify().is_err());
                    !revoked.get()
                };
                let (stage, hash) = loop {
                    let web = self.probe(input, &permitted)?;
                    if p.baseline
                        != bound(digest(&(
                            web.size(),
                            web.validator(),
                            web.ranges(),
                            v.descriptor_digest(),
                        ))?)?
                        || web.size() != p.download_bytes
                        || p.vault_id != Some(v.id.to_string())
                        || v.root.identity().device != p.device
                        || v.root.identity().inode != p.directory
                    {
                        return Err(Fault::Changed);
                    }
                    if (!retry || between.is_none()) && Timestamp::now().as_second() >= p.expires_at
                    {
                        return Err(Fault::Expired);
                    }
                    tx.verify()?;
                    if hint.is_none() {
                        let selection =
                            digest(&("web", source_digest, file, name, sha256, alternative))?;
                        hint = Some(disk::DownloadHint::begin(&v, &local, id, &selection)?);
                        tx.record(id, Phase::Intent, "download")?;
                    }
                    let mut storage = None;
                    let (stage, result) = if let Some(reference) = sha256
                        .as_deref()
                        .filter(|_| (!retry || between.is_some()) && web.ranges())
                    {
                        let identity =
                            web.checkpoint_id(reference).map_err(crate::remote::fault)?;
                        let leaf = if retry {
                            format!("web-retry-{id}")
                        } else {
                            format!("web-pinned-{identity}")
                        };
                        let stage = match optional(v.staging.child(&leaf))? {
                            Some(dir) => dir,
                            None => v.staging.mkdir(&leaf)?,
                        };
                        stage.require_vault_write()?;
                        let mut part = stage.part()?;
                        let result = web.resume(
                            &mut transfer,
                            reference,
                            &mut part,
                            || {
                                tx.verify().map_err(|_| rlq_source::Error::Storage)?;
                                v.unchanged().map_err(|_| rlq_source::Error::Replan)?;
                                if let Some(original) = alternative {
                                    if let Some(selection) = &self.desktop_alternative {
                                        selection
                                            .verify(self, input)
                                            .map_err(|_| rlq_source::Error::Replan)?;
                                    }
                                    let size = self.alternative_hub()?.missing_object_guarded(
                                        &original.repo,
                                        &original.revision,
                                        &original.path,
                                        reference,
                                        &permitted,
                                    )?;
                                    if size != web.size() {
                                        return Err(rlq_source::Error::Replan);
                                    }
                                }
                                Ok(())
                            },
                            || {
                                tx.verify().map_err(|e| {
                                    if e.0 == ErrorKind::InvalidData {
                                        storage = Some(Fault::Changed);
                                    } else {
                                        storage = Some(Fault::from(e));
                                    }
                                    rlq_source::Error::Storage
                                })
                            },
                            |n| {
                                if n < total {
                                    emit("bytes_done", Some(1), n);
                                }
                            },
                        );
                        if result.is_ok()
                            && let Some(stamp) = part.checkpoint_stamp()?
                        {
                            checkpoints.insert(file.clone(), stamp);
                        }
                        let result = result.map(|(verified, digest)| {
                            reused_bytes = Some(verified);
                            digest
                        });
                        (stage, result)
                    } else {
                        let stage = v.staging.mkdir(&format!("web-{id}-{streams}"))?;
                        streams = streams.checked_add(1).ok_or(Fault::Invalid)?;
                        let mut incoming = stage.incoming(web.size())?;
                        let result =
                            web.save(file, sha256.clone(), &mut transfer, |offset, bytes| {
                                tx.verify()
                                    .and_then(|()| incoming.append(offset, bytes))
                                    .map_err(|e| {
                                        storage = Some(Fault::from(e));
                                        rlq_source::Error::Storage
                                    })
                            });
                        if matches!(result, Err(rlq_source::Error::Interrupted)) {
                            transfer
                                .interrupted_guarded(&permitted)
                                .map_err(crate::remote::fault)?;
                            emit("warning", Some(1), 0);
                            continue;
                        }
                        if result.is_ok() {
                            tx.verify()?;
                            incoming.finish()?;
                        }
                        (stage, result)
                    };
                    if matches!(
                        result,
                        Err(rlq_source::Error::Mismatch | rlq_source::Error::Restart)
                    ) && !retry
                        && sha256.is_some()
                        && transfer.permits_restart()
                        && p.web_retry_bytes == Some(p.download_bytes)
                    {
                        retry = true;
                        emit("warning", Some(1), 0);
                        continue;
                    }
                    let hash =
                        result.map_err(|e| storage.unwrap_or_else(|| crate::remote::fault(e)))?;
                    rlq_source::hub::poll().map_err(crate::remote::fault)?;
                    break (stage, hash);
                };
                emit("bytes_done", Some(1), total);
                emit("checking", None, total);
                let mapping = [(file.clone(), "data.part".into())].into();
                let inv = if sha256.is_some() {
                    disk::Inventory::downloaded(
                        &stage,
                        "web",
                        mapping,
                        &[(file.clone(), p.download_bytes)].into(),
                    )?
                } else {
                    disk::Inventory::selected(&stage, "web", mapping)?
                };
                let (stamp, observed) = inv.files.get(file).ok_or(Fault::Damage)?;
                if stamp.len != p.download_bytes || records::hex_digest(*observed) != hash {
                    return Err(Fault::Damage);
                }
                emit("file_done", Some(1), total);
                tx.record(id, Phase::Completed, "download")?;
                let seal = disk::archive_locked(&tx, &local, &stage, &inv, name, &|_| Ok(()))?;
                tx.verify()?;
                hint.ok_or(Fault::Changed)?.complete()?;
                if self.caller == "desktop"
                    && seal
                        .finish_transfer(&tx, &stage, &inv, name, &checkpoints)
                        .is_err()
                {
                    emit("transfer-retained", None, total);
                }
                (v.id, Some(seal.pin.model.to_string()))
            }
            #[cfg(feature = "https")]
            Input::Hub { .. } | Input::PackSave { .. } | Input::Family { .. } => {
                use rlq_vault::fsx::Phase;
                let v = self.open()?;
                let (requests, approved, scope) =
                    if matches!(input, Input::PackSave { .. } | Input::Family { .. }) {
                        (
                            crate::remote::batch(input)?,
                            p.pack_items.as_slice(),
                            digest(&(&p.pack_items, v.descriptor_digest()))?,
                        )
                    } else {
                        let plan = p.remote.as_ref().ok_or(Fault::Changed)?;
                        (
                            vec![input.clone()],
                            std::slice::from_ref(plan),
                            digest(&(plan, v.descriptor_digest()))?,
                        )
                    };
                if requests.len() != approved.len()
                    || p.baseline != bound(scope)?
                    || p.vault_id != Some(v.id.to_string())
                    || v.root.identity().device != p.device
                    || v.root.identity().inode != p.directory
                {
                    return Err(Fault::Changed);
                }
                let mut offset = 0u64;
                let mut file_offset = 0u64;
                let mut reused = 0u64;
                for (request, reviewed) in requests.iter().zip(approved) {
                    rlq_source::hub::poll().map_err(crate::remote::fault)?;
                    let Input::Hub {
                        expected,
                        name,
                        repo,
                        revision,
                        ..
                    } = request
                    else {
                        return Err(Fault::Invalid);
                    };
                    v.unchanged()?;
                    let verify = || named(&self.vault, &v);
                    let tx = v.guarded_writer(host, &verify)?;
                    let revoked = std::cell::Cell::new(false);
                    let permitted = || {
                        if revoked.get() || tx.verify().is_err() {
                            revoked.set(true);
                            return false;
                        }
                        true
                    };
                    let failure = |error| if revoked.get() { Fault::Changed } else { error };
                    let (mut hub, snapshot, mut details) = crate::remote::resolve_guarded(
                        request,
                        self.offline,
                        self.caller != "cli",
                        &permitted,
                    )
                    .map_err(failure)?;
                    self.review_reuse(&v, &catalogue, input, request, &snapshot, &mut details)?;
                    if &details != reviewed {
                        return Err(Fault::Changed);
                    }
                    if model_ids.is_empty() && Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    if pack::peak(reviewed)?.saturating_add(2 << 30) > v.staging.available()?.1 {
                        return Err(Fault::InsufficientSpace);
                    }
                    if let Some(existing) = &details.reuse {
                        tx.verify()?;
                        reused = reused.checked_add(details.bytes).ok_or(Fault::Invalid)?;
                        model_ids.push(existing.model_id.clone());
                        if !matches!(input, Input::Hub { .. }) {
                            emit("entry-sealed", Some(model_ids.len() as u64), offset);
                        }
                        continue;
                    }
                    let download_id = if matches!(input, Input::Hub { .. }) {
                        id
                    } else {
                        Uuid::now_v7()
                    };
                    let selection = digest(&(
                        "hub",
                        name,
                        repo,
                        &details.revision,
                        &details.selected,
                        expected,
                    ))?;
                    tx.verify()?;
                    let hint = disk::DownloadHint::begin(&v, &local, download_id, &selection)?;
                    tx.record(download_id, Phase::Intent, "download")?;
                    let budget = if self.caller != "cli" {
                        Some(
                            hub.limit_payload(if self.caller == "desktop" {
                                reviewed
                                    .download_bytes()
                                    .checked_add(reviewed.retry_allowance_bytes)
                                    .ok_or(Fault::Invalid)?
                            } else {
                                agent::allowance(p)?
                            })
                            .map_err(crate::remote::fault)?,
                        )
                    } else {
                        None
                    };
                    let charged = std::cell::Cell::new(0u64);
                    let account = || -> Result<()> {
                        if let Some(b) = &budget {
                            let n = b.received();
                            let delta = n.checked_sub(charged.replace(n)).ok_or(Fault::Damage)?;
                            if delta != 0 {
                                transfer(disk::TransferStep::Payload(delta))?;
                            }
                        }
                        Ok(())
                    };
                    let staged = snapshot
                        .stage_reporting(
                            download_id,
                            &v.staging,
                            &mut hub.guarded(&permitted),
                            || {
                                account().map_err(|_| rlq_source::Error::Storage)?;
                                rlq_source::hub::poll()?;
                                tx.verify().map_err(|_| rlq_source::Error::Storage)
                            },
                            |file, bytes, done| {
                                emit(
                                    if done { "file_done" } else { "bytes_done" },
                                    Some(file_offset.saturating_add(file)),
                                    offset.saturating_add(bytes),
                                )
                            },
                        )
                        .map_err(crate::remote::fault);
                    account()?;
                    let staged = staged.map_err(failure)?;
                    if budget.is_some() {
                        transfer(disk::TransferStep::Publish)?;
                    }
                    offset = offset.checked_add(details.bytes).ok_or(Fault::Invalid)?;
                    file_offset += details.selected.len() as u64;
                    emit("checking", None, offset);
                    rlq_source::hub::poll().map_err(crate::remote::fault)?;
                    let inv = disk::Inventory::downloaded(
                        &staged.directory,
                        "huggingface",
                        staged.mapping,
                        &details
                            .selected
                            .iter()
                            .map(|f| (f.path.clone(), f.size))
                            .collect(),
                    )?;
                    for f in &details.selected {
                        let (stamp, hash) = inv.files.get(&f.path).ok_or(Fault::Damage)?;
                        if stamp.len != f.size
                            || staged.digests.get(&f.path) != Some(&records::hex_digest(*hash))
                        {
                            return Err(Fault::Damage);
                        }
                    }
                    for f in expected {
                        if staged.digests.get(&f.path) != Some(&f.sha256) {
                            return Err(Fault::Damage);
                        }
                    }
                    reused = reused.checked_add(staged.reused).ok_or(Fault::Invalid)?;
                    let inv = inv.with_origin(disk::OriginInfo {
                        variant: details.variant,
                        missing: details.missing,
                        repo: repo.clone(),
                        revision: details.revision,
                        requested: revision.clone(),
                        licence: details.licence,
                        evidence: details
                            .selected
                            .into_iter()
                            .map(|f| (f.path, (f.algorithm, f.hash)))
                            .collect(),
                    })?;
                    tx.verify()?;
                    rlq_source::hub::poll().map_err(crate::remote::fault)?;
                    tx.record(download_id, Phase::Completed, "download")?;
                    let seal =
                        disk::archive_locked(&tx, &local, &staged.directory, &inv, name, &|_| {
                            Ok(())
                        })?;
                    tx.verify()?;
                    hint.complete()?;
                    model_ids.push(seal.pin.model.to_string());
                    if self.caller == "desktop"
                        && seal
                            .finish_transfer(
                                &tx,
                                &staged.directory,
                                &inv,
                                name,
                                &staged.checkpoints,
                            )
                            .is_err()
                    {
                        emit("transfer-retained", None, offset);
                    }
                    if matches!(input, Input::PackSave { .. } | Input::Family { .. }) {
                        // Each sealed entry survives cancellation of a later one.
                        // Persist its inventory before beginning another transfer.
                        self.remember(&mut catalogue)?;
                        catalogue.history.push((
                            download_id.to_string(),
                            if matches!(input, Input::Family { .. }) {
                                "family.entry"
                            } else {
                                "pack.entry"
                            }
                            .into(),
                            v.id.to_string(),
                        ));
                        tx.verify()?;
                        persist(&catalogue)?;
                        emit("entry-sealed", Some(model_ids.len() as u64), offset);
                    }
                }
                reused_bytes = Some(reused);
                (
                    v.id,
                    if matches!(input, Input::Hub { .. }) {
                        model_ids.pop()
                    } else {
                        None
                    },
                )
            }
            Input::ProbeNvidia {
                model,
                context,
                device,
                placement,
                ..
            } => {
                let v = self.open()?;
                let probe = self.prepare_probe(input)?;
                if !p.execution
                    || p.effect != Effect::Costly
                    || p.network
                    || p.disclosure
                    || p.baseline != bound(probe.baseline.clone())?
                    || p.vault_id != Some(v.id.to_string())
                    || (p.device, p.directory)
                        != (v.root.identity().device, v.root.identity().inode)
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                let data = probe.query()?;
                devices = Some(fit::nvidia_inventory(&data)?);
                if let Some(id) = device {
                    fit = Some(self.fit_listing(
                        model.as_deref(),
                        None,
                        *context,
                        id,
                        placement.as_deref(),
                        data.as_slice(),
                    )?);
                }
                (v.id, None)
            }
            Input::ClearFit => {
                let (vault, baseline) = self.capacity_reset(&catalogue)?;
                let id = vault.to_string();
                if bound(baseline)? != p.baseline
                    || p.directory != local.identity().inode
                    || p.device != local.identity().device
                    || p.vault_id.as_deref() != Some(id.as_str())
                {
                    return Err(Fault::Changed);
                }
                catalogue.capacity.remove(&id).ok_or(Fault::Changed)?;
                (vault, None)
            }
            Input::RememberFit => {
                let snapshot = self.capacity(&catalogue)?;
                if bound(snapshot.baseline.clone())? != p.baseline
                    || p.directory != local.identity().inode
                    || p.device != local.identity().device
                    || p.vault_id != Some(snapshot.vault.to_string())
                {
                    return Err(Fault::Changed);
                }
                fitting_models = snapshot.verify_notices(self, &local)?;
                newly_fitting = Some(
                    fitting_models
                        .iter()
                        .map(|model| model.name.clone())
                        .collect(),
                );
                catalogue
                    .capacity
                    .insert(snapshot.vault.to_string(), snapshot.state);
                (snapshot.vault, None)
            }
            Input::SourceAlerts { targets } => {
                let (id, scope) = self.alert_scope(&catalogue, targets.as_deref())?;
                if bound(scope.clone())? != p.baseline
                    || p.vault_id != Some(id.to_string())
                    || p.device != local.identity().device
                    || p.directory != local.identity().inode
                {
                    return Err(Fault::Changed);
                }
                if targets.is_some() {
                    catalogue.source_alerts.insert(id.to_string(), scope);
                } else {
                    catalogue.source_alerts.remove(&id.to_string());
                }
                (id, None)
            }
            Input::Wish { repo } => {
                catalogue.wishes.insert(repo.clone());
                (self.open()?.id, None)
            }
            Input::PackExport { to } => {
                let (dest, leaf) = parent(Path::new(to))?;
                let export = self.pack_export(&local)?;
                if optional(dest.read(leaf))?.is_some()
                    || bound(export.baseline.clone())? != p.baseline
                    || p.vault_id != Some(export.vault.to_string())
                    || dest.identity().inode != p.directory
                    || dest.identity().device != p.device
                {
                    return Err(Fault::Changed);
                }
                pack::publish(&dest, leaf, &export.bytes, || {
                    verify_profile()?;
                    export.verify(self, &local)?;
                    verify_profile()?;
                    if parent(Path::new(to))?.0.identity() != dest.identity() {
                        return Err(Fault::Changed);
                    }
                    dest.verify()?;
                    dest.require_local_write()?;
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    Ok(())
                })?;
                (export.vault, None)
            }
            Input::Sources { .. } | Input::Register => (self.open()?.id, None),
            Input::ChatHistory { .. }
            | Input::GatewayIdle { .. }
            | Input::GatewayPort { .. }
            | Input::DefaultVault { .. } => {
                let change = self.preference_change(&catalogue, effective)?;
                (change.commit(&mut catalogue, &_lock, p, &persist)?, None)
            }
            Input::Forget { vault } => {
                if catalogue.vault_trash.contains_key(vault)
                    || catalogue.requires_drive_record(vault)
                    || bound(digest(&catalogue)?)? != p.baseline
                {
                    return Err(Fault::Changed);
                }
                catalogue.forget_drive(vault);
                (records::id(vault).map_err(|_| Fault::Invalid)?, None)
            }
            Input::CopyGoal { model, copies } => {
                let (v, m) = setting_target(model)?;
                let key = v.id.to_string();
                let previous = match copies {
                    Some(n) => catalogue.goals.insert(m.content_id.clone(), *n),
                    None => catalogue.goals.remove(&m.content_id),
                };
                if p.inverse.is_some() {
                    catalogue.inverse.remove(&key);
                } else if previous != *copies {
                    catalogue.inverse.insert(
                        key,
                        Inverse::CopyGoal {
                            model: m.id.clone(),
                            content: m.content_id,
                            current: *copies,
                            previous,
                        },
                    );
                }
                (v.id, Some(m.id))
            }
            Input::Priority { model, high } => {
                let (v, m) = setting_target(model)?;
                let key = v.id.to_string();
                if let Some(Inverse::Priority { previous, .. }) = &p.inverse {
                    match previous {
                        Some(value) => {
                            catalogue.high.insert(m.content_id, *value);
                        }
                        None => {
                            catalogue.high.remove(&m.content_id);
                        }
                    }
                    catalogue.inverse.remove(&key);
                } else {
                    let previous = catalogue.high.insert(m.content_id.clone(), *high);
                    if previous != Some(*high) {
                        catalogue.inverse.insert(
                            key,
                            Inverse::Priority {
                                model: m.id.clone(),
                                content: m.content_id,
                                current: *high,
                                previous,
                            },
                        );
                    }
                }
                (v.id, Some(m.id))
            }
            Input::Restore { .. }
            | Input::SaveChat
            | Input::ClearHistory
            | Input::RemoveChat { .. } => {
                return Err(Fault::Invalid);
            }
            Input::Adopt { model, .. } => {
                let review = self.adoption(effective, &catalogue)?;
                if p.adoption.as_ref() != Some(&review.details)
                    || !p.trust_change
                    || p.vault_id != Some(review.pin.vault.to_string())
                    || bound(review.baseline.clone())? != p.baseline
                    || (p.device, p.directory)
                        != (
                            review.destination.identity().device,
                            review.destination.identity().inode,
                        )
                    || Directory::absolute(&self.home)?.identity() != local.identity()
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                review.publish(&local, || {
                    verify_profile()?;
                    let now = Timestamp::now().as_second();
                    if now < p.created_at || now >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    Ok(())
                })?;
                catalogue
                    .drives
                    .insert(review.pin.vault.to_string(), review.registration);
                (review.pin.vault, Some(model.clone()))
            }
            Input::DiscardTails { model } => {
                let (v, d, c, tails) = self.tail_discard(model)?;
                if !p.permanent
                    || p.effect != Effect::Permanent
                    || p.confirmation()? != model
                    || p.files != tail_files(&tails)
                    || p.baseline
                        != bound(digest(&(&c.pin.record, &c.observation, tails.items()))?)?
                    || p.vault_id != Some(v.id.to_string())
                    || d.identity().device != p.device
                    || d.identity().inode != p.directory
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                let verify = || maintenance(&v, &d, &c);
                verify().map_err(|_| Fault::Changed)?;
                let tx = v.guarded_writer(host, &verify)?;
                let result = tails.discard(&tx, &d, &local, &c, id);
                verify_profile()?;
                result?;
                (v.id, Some(c.pin.model.to_string()))
            }
            Input::ExportTails { model, to } => {
                let (v, d, m, c, dest, tails) = self.tail_export(model, to)?;
                if (self.offline_desktop() && !p.is_desktop_tails())
                    || p.files != tail_files(&tails)
                    || p.destination != *to
                    || !p.disclosure
                    || bound(digest(&(
                        m,
                        &c.observation,
                        d.identity().inode,
                        tails.items(),
                    ))?)?
                        != p.baseline
                    || p.device != dest.identity().device
                    || p.directory != dest.identity().inode
                    || p.vault_id != Some(v.id.to_string())
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                verify_profile()?;
                tails.export(
                    (&v, &self.vault),
                    &d,
                    &local,
                    &c,
                    (&dest, Path::new(to)),
                    id,
                )?;
                (v.id, Some(c.pin.model.to_string()))
            }
            Input::Export { model, to, index } => {
                let (v, d, m, c) = self.scan(model)?;
                let (dest, _) = parent(Path::new(to))?;
                let review = disk::EvidenceExport::review(&v, &self.vault, &d, &local, &c, *index)
                    .map_err(evidence_error)?;
                let files = evidence_files(&review);
                if Some(evidence_location(&v, &dest)?) != p.evidence_storage
                    || files != p.files
                    || bound(digest(&(m, &c.observation, &files, p.evidence_storage))?)?
                        != p.baseline
                    || dest.identity().inode != p.directory
                    || dest.identity().device != p.device
                    || review.peak(&dest)? != p.peak_bytes
                {
                    return Err(Fault::Changed);
                }
                verify_profile()?;
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                identity_sha256 = Some(review.export(&dest, Path::new(to), id)?);
                (v.id, Some(c.pin.model.to_string()))
            }
            Input::Add {
                name,
                source,
                kind,
                item,
            } => {
                let (dir, inv, baseline) = self.import(source, kind, item.as_deref())?;
                let v = self.open()?;
                let budget = disk::archive_budget(&v, Some(&local), &dir, &inv, name)?;
                let baseline = digest(&(baseline, &budget))?;
                if p.baseline != bound(baseline)?
                    || p.vault_id != Some(v.id.to_string())
                    || v.root.identity().device != p.device
                    || v.root.identity().inode != p.directory
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                let verify = || {
                    named(&self.vault, &v)?;
                    if Directory::absolute(Path::new(source))?.identity() != dir.identity() {
                        return Err(Failure::io(ErrorKind::InvalidData));
                    }
                    Ok(())
                };
                let tx = v.guarded_writer(host, &verify)?;
                let seal = disk::archive_reviewed(
                    &tx,
                    &local,
                    &dir,
                    &inv,
                    (name, Some(&budget)),
                    transfer,
                )?;
                tx.verify()?;
                if seal.created {
                    catalogue.inverse.insert(
                        v.id.to_string(),
                        Inverse::Added {
                            model: seal.pin.model.to_string(),
                            record: seal.pin.record.clone(),
                        },
                    );
                }
                (v.id, Some(seal.pin.model.to_string()))
            }
            Input::CopyAll { to } => {
                let destination = self.other(to)?;
                let dst = destination.open()?;
                if p.batch.is_empty()
                    || bound(digest(&p.batch)?)? != p.baseline
                    || p.vault_id != Some(dst.id.to_string())
                    || dst.root.identity().inode != p.directory
                    || dst.root.identity().device != p.device
                {
                    return Err(Fault::Changed);
                }
                let src = self.open()?;
                let shared = shared_backing(&src.root, &dst.root)?;
                let mut copied = 0u64;
                for item in &p.batch {
                    let b = self.batch_backup(&item.model, to)?;
                    if b.dst.id != dst.id
                        || b.dst.root.identity() != dst.root.identity()
                        || b.src.root.identity() != src.root.identity()
                        || b.src.id != src.id
                        || &b.summary(shared)? != item
                    {
                        return Err(Fault::Changed);
                    }
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    copy(&b, to, &[])?;
                    copied = copied.checked_add(item.copy_bytes).ok_or(Fault::Invalid)?;
                    emit("model_done", None, copied);
                }
                self.install_kit(&dst, p, host, &|| named(Path::new(to), &dst))?;
                dst.unchanged()?;
                destination.remember(&mut catalogue)?;
                (dst.id, None)
            }
            Input::Copy { model, to, from } => {
                let b = self.backup(model, to, from)?;
                if bound(b.baseline.clone())? != p.baseline
                    || p.vault_id != Some(b.dst.id.to_string())
                    || b.dst.root.identity().inode != p.directory
                    || b.dst.root.identity().device != p.device
                    || p.backup.as_ref()
                        != Some(&b.summary(shared_backing(&b.src.root, &b.dst.root)?)?.backup)
                {
                    return Err(Fault::Changed);
                }
                rescue = copy(&b, to, from)?;
                self.install_kit(&b.dst, p, host, &|| named(Path::new(to), &b.dst))?;
                self.other(to)?.remember(&mut catalogue)?;
                (b.dst.id, Some(b.m.id))
            }
            Input::Destroy { .. } | Input::EmptyTrash { .. } => {
                let v = self.open()?;
                let verify = || vault_authority(&v);
                let tx = v.guarded_writer(host, &verify)?;
                let (selected, targets) = self.deletion_set(&v, &local, &catalogue, input)?;
                if selected != p.deletions
                    || !p.permanent
                    || p.effect != Effect::Permanent
                    || bound(digest(&(&selected, v.descriptor_digest()))?)? != p.baseline
                    || p.directory != v.root.identity().inode
                    || p.device != v.root.identity().device
                {
                    return Err(Fault::Changed);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                tx.record(id, rlq_vault::fsx::Phase::Intent, "delete")?;
                for (target, entry) in targets.into_iter().zip(&selected) {
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    let key = v.id.to_string();
                    tx.verify()?;
                    disposal::prepare(&local, &mut catalogue, &v, p, entry, &target, &persist)?;
                    emit("delete-intent", None, 0);
                    target.apply(&v, &local, &tx, id, || {
                        emit("delete-staged", None, 0);
                        tx.verify()?;
                        disposal::retire(&mut catalogue, &key)
                            .and_then(|_| persist(&catalogue))
                            .map_err(|_| Failure::io(ErrorKind::InvalidData))?;
                        emit("delete-retired", None, 0);
                        Ok(())
                    })?;
                    tx.verify()?;
                    catalogue
                        .model_removals
                        .remove(&format!("{key}/{}", entry.model.id))
                        .ok_or(Fault::Changed)?;
                    persist(&catalogue)?;
                    emit("delete-finished", None, 0);
                }
                tx.record(id, rlq_vault::fsx::Phase::Completed, "delete")?;
                (v.id, None)
            }
            Input::Remove { model } => {
                let (v, d, m, c) = self.scan(model)?;
                let verify = || named(&self.vault, &v);
                let tx = v.guarded_writer(host, &verify)?;
                if bound(digest(&(&m, &c.observation))?)? != p.baseline
                    || disk::inspect(&v, &local, &d)? != c
                    || !c.intact()
                {
                    return Err(Fault::Changed);
                }
                maintenance(&v, &d, &c).map_err(|_| Fault::Changed)?;
                let (group, leaf) = m.location.split_once('/').ok_or(Fault::Invalid)?;
                let parent = v.models.child(group)?;
                parent.require_vault_write()?;
                v.trash.require_vault_write()?;
                let name = format!("{}-{}-{}", now, m.name, id);
                let item = Removed {
                    from_add: p.inverse.is_some(),
                    vault: v.id.to_string(),
                    original: m.clone(),
                    leaf: name.clone(),
                    observation: c.observation.clone(),
                };
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                tx.verify()?;
                prepare_move(&persist, &mut catalogue, &item, id, &d, false)?;
                tx.record(id, rlq_vault::fsx::Phase::Intent, "remove")?;
                maintenance(&v, &d, &c).map_err(|_| Fault::Changed)?;
                tx.verify()?;
                parent.promote(leaf, d.identity(), &v.trash, &name)?;
                emit("promoted", None, total);
                catalogue.pending.remove(&item.vault);
                catalogue.inverse.remove(&item.vault);
                catalogue.trash.push(item);
                tx.record(id, rlq_vault::fsx::Phase::Completed, "remove")?;
                (v.id, Some(m.id))
            }
            Input::Undo | Input::RestoreTrash { .. } => {
                let v = self.open()?;
                let verify = || named(&self.vault, &v);
                let tx = v.guarded_writer(host, &verify)?;
                let idx = catalogue
                    .trash
                    .iter()
                    .rposition(|item| {
                        item.vault == v.id.to_string()
                            && match effective {
                                Input::RestoreTrash { model } => item.original.id == *model,
                                _ => !item.from_add,
                            }
                    })
                    .ok_or(Fault::Missing)?;
                let item = catalogue.trash.get(idx).cloned().ok_or(Fault::Missing)?;
                let (group, leaf) = item
                    .original
                    .location
                    .split_once('/')
                    .ok_or(Fault::Invalid)?;
                if optional(v.models.child(group)?.child(leaf))?.is_some() {
                    return Err(Fault::Changed);
                }
                let d = v.trash.child(&item.leaf)?;
                let c = disk::inspect(&v, &local, &d)?;
                maintenance(&v, &d, &c).map_err(|_| Fault::Changed)?;
                if bound(digest(&item)?)? != p.baseline
                    || c.observation != item.observation
                    || !c.intact()
                    || item.vault != v.id.to_string()
                    || c.pin.model.to_string() != item.original.id
                {
                    return Err(Fault::Changed);
                }
                let (group, leaf) = item
                    .original
                    .location
                    .split_once('/')
                    .ok_or(Fault::Invalid)?;
                let parent = v.models.child(group)?;
                parent.require_vault_write()?;
                v.trash.require_vault_write()?;
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                tx.verify()?;
                prepare_move(&persist, &mut catalogue, &item, id, &d, true)?;
                tx.record(id, rlq_vault::fsx::Phase::Intent, "undo")?;
                maintenance(&v, &d, &c).map_err(|_| Fault::Changed)?;
                tx.verify()?;
                v.trash.promote(&item.leaf, d.identity(), &parent, leaf)?;
                emit("promoted", None, total);
                catalogue.pending.remove(&item.vault);
                catalogue.trash.remove(idx);
                tx.record(id, rlq_vault::fsx::Phase::Completed, "undo")?;
                (v.id, Some(item.original.id))
            }

            Input::AddKit => {
                let (v, baseline) = self.kit_destination()?;
                if p.kit.is_none()
                    || p.baseline != bound(baseline)?
                    || p.vault_id != Some(v.id.to_string())
                    || (p.device, p.directory)
                        != (v.root.identity().device, v.root.identity().inode)
                {
                    return Err(Fault::Changed);
                }
                self.install_kit(&v, p, host, &|| named(&self.vault, &v))?;
                (v.id, None)
            }
            Input::Create { name } => {
                let (parent, leaf) = parent(&self.vault)?;
                if (parent.identity().device, parent.identity().inode) != (p.device, p.directory) {
                    return Err(Fault::Changed);
                }
                parent
                    .require_restore_location(leaf)
                    .map_err(|_| Fault::Changed)?;
                let identity = local.identity_key(true)?;
                if p.baseline != bound(String::new())?
                    && p.baseline != bound(identity.public_key())?
                {
                    return Err(Fault::Changed);
                }
                let text = crate::english(crate::Message::Start).ok_or(Fault::Invalid)?;
                let v = Vault::create(&parent, leaf, name, &identity, text.as_bytes())?;
                self.install_kit(&v, p, host, &|| named(&self.vault, &v))?;
                (v.id, None)
            }
            Input::Check { model } => {
                emit("checking", None, 0);
                let (v, dir, m, c) = self.scan(model)?;
                if p.baseline != bound(format!("{}-{}", c.pin.record, c.observation))? {
                    return Err(Fault::Changed);
                }
                if !c.intact() {
                    emit("repairing", None, 0);
                }
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                let verify = || maintenance(&v, &dir, &c);
                verify().map_err(|_| Fault::Changed)?;
                let tx = v.guarded_writer(host, &verify)?;
                let result = disk::repair_locked(&tx, &local, &dir, &c, id);
                verify_profile()?;
                result?;
                (v.id, Some(m.id))
            }
        };
        if !matches!(
            effective,
            Input::DefaultVault { .. }
                | Input::ChatHistory { .. }
                | Input::GatewayIdle { .. }
                | Input::GatewayPort { .. }
        ) {
            if !matches!(
                input,
                Input::AddKit
                    | Input::Adopt { .. }
                    | Input::InstallClient { .. }
                    | Input::ImportOllama { .. }
                    | Input::CacheEngine { .. }
                    | Input::FetchEngine { .. }
                    | Input::ExportEngineRecovery { .. }
                    | Input::RemoveKit { .. }
                    | Input::RemoveEngine { .. }
                    | Input::DiscardRepair { .. }
                    | Input::FinishDeletion { .. }
                    | Input::ExportTails { .. }
                    | Input::SaveComparison { .. }
                    | Input::Organize { .. }
                    | Input::UpdateWish { .. }
                    | Input::Forget { .. }
                    | Input::TrashVault { .. }
                    | Input::RestoreVault { .. }
                    | Input::PurgeVault { .. }
                    | Input::ProbeNvidia { .. }
                    | Input::RememberFit
                    | Input::ClearFit
                    | Input::SourceAlerts { .. }
            ) {
                self.remember(&mut catalogue)?;
            }
            catalogue
                .history
                .push((id.to_string(), input.id().into(), vault_id.to_string()));
        }
        verify_profile()?;
        if matches!(input, Input::RememberFit | Input::ClearFit) {
            let now = Timestamp::now().as_second();
            if now < p.created_at || now >= p.expires_at {
                return Err(Fault::Expired);
            }
        }
        match input {
            Input::SourceAlerts { .. } if self.desktop_alerts.is_some() => {
                self.desktop_alerts
                    .as_ref()
                    .ok_or(Fault::Restricted)?
                    .save(self, &_lock, p, &catalogue)?;
            }
            #[cfg(feature = "https")]
            Input::Sources { .. } => source_watch
                .as_mut()
                .ok_or(Fault::Changed)?
                .save(&catalogue)?,
            _ => persist(&catalogue)?,
        }
        emit("finished", None, total);
        Ok(Output {
            source_bytes: rescue.as_ref().map(|r| r.source_bytes),
            donor_bytes: rescue.as_ref().map(|r| r.donor_bytes),
            reconstructed_blocks: rescue.as_ref().map(|r| r.reconstructed),
            identity_sha256,
            ollama_tag: matches!(input, Input::ImportOllama { .. })
                .then(|| format!("reliquary/{id}")),
            model_ids,
            devices,
            fit,
            newly_fitting,
            fitting_models,
            observations,
            reused_bytes,
            operation_id: p.plan_id.clone(),
            vault_id: vault_id.to_string(),
            model_id,
        })
    }
}

fn digest(data: &impl serde::Serialize) -> Result<String> {
    Ok(records::digest(
        &serde_json::to_vec(data).map_err(|_| Fault::Invalid)?,
    ))
}
#[cfg(test)]
fn persist_catalogue(local: &Directory, c: &Catalogue) -> Result<()> {
    let writer = local.lock(local.local_id(false)?)?;
    CatalogueWriter::capture(local, &writer, &|| Ok(()))?.save(c)
}
fn read_catalogue(local: &Directory) -> Result<Catalogue> {
    let Some(file) = optional(local.read("drives.json"))? else {
        return Ok(Catalogue::default());
    };
    let mut bytes = vec![];
    file.take((16 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Fault::Storage)?;
    let mut c = serde_json::from_value(records::parse(&bytes).map_err(|_| Fault::Damage)?)
        .map_err(|_| Fault::Damage)?;
    preferences::reconcile(&mut c, local)?;
    Ok(c)
}
impl Context {
    // Never repeat a rename during reconciliation. Project only the outcome
    // proven by the two names, private receipt, physical identity and seal.
    pub fn catalogue(&self) -> Result<Catalogue> {
        let mut c = self.raw_catalogue()?;
        if c.pending.is_empty() && c.retiring.is_empty() {
            return Ok(c);
        }
        let Some(local) = self.local(false)? else {
            return Err(Fault::Missing);
        };
        let Some(root) = optional(Directory::absolute(&self.vault))? else {
            return Ok(c);
        };
        let v = Vault::open(root)?;
        let key = v.id.to_string();
        if c.retiring.contains_key(&key) {
            disposal::reconcile(&mut c, &v, &local, &self.vault)?;
        }
        let Some(p) = c.pending.remove(&key) else {
            return Ok(c);
        };
        let item = p.item;
        let op = records::id(&p.operation).map_err(|_| Fault::Damage)?;
        let known = c.drives.get_mut(&key).ok_or(Fault::Damage)?;
        if known.descriptor.as_deref() != Some(v.descriptor_digest())
            || known.path != self.vault.to_str().ok_or(Fault::Invalid)?
            || item.vault != key
        {
            return Err(Fault::Changed);
        }
        local.read(&format!("{op}.receipt"))?;
        let (group, leaf) = item
            .original
            .location
            .split_once('/')
            .ok_or(Fault::Invalid)?;
        let live = optional(v.models.child(group)?.child(leaf))?;
        let trash = optional(v.trash.child(&item.leaf))?;
        let matches =
            |d: &Directory| d.identity().device == p.device && d.identity().inode == p.inode;
        let (dir, restored) = match (live, trash) {
            (Some(dir), None) if matches(&dir) => (dir, true),
            (_, Some(dir)) if matches(&dir) => (dir, false),
            _ => return Err(Fault::Changed),
        };
        let scan = disk::inspect(&v, &local, &dir)?;
        if !scan.intact()
            || scan.observation != item.observation
            || scan.pin.model.to_string() != item.original.id
            || info(&dir, &v, Some(&local), item.original.location.clone())? != item.original
        {
            return Err(Fault::Damage);
        }
        // A targeted restore may select an older entry or one created by
        // undoing an import. Match the exact pending entry on either side
        // of the rename, never the currently newest undo candidate.
        let selected = if p.undo {
            let mut candidates = c.trash.iter().enumerate().filter(|(_, t)| {
                t.vault == key && (t.leaf == item.leaf || t.original.id == item.original.id)
            });
            let (idx, entry) = candidates.next().ok_or(Fault::Changed)?;
            if candidates.next().is_some() || digest(entry)? != digest(&item)? {
                return Err(Fault::Changed);
            }
            Some(idx)
        } else {
            None
        };
        let undo_add = item.from_add;
        if p.undo == restored {
            if let Some(idx) = selected {
                c.trash.remove(idx);
                known.models.push(item.original);
            } else {
                known.models.retain(|m| m.id != item.original.id);
                c.inverse.remove(&key);
                c.trash.push(item);
            }
            c.history.push((
                op.to_string(),
                if restored || undo_add {
                    "undo"
                } else {
                    "remove"
                }
                .into(),
                key,
            ));
        }
        v.unchanged()?;
        Ok(c)
    }
    fn offline_desktop(&self) -> bool {
        self.caller == "desktop" && self.offline && self.kit.is_none()
    }
    fn can_finish_deletion(&self) -> bool {
        self.caller == "cli" || self.offline_desktop()
    }
    fn raw_catalogue(&self) -> Result<Catalogue> {
        match self.local(false)? {
            Some(local) => read_catalogue(&local),
            None => Ok(Catalogue::default()),
        }
    }
    fn remember(&self, c: &mut Catalogue) -> Result<()> {
        let v = self.open()?;
        let path = self.vault.to_str().ok_or(Fault::Invalid)?.to_owned();
        if let Some(old) = c.drives.get(&v.id.to_string())
            && (old.key != v.public_key || old.path != path)
        {
            return Err(Fault::Changed);
        }
        c.drives.insert(
            v.id.to_string(),
            Remembered {
                label: v.label.clone(),
                descriptor: Some(v.descriptor_digest().into()),
                path,
                seen: Timestamp::now().as_second(),
                key: v.public_key,
                device: v.root.identity().device,
                independent: None,
                models: self.list()?,
            },
        );
        Ok(())
    }
    fn other(&self, path: &str) -> Result<Self> {
        let other = Self::new(self.home.clone(), path.into(), self.offline)?;
        separate(&self.vault, &other.vault)?;
        Ok(other)
    }
    fn tail_discard(&self, model: &str) -> Result<(Vault, Directory, Check, disk::Tails)> {
        if (self.caller != "cli" && !self.offline_desktop()) || records::id(model).is_err() {
            return Err(Fault::Invalid);
        }
        let (v, d, m, c) = self.scan(model)?;
        if c.replicas.contains(&rlq_vault::inspect::Replica::Altered) {
            return Err(Fault::Altered);
        }
        if !m.confirmed || !c.report.identity_confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if c.report.long_files == 0 {
            return Err(Fault::Invalid);
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let tails = disk::Tails::review(&v, &d, &local, &c)?;
        tails
            .validate_discard(&v, &d, &local, &c)
            .map_err(evidence_error)?;
        Ok((v, d, c, tails))
    }
    fn tail_export(
        &self,
        model: &str,
        to: &str,
    ) -> Result<(Vault, Directory, Model, Check, Directory, disk::Tails)> {
        if self.caller != "cli" && !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let path = host_path(to.into())?;
        if self.offline_desktop() {
            let id = records::id(model).map_err(|_| Fault::Invalid)?;
            if path.file_name() != Some(std::ffi::OsStr::new(&format!("extra-{id}"))) {
                return Err(Fault::Invalid);
            }
        }
        separate(&path, &self.vault)?;
        separate(&path, &self.home)?;
        let (dest, leaf) = parent(&path)?;
        dest.require_local_write()?;
        if optional(dest.child(leaf))?.is_some() {
            return Err(Fault::Changed);
        }
        let (v, d, m, c) = self.scan(model)?;
        if c.replicas.contains(&rlq_vault::inspect::Replica::Altered) {
            return Err(Fault::Altered);
        }
        if !m.confirmed || !c.report.identity_confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if c.report.long_files == 0 {
            return Err(Fault::Invalid);
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let tails = disk::Tails::review(&v, &d, &local, &c)?;
        Ok((v, d, m, c, dest, tails))
    }
    fn backup(&self, model: &str, to: &str, from: &[String]) -> Result<Backup> {
        self.backup_from(self.scan(model)?, to, from)
    }
    // Use the exact location in the validated selection. Avoid re-enumerating
    // every other signed record for each model in the batch.
    fn batch_backup(&self, model: &Model, to: &str) -> Result<Backup> {
        let src = self.open()?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let (group, leaf) = model.location.split_once('/').ok_or(Fault::Invalid)?;
        let dir = src.models.child(group)?.child(leaf)?;
        let observed = info(&dir, &src, Some(&local), model.location.clone())?;
        if &observed != model {
            return Err(Fault::Changed);
        }
        let check = disk::inspect(&src, &local, &dir)?;
        if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        self.backup_from((src, dir, observed, check), to, &[])
    }
    fn backup_from(
        &self,
        (src, dir, m, check): (Vault, Directory, Model, Check),
        to: &str,
        from: &[String],
    ) -> Result<Backup> {
        if check
            .replicas
            .contains(&rlq_vault::inspect::Replica::Altered)
        {
            return Err(Fault::Altered);
        }
        let dst = self.other(to)?.open()?;
        if !m.confirmed || src.id == dst.id || src.public_key != dst.public_key || from.len() > 32 {
            return Err(Fault::Invalid);
        }
        let mut donors = vec![];
        let mut ids = std::collections::BTreeSet::from([src.id, dst.id]);
        let mut baseline = vec![
            src.id.to_string(),
            src.descriptor_digest().into(),
            dst.descriptor_digest().into(),
            src.root.identity().device.to_string(),
            src.root.identity().inode.to_string(),
            dir.identity().inode.to_string(),
            check.observation.clone(),
            check.pin.record.clone(),
            dst.public_key.clone(),
        ];
        for path in from {
            let cx = self.other(path)?;
            let mut candidates = cx
                .list()?
                .into_iter()
                .filter(|x| x.content_id == m.content_id && x.confirmed);
            let id = candidates.next().ok_or(Fault::Missing)?.id;
            if candidates.next().is_some() {
                return Err(Fault::Invalid);
            }
            let (v, d, model) = cx.resolve(&id)?;
            if !ids.insert(v.id) {
                return Err(Fault::Invalid);
            }
            baseline.extend([
                v.id.to_string(),
                model.id,
                v.public_key.clone(),
                d.identity().inode.to_string(),
            ]);
            donors.push((v, d));
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let location = m.location.split_once('/').ok_or(Fault::Invalid)?;
        let existing = disk::replica_status(&dst, &local, &check, &src.public_key, location)
            .map_err(|e| {
                if e.0 == ErrorKind::InvalidData {
                    Fault::Damage
                } else {
                    e.into()
                }
            })?;
        if let Some((c, missing)) = &existing {
            baseline.extend([
                c.observation.clone(),
                c.pin.record.clone(),
                missing.to_string(),
            ]);
        }
        let history = if existing.is_none() {
            disk::GenerationCopy::review(&src, &dst, &local, &check.pin)?
        } else {
            None
        };
        let donor_binding = if existing.is_none() {
            let (binding, deficit) = disk::preflight_replica(
                (&src, &dir),
                &local,
                &check,
                &donors.iter().map(|(v, d)| (v, d)).collect::<Vec<_>>(),
            )
            .map_err(evidence_error)?;
            if !deficit.is_empty() {
                return Err(Fault::RepairDeficit(deficit));
            }
            if !donors.is_empty() {
                baseline.push(binding.clone());
            }
            Some(binding)
        } else {
            None
        };
        let budget = if existing.is_none() {
            let budget = disk::replica_budget(
                (&src, &dir),
                &dst,
                &local,
                &check,
                &donors.iter().map(|(v, d)| (v, d)).collect::<Vec<_>>(),
                location,
                history.as_ref().map_or(0, |h| h.summary().1),
            )?;
            baseline.push(digest(&budget)?);
            Some(budget)
        } else {
            None
        };
        Ok(Backup {
            budget,
            donor_binding,
            history,
            existing,
            src,
            dir,
            m,
            check,
            dst,
            donors,
            baseline: digest(&baseline)?,
        })
    }
}
struct Backup {
    budget: Option<disk::ArchiveBudget>,
    donor_binding: Option<String>,
    history: Option<disk::GenerationCopy>,
    existing: Option<(Check, bool)>,
    src: Vault,
    dir: Directory,
    m: Model,
    check: Check,
    dst: Vault,
    donors: Vec<(Vault, Directory)>,
    baseline: String,
}

fn fresh_copy_peak(bytes: u64) -> Result<u64> {
    bytes
        .checked_mul(2)
        .and_then(|v| v.checked_add(64 << 20))
        .ok_or(Fault::Invalid)
}

impl Backup {
    fn summary(&self, shared_backing_detected: bool) -> Result<BackupItem> {
        let b = self;
        let mut copy_bytes = 0;
        let generation_copy = b.history.as_ref().map(|history| {
            let (count, bytes, sha256) = history.summary();
            GenerationTransfer {
                count,
                bytes,
                sha256,
            }
        });
        let (mode, peak, damaged_blocks, damaged_recovery) = match &b.existing {
            None => {
                let (record, _) = disk::metadata(&b.src, &b.dir)?;
                if record.pin() != &b.check.pin {
                    return Err(Fault::Changed);
                }
                if b.dst.staging.fat_file_limit()? {
                    file_limits::manifest(true, record.manifest())?;
                }
                let budget = b.budget.as_ref().ok_or(Fault::Changed)?;
                copy_bytes = budget.copy_bytes;
                let peak = budget.peak_bytes;
                (CopyMode::Create, peak, 0, 0)
            }
            Some((c, missing)) => {
                let mode = if *missing {
                    CopyMode::Reconcile
                } else if c.intact() {
                    CopyMode::Verified
                } else {
                    CopyMode::Repair
                };
                let (group, leaf) = b.m.location.split_once('/').ok_or(Fault::Invalid)?;
                let d = b.dst.models.child(group)?.child(leaf)?;
                (
                    mode,
                    repair_cost(&b.dst, &d, c)?,
                    c.report.damaged_blocks,
                    c.report.damaged_recovery,
                )
            }
        };
        file_limits::writer(&b.dst)?;
        let backup = BackupPlan {
            generation_copy,
            mode,
            shared_backing_detected,
            same_volume: b.src.root.identity().device == b.dst.root.identity().device,
            source_vault: b.src.id.to_string(),
            content_id: b.m.content_id.clone(),
            damaged_blocks,
            damaged_recovery,
        };

        Ok(BackupItem {
            model: b.m.clone(),
            backup,
            baseline: b.baseline.clone(),
            copy_bytes,
            peak_bytes: peak,
        })
    }
    fn execute(
        &self,
        local: &Directory,
        tx: &rlq_vault::layout::Transaction<'_>,
        transfer: disk::Transfer<'_>,
    ) -> Result<Option<rlq_vault::inspect::Rescue>> {
        let b = self;
        let location = b.m.location.split_once('/').ok_or(Fault::Invalid)?;
        if let Some(existing) = &b.existing {
            disk::refresh_replica(tx, local, (&b.check, &b.src.public_key), location, existing)?;
        } else {
            return Ok(Some(disk::replicate_tracked(
                (&b.src, &b.dir),
                &b.donors.iter().map(|(v, d)| (v, d)).collect::<Vec<_>>(),
                tx,
                local,
                (
                    &b.check,
                    b.history.as_ref(),
                    b.donor_binding.as_deref(),
                    b.budget.as_ref(),
                ),
                location,
                transfer,
            )?));
        }

        Ok(None)
    }
}
fn tail_files(tails: &disk::Tails) -> Vec<Selection> {
    tails
        .items()
        .iter()
        .map(|t| Selection {
            path: t.path.clone(),
            size: t.size,
            sha256: t.sha256.clone(),
        })
        .collect()
}

fn repair_files(review: &disk::RetainedRepair) -> Vec<Selection> {
    review
        .files()
        .iter()
        .map(|(path, (size, sha256))| Selection {
            path: path.clone(),
            size: *size,
            sha256: sha256.clone(),
        })
        .collect()
}

fn evidence_files(review: &disk::EvidenceExport<'_>) -> Vec<Selection> {
    review
        .files()
        .map(|(path, size, sha256)| Selection {
            path: path.into(),
            size,
            sha256: sha256.into(),
        })
        .collect()
}
fn selections(inv: &disk::Inventory) -> Vec<Selection> {
    inv.files
        .iter()
        .map(|(path, (stamp, hash))| Selection {
            path: path.clone(),
            size: stamp.len,
            sha256: records::hex_digest(*hash),
        })
        .collect()
}
impl Context {
    fn import(
        &self,
        source: &str,
        kind: &str,
        item: Option<&str>,
    ) -> Result<(Directory, disk::Inventory, String)> {
        let path = host_path(source.into())?;
        for protected in [&self.home, &self.vault] {
            separate(&path, protected)?;
        }
        let dir = Directory::absolute(&path)?;
        if let Some(expected) = &self.desktop_candidate
            && (!self.offline_desktop()
                || *expected != candidate_binding(kind, source, item, &dir)?)
        {
            return Err(Fault::Changed);
        }
        let inv = rlq_source::import::inventory(&dir, kind, item)?;
        let obj = dir.identity();
        let baseline = digest(&(obj.device, obj.inode, &inv))?;
        Ok((dir, inv, baseline))
    }
    pub fn discover(&self, source: &str, kind: &str, item: Option<&str>) -> Result<Vec<Selection>> {
        Ok(selections(&self.import(source, kind, item)?.1))
    }
}

fn physical(s: &str) -> Result<Directory> {
    Ok(Directory::absolute(&host_path(s.into())?)?)
}
fn evidence_location(v: &Vault, dest: &Directory) -> Result<EvidenceStorage> {
    Ok(if dest.identity().device == v.root.identity().device {
        EvidenceStorage::SameVolume
    } else if shared_backing(&v.root, dest)? {
        EvidenceStorage::SharedBacking
    } else {
        EvidenceStorage::Unconfirmed
    })
}
fn recovery_proof(root: &Directory, expected: Option<&str>) -> Result<disk::Proof> {
    if let Some(hash) = expected {
        validate_identity_digest(hash)?;
    }
    let proof = disk::Proof::read(root).map_err(evidence_error)?;
    if expected.is_some_and(|hash| hash != proof.identity_sha256) {
        return Err(Fault::Damage);
    }
    Ok(proof)
}

pub struct Emergency {
    allocation_unit: u64,
    proof: disk::Proof,
    root: Directory,
    source: Directory,
    donors: Vec<(Directory, Check)>,
    check: Check,
    destination: Directory,
    plan: Plan,
}
impl Emergency {
    fn paths(&self) -> Result<disk::RestorePaths<'_>> {
        let Input::Restore {
            model,
            evidence,
            from,
            to,
            ..
        } = &self.plan.input
        else {
            return Err(Fault::Invalid);
        };
        Ok(disk::RestorePaths {
            allocation_unit: self.allocation_unit,
            model,
            evidence,
            from,
            to: Path::new(to),
        })
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn preview(input: Input) -> Result<Self> {
        Self::build(input, Uuid::now_v7(), Timestamp::now().as_second(), None)
    }
    fn build(input: Input, id: Uuid, time: i64, desktop_home: Option<&Path>) -> Result<Self> {
        let Input::Restore {
            model,
            to,
            evidence,
            identity_sha256,
            from,
        } = &input
        else {
            return Err(Fault::Invalid);
        };
        if from.len() > 32 {
            return Err(Fault::Invalid);
        }
        let out = host_path(to.into())?;
        if let Some(home) = desktop_home {
            validate_identity_digest(identity_sha256.as_deref().ok_or(Fault::Invalid)?)?;
            for path in [model, evidence].into_iter().chain(from) {
                host_path(path.into())?;
            }
            DesktopEmergency::destination(home, &out)?;
        }
        let (destination, leaf) = parent(&out)?;
        destination
            .require_restore_location(leaf)
            .map_err(|_| Fault::Invalid)?;
        if destination.fat_file_limit()? {
            return Err(Fault::FatWrite);
        }
        destination.require_local_write()?;
        if optional(destination.child(leaf))?.is_some() {
            return Err(Fault::Changed);
        }
        for path in [model, evidence].into_iter().chain(from) {
            separate(Path::new(path), &out)?;
        }
        separate(Path::new(model), Path::new(evidence))?;
        let source = physical(model)?;
        let root = physical(evidence)?;
        let proof = recovery_proof(&root, identity_sha256.as_deref())?;
        let check = proof.scan(&source)?;
        if check
            .replicas
            .contains(&rlq_vault::inspect::Replica::Altered)
        {
            return Err(Fault::Altered);
        }
        let mut donors = vec![];
        let location = |dir: &Directory| (dir.identity().device, dir.identity().inode);
        let mut observations = vec![
            digest(&(location(&root), location(&source), &proof.identity_sha256))?,
            check.observation.clone(),
            proof.pin.record.clone(),
            proof.pin.fingerprint.clone(),
        ];
        for path in from {
            let dir = physical(path)?;
            let c = proof.scan(&dir)?;
            if c.replicas.contains(&rlq_vault::inspect::Replica::Altered) {
                return Err(Fault::Altered);
            }
            if c.replicas != [rlq_vault::inspect::Replica::Valid; 4]
                || dir.identity() == source.identity()
                || donors
                    .iter()
                    .any(|(other, _): &(Directory, Check)| other.identity() == dir.identity())
            {
                return Err(Fault::Invalid);
            }
            observations.push(digest(&(location(&dir), &c.observation))?);
            donors.push((dir, c));
        }
        let deficit = proof
            .preflight_restore(&root, &source, &check, &donors)
            .map_err(evidence_error)?;
        if !deficit.is_empty() {
            return Err(Fault::RepairDeficit(deficit));
        }
        let mut raw = vec![];
        root.read("model.json")?
            .take((16 << 20) + 1)
            .read_to_end(&mut raw)
            .map_err(|_| Fault::Storage)?;
        if records::digest(&raw) != proof.pin.record {
            return Err(Fault::Changed);
        }
        let manifest = Manifest::read(&raw).map_err(|_| Fault::Damage)?;
        let copy_bytes = manifest
            .data
            .get("total_bytes")
            .and_then(|v| v.as_u64())
            .ok_or(Fault::Damage)?;
        let files = manifest
            .data
            .get("files")
            .and_then(|f| f.as_array())
            .ok_or(Fault::Damage)?
            .iter()
            .map(|f| {
                Ok(Selection {
                    path: f
                        .get("path")
                        .and_then(|v| v.as_str())
                        .ok_or(Fault::Damage)?
                        .into(),
                    size: f
                        .get("size")
                        .and_then(|v| v.as_u64())
                        .ok_or(Fault::Damage)?,
                    sha256: f
                        .get("sha256")
                        .and_then(|v| v.as_str())
                        .ok_or(Fault::Damage)?
                        .into(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let (unit, free) = destination.available()?;
        observations.push(
            proof
                .observation(&root)
                .map_err(|e| kit_error(e, Fault::Changed))?,
        );
        observations.push(digest(&("restore-intent-v1", unit))?);
        let peak = proof.restore_space((unit, free))?.peak_bytes();
        let mut plan = Plan {
            kit: None,
            inverse: None,
            deletions: vec![],
            version: 1,
            plan_id: id.to_string(),
            created_at: time,
            expires_at: time.checked_add(1800).ok_or(Fault::Invalid)?,
            caller: if desktop_home.is_some() {
                "desktop"
            } else {
                "rlq-recover"
            }
            .into(),
            private_context: proof.pin.fingerprint.clone(),
            destination: to.clone(),
            input,
            vault_id: Some(proof.pin.vault.to_string()),
            device: destination.identity().device,
            directory: destination.identity().inode,
            baseline: digest(&observations)?,
            effect: Effect::Costly,
            offline: true,
            network: false,
            execution: false,
            disclosure: false,
            trust_change: false,
            permanent: false,
            download_bytes: 0,
            engine_damage: vec![],
            dependent_kits: vec![],
            pack_items: vec![],
            remote: None,
            removal: None,
            backup: None,
            kit_removal: None,
            adoption: None,
            vault_contents: Default::default(),
            removal_history: vec![],
            evidence_storage: None,
            batch: vec![],
            web_retry_bytes: None,
            copy_bytes,
            peak_bytes: peak,
            free_bytes: free,
            files,
            plan_hash: String::new(),
        };
        plan.plan_hash = plan.digest()?;
        let job = Self {
            allocation_unit: unit,
            proof,
            root,
            source,
            donors,
            check,
            destination,
            plan,
        };
        job.paths()?
            .verify(&job.destination, &job.source, &job.root, &job.donors)
            .map_err(|_| Fault::Changed)?;
        Ok(job)
    }
    pub fn apply(input: Input, p: &Plan, approval: Approval) -> Result<serde_json::Value> {
        if p.caller != "rlq-recover"
            || input != p.input
            || p.digest()? != p.plan_hash
            || !approval.matches(p)
        {
            return Err(Fault::Changed);
        }
        Self::execute(input, p, None)
    }
    fn execute(input: Input, p: &Plan, desktop_home: Option<&Path>) -> Result<serde_json::Value> {
        let id = records::id(&p.plan_id).map_err(|_| Fault::Invalid)?;
        let Input::Restore { to, .. } = &input else {
            return Err(Fault::Invalid);
        };
        let output = host_path(to.into())?;
        let (held, leaf) = parent(&output)?;
        held.require_restore_location(leaf)
            .map_err(|_| Fault::Changed)?;
        if held.identity().device != p.device || held.identity().inode != p.directory {
            return Err(Fault::Changed);
        }
        let refusal = std::cell::RefCell::new(None);
        let fresh = || {
            if refusal.borrow().is_some() {
                return false;
            }
            if desktop_home.is_some_and(|home| {
                DesktopEmergency::destination(home, Path::new(&p.destination)).is_err()
            }) {
                refusal.replace(Some(Fault::Changed));
                return false;
            }
            let now = Timestamp::now().as_second();
            if now < p.created_at || now >= p.expires_at {
                refusal.replace(Some(Fault::Expired));
                return false;
            }
            true
        };
        let guard = disk::RestoreLock::acquire(&held, id, &fresh)?.ok_or(Fault::Replay)?;
        if !fresh() {
            return Err(refusal.take().unwrap_or(Fault::Changed));
        }
        let job = Self::build(input, id, p.created_at, desktop_home)?;
        if job.plan.plan_hash != p.plan_hash {
            return Err(Fault::Changed);
        }
        if !fresh() {
            return Err(refusal.take().unwrap_or(Fault::Changed));
        }
        let result = job
            .proof
            .restore(
                &job.root,
                &job.source,
                &job.donors,
                (guard, job.paths()?),
                &job.check,
                &p.plan_hash,
            )
            .map_err(|error| refusal.take().unwrap_or_else(|| error.into()))?;
        Ok(
            serde_json::json!({"operation_id":p.plan_id,"source_bytes":result.source_bytes,"donor_bytes":result.donor_bytes,"reconstructed_blocks":result.reconstructed,"intact":true}),
        )
    }
}

fn prepare_move(
    persist: &dyn Fn(&Catalogue) -> Result<()>,
    c: &mut Catalogue,
    item: &Removed,
    id: Uuid,
    dir: &Directory,
    undo: bool,
) -> Result<()> {
    if c.pending.contains_key(&item.vault)
        || c.drives
            .get(&item.vault)
            .is_none_or(|d| d.descriptor.is_none())
    {
        return Err(Fault::Changed);
    }
    let obj = dir.identity();
    c.pending.insert(
        item.vault.clone(),
        PendingMove {
            operation: id.to_string(),
            undo,
            item: item.clone(),
            device: obj.device,
            inode: obj.inode,
        },
    );
    persist(c)
}

impl Context {
    pub fn web_input(
        &mut self,
        url: String,
        name: Option<String>,
        sha256: Option<String>,
        alternative: Option<Alternative>,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Input> {
        #[cfg(not(feature = "https"))]
        {
            let _ = (url, name, sha256, alternative, limit, between);
            Err(Fault::Offline)
        }
        #[cfg(feature = "https")]
        {
            if self.offline {
                return Err(Fault::Offline);
            }
            let file = rlq_source::hub::direct::filename(&url).map_err(crate::remote::fault)?;
            let name = name.unwrap_or_else(|| rlq_vault::paths::slug(&file));
            let source_digest = records::digest(url.as_bytes());
            self.web = Some(url);
            Ok(Input::Web {
                between,
                limit,
                name,
                file,
                source_digest,
                alternative,
                sha256,
            })
        }
    }
    #[cfg(feature = "https")]
    fn alternative_hub(&self) -> rlq_source::Result<rlq_source::hub::Hub> {
        if self.desktop_alternative.is_some() {
            rlq_source::hub::Hub::scoped(self.offline)
        } else {
            rlq_source::hub::Hub::new(self.offline)
        }
    }
    #[cfg(feature = "https")]
    fn probe<'a>(
        &self,
        input: &Input,
        permitted: &'a dyn Fn() -> bool,
    ) -> Result<rlq_source::hub::direct::FileSource<'a>> {
        let Input::Web {
            between,
            limit,
            name,
            file,
            source_digest,
            alternative,
            sha256,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        let url = self.web.as_ref().ok_or(Fault::Invalid)?;
        if records::digest(url.as_bytes()) != *source_digest
            || rlq_vault::paths::slug(name) != *name
            || rlq_source::hub::direct::filename(url).map_err(crate::remote::fault)? != *file
        {
            return Err(Fault::Changed);
        }
        rlq_source::web::Direct::new(file, 1, 1, sha256.clone()).map_err(crate::remote::fault)?;
        if between.is_some() && sha256.is_none() {
            return Err(Fault::Invalid);
        }
        let expected = if let Some(original) = alternative {
            let hash = sha256.as_deref().ok_or(Fault::Invalid)?;
            if original.path.rsplit('/').next() != Some(file.as_str()) {
                return Err(Fault::Invalid);
            }
            let mut hub = self.alternative_hub().map_err(crate::remote::fault)?;
            if let Some(selection) = &self.desktop_alternative {
                selection.verify(self, input)?;
                // Validate the entire transfer policy before disclosing the
                // original object to the Hub, even for a metadata-only HEAD.
                hub.set_schedule(limit.as_deref(), between.as_deref())
                    .map_err(crate::remote::fault)?;
            }
            Some(
                hub.missing_object_guarded(
                    &original.repo,
                    &original.revision,
                    &original.path,
                    hash,
                    permitted,
                )
                .map_err(crate::remote::fault)?,
            )
        } else {
            None
        };
        if let Some(selection) = &self.desktop_alternative {
            selection.verify(self, input)?;
        }
        let web = rlq_source::hub::direct::FileSource::scheduled_guarded(
            url,
            self.offline,
            limit.as_deref(),
            between.as_deref(),
            permitted,
        )
        .map_err(crate::remote::fault)?;
        if expected.is_some_and(|size| size != web.size()) {
            return Err(Fault::Changed);
        }
        Ok(web)
    }
    pub fn search(&self, term: &str) -> Result<Search> {
        crate::search_public(term, self.offline)
    }
}

fn repair_cost(v: &Vault, dir: &Directory, c: &Check) -> Result<u64> {
    crate::check_repair_inputs(c)?;
    let (reference, _) = disk::metadata(v, dir)?;
    let manifest = reference.manifest();
    if !c.intact() && v.staging.fat_file_limit()? {
        file_limits::manifest(true, manifest)?;
        file_limits::files(
            true,
            [c.report
                .damaged_blocks
                .checked_mul(69736)
                .ok_or(Fault::Invalid)?],
        )?;
    }
    let repair = if c.report.index_valid != [true, true]
        || c.report.damaged_recovery > 0
        || c.report.recovery_length_changed
    {
        manifest
            .layout
            .payload_bytes()
            .checked_mul(2)
            .ok_or(Fault::Invalid)?
    } else {
        0
    };
    let meta = if !c.report.sums_match || c.replicas.contains(&rlq_vault::inspect::Replica::Absent)
    {
        (64 << 20) + 2048
    } else {
        0
    };
    let size = c
        .report
        .damaged_blocks
        .checked_mul(69736)
        .and_then(|n| n.checked_add(repair))
        .and_then(|n| n.checked_add(meta))
        .ok_or(Fault::Invalid)?;
    Ok(size)
}

fn health(confirmed: bool, q: &disk::Quick, now: i64) -> Health {
    if q.unresolved_fault {
        return Health::UnresolvedFault;
    }
    if !q.complete || q.unchanged == Some(false) {
        return Health::Changed;
    }
    if !confirmed || q.incomplete_scan {
        return Health::Unconfirmed;
    }
    if q.last_full.is_some() && q.unchanged != Some(true) {
        return Health::Unconfirmed;
    }
    pass_age(q.last_full, now)
}
fn pass_age(last_full: Option<i64>, now: i64) -> Health {
    let Some(t) = last_full else {
        return Health::NeverChecked;
    };
    if t <= 0 || t > now {
        return Health::Unconfirmed;
    }
    if now - t > 180 * 86400 {
        Health::Stale
    } else {
        Health::Recent
    }
}
impl Context {
    /// Read only the explicitly selected vault. Historical rows never
    /// contribute to an independent copy count, even for distinct devices.
    pub fn protection(&self, models: &[Model], catalogue: &Catalogue) -> Result<Vec<Protection>> {
        let vault = self.open()?;
        let local = self.local(false)?;
        let now = Timestamp::now().as_second();
        let id = vault.id.to_string();
        let mut groups = std::collections::BTreeMap::new();
        for m in models {
            let (name, leaf) = m.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = vault.models.child(name)?.child(leaf)?;
            let q = disk::quick(
                &vault,
                local.as_ref(),
                &dir,
                records::id(&m.id).map_err(|_| Fault::Damage)?,
            )?;
            let item = groups
                .entry(m.content_id.clone())
                .or_insert_with(|| Protection {
                    content_id: m.content_id.clone(),
                    current_vault: id.clone(),
                    current_models: vec![],
                    remembered_vaults: vec![],
                    same_volume_history: vec![],
                    copy_goal: catalogue.goals.get(&m.content_id).copied(),
                    high_priority: catalogue.high.get(&m.content_id) == Some(&true),
                    at_risk: true,
                    independent_backups_confirmed: 0,
                });
            item.current_models.push(CopyEvidence {
                incomplete_scan: q.incomplete_scan,
                model_id: m.id.clone(),
                last_full: q.last_full,
                status: health(m.confirmed, &q, now),
            });
        }
        for (key, drive) in &catalogue.drives {
            if key == &id {
                continue;
            }
            let contents = drive
                .models
                .iter()
                .map(|m| &m.content_id)
                .collect::<std::collections::BTreeSet<_>>();
            for content in contents {
                if let Some(item) = groups.get_mut(content) {
                    item.remembered_vaults.push(key.clone());
                    if drive.device == vault.root.identity().device {
                        item.same_volume_history.push(key.clone());
                    }
                }
            }
        }
        vault.unchanged()?;
        let mut result = groups.into_values().collect::<Vec<_>>();
        for item in &mut result {
            item.current_models
                .sort_by(|a, b| (&a.status, &a.model_id).cmp(&(&b.status, &b.model_id)))
        }
        result.sort_by(|a, b| {
            (
                a.current_models.first().map(|m| &m.status),
                !a.high_priority,
            )
                .cmp(&(
                    b.current_models.first().map(|m| &m.status),
                    !b.high_priority,
                ))
        });
        Ok(result)
    }
}

fn candidate_binding(
    source: &str,
    folder: &str,
    item: Option<&str>,
    dir: &Directory,
) -> Result<String> {
    let identity = dir.identity();
    digest(&(source, folder, item, identity.device, identity.inode))
}

impl LocalCandidate {
    fn checked_folder(&self) -> Result<Directory> {
        if self.verified {
            return Err(Fault::Restricted);
        }
        let dir = Directory::absolute(&host_path(self.folder.clone().into())?)
            .map_err(|_| Fault::Changed)?;
        if self.discovery
            != candidate_binding(&self.source, &self.folder, self.item.as_deref(), &dir)?
        {
            return Err(Fault::Changed);
        }
        dir.verify().map_err(|_| Fault::Changed)?;
        Ok(dir)
    }
}

/// Read-only discovery is available before the first vault is created.
pub fn discover_providers(
    home: &Path,
    vault: Option<&Path>,
    kind: Option<&str>,
    custom: Option<&str>,
) -> Result<Discovery> {
    let base = directories::BaseDirs::new().ok_or(Fault::Invalid)?;
    let mut result = Discovery {
        candidates: vec![],
        unavailable: vec![],
    };
    let providers = match kind {
        None if custom.is_none() => vec!["ollama", "hf_cache", "lmstudio"],
        Some(s @ ("ollama" | "lmstudio" | "hf_cache")) => vec![s],
        _ => return Err(Fault::Invalid),
    };
    for provider in providers {
        let path = if let Some(path) = custom {
            PathBuf::from(path)
        } else {
            match provider {
                "ollama" => std::env::var_os("OLLAMA_MODELS")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| base.home_dir().join(".ollama/models")),
                "hf_cache" => std::env::var_os("HF_HUB_CACHE")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| base.home_dir().join(".cache/huggingface/hub")),
                "lmstudio" => base.home_dir().join(".lmstudio/models"),
                _ => return Err(Fault::Invalid),
            }
        };
        let path = host_path(path)?;
        if path.parent().is_none() || path == base.home_dir() {
            return Err(Fault::Invalid);
        }
        separate(&path, home)?;
        if let Some(v) = vault {
            separate(&path, v)?;
        }
        let Some(dir) = optional(Directory::absolute(&path))? else {
            result.unavailable.push(provider.into());
            continue;
        };
        for (sub, item) in rlq_source::import::candidates(&dir, provider)? {
            let folder = if sub.is_empty() {
                path.clone()
            } else {
                path.join(&sub)
            };
            let folder = folder.to_str().ok_or(Fault::Invalid)?;
            let selected;
            let held = if sub.is_empty() {
                &dir
            } else {
                let mut names = sub.split('/');
                let mut current = dir.child(names.next().ok_or(Fault::Invalid)?)?;
                for name in names {
                    current = current.child(name)?;
                }
                selected = current;
                selected.verify()?;
                &selected
            };
            result.candidates.push(LocalCandidate {
                discovery: candidate_binding(provider, folder, item.as_deref(), held)?,
                source: provider.into(),
                folder: folder.into(),
                item,
                verified: false,
            });
        }
        dir.verify()?;
        if Directory::absolute(&path)?.identity() != dir.identity() {
            return Err(Fault::Changed);
        }
    }
    Ok(result)
}

impl Context {
    fn deletion_set(
        &self,
        v: &Vault,
        local: &Directory,
        catalogue: &Catalogue,
        input: &Input,
    ) -> Result<(Vec<Deletion>, Vec<disk::Disposal>)> {
        let mut targets = vec![];
        let mut selected = vec![];
        let mut seen = std::collections::BTreeSet::new();
        let mut add =
            |model: Model, group: Option<&str>, leaf: &str, expected: Option<&str>| -> Result<()> {
                if !model.confirmed || !seen.insert(model.id.clone()) {
                    return Err(Fault::Changed);
                }
                let target = disk::Disposal::inspect(v, local, group, leaf)?;
                if target.check.pin.model.to_string() != model.id
                    || target.check.pin.content != model.content_id
                    || expected.is_some_and(|observation| observation != target.check.observation)
                {
                    return Err(Fault::Changed);
                }
                let dir = match group {
                    Some(name) => v.models.child(name)?.child(leaf)?,
                    None => v.trash.child(leaf)?,
                };
                if info(&dir, v, Some(local), model.location.clone())? != model {
                    return Err(Fault::Changed);
                }
                let q = disk::quick(v, Some(local), &dir, target.check.pin.model)?;
                let remembered_vaults = catalogue
                    .drives
                    .iter()
                    .filter(|(key, drive)| {
                        **key != v.id.to_string()
                            && drive
                                .models
                                .iter()
                                .any(|other| other.content_id == model.content_id)
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                selected.push(Deletion {
                    status: health(model.confirmed, &q, Timestamp::now().as_second()),
                    model,
                    bytes: target.bytes,
                    observation: target.check.observation.clone(),
                    remembered_vaults,
                    last_full: q.last_full,
                });
                targets.push(target);
                Ok(())
            };
        match input {
            Input::Destroy { model } => {
                let (vault, _, m) = self.resolve(model)?;
                if vault.root.identity() != v.root.identity() {
                    return Err(Fault::Changed);
                }
                let (group, leaf) = m.location.split_once('/').ok_or(Fault::Invalid)?;
                add(m.clone(), Some(group), leaf, None)?;
            }
            Input::EmptyTrash { model } => {
                if let Some(id) = model {
                    records::id(id).map_err(|_| Fault::Invalid)?;
                }
                for item in &catalogue.trash {
                    if item.vault == v.id.to_string()
                        && model.as_ref().is_none_or(|id| *id == item.original.id)
                    {
                        add(
                            item.original.clone(),
                            None,
                            &item.leaf,
                            Some(&item.observation),
                        )?;
                    }
                }
            }
            _ => return Err(Fault::Invalid),
        }
        if selected.is_empty() {
            return Err(Fault::Missing);
        }
        Ok((selected, targets))
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;
    #[test]
    fn f13_age_and_change_supersede_prior_pass() {
        let now = 2_000_000_000;
        let mut q = disk::Quick {
            unresolved_fault: false,
            incomplete_scan: false,
            complete: true,
            unchanged: Some(true),
            last_full: Some(now - 180 * 86400),
        };
        assert_eq!(health(true, &q, now), Health::Recent);
        q.incomplete_scan = true;
        assert_eq!(health(true, &q, now), Health::Unconfirmed);
        q.incomplete_scan = false;
        assert_eq!(health(true, &q, now + 1), Health::Stale);
        q.last_full = Some(now + 1);
        assert_eq!(health(true, &q, now), Health::Unconfirmed);
        q.last_full = None;
        assert_eq!(health(true, &q, now), Health::NeverChecked);
        q.last_full = Some(now);
        q.unchanged = Some(false);
        assert_eq!(health(true, &q, now), Health::Changed);
    }
}

fn check_plan_space(peak: u64, free_bytes: u64) -> Result<()> {
    let needed_bytes = peak
        .checked_add(2u64 << 30)
        .ok_or(Fault::InsufficientSpace)?;
    if needed_bytes > free_bytes {
        return Err(Fault::SpaceShortfall {
            needed_bytes,
            free_bytes,
        });
    }
    Ok(())
}

#[test]
fn plan_space_keeps_reserve_and_does_not_disclose_capacity_in_generic_faults() {
    let free_bytes = (2u64 << 30) + 4;
    assert_eq!(check_plan_space(4, free_bytes), Ok(()));
    let fault = Fault::SpaceShortfall {
        needed_bytes: free_bytes + 1,
        free_bytes,
    };
    assert_eq!(check_plan_space(5, free_bytes), Err(fault.clone()));
    assert_eq!(fault.status(), (8, "NOT_ENOUGH_SPACE"));
    assert_eq!(serde_json::json!(fault), "INSUFFICIENT_SPACE");
    assert_eq!(
        check_plan_space(u64::MAX, u64::MAX),
        Err(Fault::InsufficientSpace)
    );
}

#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
mod vault_chat;
#[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
pub use vault_chat::vault_chat_worker;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use vault_chat::{DesktopVaultChat, desktop_vault_chat_worker};
