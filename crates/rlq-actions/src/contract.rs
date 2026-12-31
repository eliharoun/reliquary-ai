pub use rlq_vault::fsx::StorageIssue;
use rlq_vault::records;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
pub type Result<T> = std::result::Result<T, Fault>;

// Keep the serialised fault a stable string. Candidate identities belong
// only in the interactive or script response, never in generic traces.
macro_rules! faults {
    ($($name:ident),+ $(,)?) => {
        #[derive(Debug, PartialEq, Eq, Clone, Serialize, JsonSchema)]
        #[serde(into = "FaultName")]
        #[schemars(from = "FaultName")]
        pub enum Fault {
            $($name,)+
            SpaceShortfall { needed_bytes: u64, free_bytes: u64 },
            LongFiles,
            RepairDeficit(Vec<rlq_vault::inspect::WindowDeficit>),
            ModelAmbiguous(Vec<String>),
            ContextExceeded(ContextExceeded),
            WriterBusy(rlq_vault::fsx::WriterInfo),
            StorageIssue(StorageIssue),
        }
        #[derive(Serialize, JsonSchema)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        enum FaultName {
            $($name,)+
            ModelAmbiguous,
        }
        impl From<Fault> for FaultName {
            fn from(value:Fault)->Self {
                match value{
                    $(Fault::$name=>Self::$name,)+
                    Fault::SpaceShortfall { .. } => Self::InsufficientSpace,
                    Fault::LongFiles|Fault::RepairDeficit(_)=>Self::Damage,
                    Fault::ContextExceeded(_)=>Self::Invalid,
                    Fault::WriterBusy(_)=>Self::Busy,
                    Fault::StorageIssue(_)=>Self::Storage,
                    Fault::ModelAmbiguous(_)=>Self::ModelAmbiguous,
                }
            }
        }
    };
}
faults! {
    Invalid, HardwareDescription, DeviceListing, Changed, Expired, Busy, Storage, Missing, InsufficientSpace, FatLimit, FatWrite, Damage,
    Altered, UnknownIdentity, Offline, Restricted, Paused, Unsupported, Replay, Cancelled, EngineRetained, EngineConflict,
}
#[test]
fn writer_info_stays_out_of_generic_errors() {
    let busy = Fault::WriterBusy(rlq_vault::fsx::WriterInfo {
        owner: 12345678,
        started_at: jiff::Timestamp::now(),
    });
    assert_eq!(busy.status(), Fault::Busy.status());
    assert_eq!(serde_json::json!(busy), "BUSY");
    assert_eq!(format!("{busy:?}"), "WriterBusy(WriterInfo(..))");
}
#[test]
fn ambiguous_fault_keeps_ids_local() {
    assert_eq!(
        serde_json::json!(Fault::ModelAmbiguous(vec!["private".into()])),
        "MODEL_AMBIGUOUS"
    );
    assert_eq!(
        serde_json::json!(Fault::InsufficientSpace),
        "INSUFFICIENT_SPACE"
    );
}
impl Fault {
    pub fn status(&self) -> (u8, &'static str) {
        match self {
            Self::ModelAmbiguous(_) => (4, "MODEL_AMBIGUOUS"),
            Self::Invalid
            | Self::DeviceListing
            | Self::ContextExceeded(_)
            | Self::HardwareDescription => (2, "INVALID_INPUT"),
            Self::Altered | Self::EngineConflict => (6, "ALTERED"),
            Self::EngineRetained => (4, "ENGINE_RETAINED"),
            Self::Changed => (4, "PLAN_CHANGED"),
            Self::Expired => (4, "PLAN_EXPIRED"),
            Self::Busy | Self::WriterBusy(_) => (9, "VAULT_BUSY"),
            Self::Storage | Self::StorageIssue(_) => (6, "CHECK_INCOMPLETE"),
            Self::Missing => (3, "NOT_FOUND"),
            Self::SpaceShortfall { .. } | Self::InsufficientSpace | Self::FatLimit => {
                (8, "NOT_ENOUGH_SPACE")
            }
            Self::Damage | Self::LongFiles | Self::RepairDeficit(_) => (6, "DAMAGED"),
            Self::UnknownIdentity => (4, "IDENTITY_UNCONFIRMED"),
            Self::Restricted => (10, "SOURCE_RESTRICTED"),
            Self::Paused => (5, "TRANSFER_PAUSED"),
            Self::Offline => (5, "SOURCE_UNAVAILABLE"),
            Self::Unsupported | Self::FatWrite => (2, "UNSUPPORTED"),
            Self::Cancelled => (130, "CANCELLED"),
            Self::Replay => (4, "PLAN_USED"),
        }
    }
}
impl From<rlq_vault::fsx::Failure> for Fault {
    fn from(e: rlq_vault::fsx::Failure) -> Self {
        use std::io::ErrorKind::*;
        if let Some(issue) = e.storage_issue() {
            return Self::StorageIssue(issue);
        }
        match e.0 {
            WouldBlock => e.1.map_or(Self::Busy, Self::WriterBusy),
            AlreadyExists => Self::Changed,
            NotFound => Self::Missing,
            _ if e.capacity_limit() => Self::InsufficientSpace,
            InvalidInput => Self::Invalid,
            _ => Self::Storage,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub repo: String,
    pub revision: String,
    pub path: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Organize {
        revision: String,
        edit: Organization,
    },
    UpdateWish {
        repo: String,
        replacement: Option<String>,
    },
    RemoveEngine {
        version: String,
        signer: String,
        release_retention: bool,
    },
    ExportEngineRecovery {
        version: String,
        signer: String,
        to: String,
    },
    RepairEngine {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_sha256: Option<String>,
        version: String,
        signer: String,
    },
    FetchEngine {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_from: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reused_archives: Vec<String>,
        version: String,
        commit: String,
        signer: String,
        all: bool,
        target: Option<String>,
        to: String,
        annotation: Option<String>,
        missing_digests: Vec<String>,
    },
    AddConversion {
        version: String,
        target: String,
        signer: String,
    },
    AddEngine {
        version: String,
        staging: String,
        reuse_staged: bool,
        target: Option<String>,
        all: bool,
        signer: String,
        commit: String,
        missing_digests: Vec<String>,
    },
    ImportOllama {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        store_probe_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(range(min = 1, max = 4294967295u64))]
        context: Option<u64>,
        model: String,
        folder_digest: String,
        port: u16,
        version: String,
    },
    CacheEngine {
        version: String,
        target: String,
        signer: String,
        initialize: bool,
        clear: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        finish_removal: bool,
    },
    SaveChat,
    ClearHistory,
    RemoveChat {
        chat: String,
        partial: bool,
    },
    ChatHistory {
        enabled: Option<bool>,
    },
    GatewayIdle {
        #[schemars(range(min = 1, max = 1440))]
        minutes: Option<u16>,
    },
    GatewayPort {
        port: Option<u16>,
    },
    SaveComparison {
        blind: bool,
        ranking: Vec<usize>,
    },
    InstallClient {
        registration: Registration,
    },
    Family {
        alias: String,
        variant: String,
    },
    PackSave {
        pack: StarterPack,
    },
    SourceAlerts {
        targets: Option<Vec<SourceTarget>>,
    },
    ProbeNvidia {
        sha256: String,
        model: Option<String>,
        context: Option<u64>,
        device: Option<String>,
        placement: Option<String>,
    },
    RememberFit,
    ClearFit,
    DefaultVault {
        vault: Option<String>,
    },
    PackExport {
        to: String,
    },
    Wish {
        repo: String,
    },
    Sources {
        targets: Vec<SourceTarget>,
    },
    Adopt {
        initialize: bool,
        model: String,
        evidence: String,
        identity_sha256: String,
    },
    DiscardRepair {
        job: String,
    },
    DiscardTails {
        model: String,
    },
    ExportTails {
        model: String,
        to: String,
    },
    Export {
        model: String,
        to: String,
        index: bool,
    },
    Restore {
        model: String,
        to: String,
        evidence: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        identity_sha256: Option<String>,
        from: Vec<String>,
    },
    Web {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        between: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<String>,
        name: String,
        file: String,
        source_digest: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alternative: Option<Alternative>,
        sha256: Option<String>,
    },
    Hub {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        between: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        expected: Vec<PackFile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        use_hf_token: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cached_token: bool,
        repo: String,
        revision: String,
        name: String,
        include: Vec<String>,
        exclude: Vec<String>,
    },
    Add {
        name: String,
        source: String,
        kind: String,
        item: Option<String>,
    },
    Register,
    TrashVault {
        vault: String,
    },
    RestoreVault {
        vault: String,
    },
    PurgeVault {
        vault: String,
    },
    RestoreTrash {
        model: String,
    },
    Forget {
        vault: String,
    },
    CopyGoal {
        model: String,
        copies: Option<u32>,
    },
    Priority {
        model: String,
        high: bool,
    },
    Destroy {
        model: String,
    },
    FinishDeletion {
        model: String,
    },
    EmptyTrash {
        model: Option<String>,
    },
    Remove {
        model: String,
    },
    Undo,
    CopyAll {
        to: String,
    },
    Copy {
        model: String,
        to: String,
        from: Vec<String>,
    },
    AddKit,
    RemoveKit {
        id: String,
        signer: String,
    },
    Create {
        name: String,
    },
    Check {
        model: String,
    },
}
impl Input {
    #[cfg(all(unix, feature = "https"))]
    pub(crate) fn validate_alternative(&self) -> Result<()> {
        let Input::Web {
            alternative: Some(original),
            sha256: Some(hash),
            source_digest,
            name,
            file,
            ..
        } = self
        else {
            return Err(Fault::Invalid);
        };
        if !rlq_source::hub::valid_repo(&original.repo)
            || !crate::catalogue::hex(&original.revision, 40)
            || !crate::catalogue::hex(hash, 64)
            || !crate::catalogue::hex(source_digest, 64)
            || !rlq_vault::paths::valid(&original.path)
            || original.path.rsplit('/').next() != Some(file.as_str())
            || *name != rlq_vault::paths::slug(file)
        {
            return Err(Fault::Invalid);
        }
        Ok(())
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::ExportEngineRecovery { .. } => "engines.export-recovery",
            Self::RemoveEngine { .. } => "engines.remove",
            Self::RepairEngine { .. } => "engines.repair",
            Self::FetchEngine { .. } => "engines.fetch",
            Self::AddConversion { .. } => "engines.add-conversion",
            Self::AddEngine { .. } => "engines.add",
            Self::ImportOllama { .. } => "ollama.import",
            Self::CacheEngine { clear: true, .. } => "engines.clear-cache",
            Self::CacheEngine { .. } => "engines.cache",
            Self::SaveComparison { .. } => "compare.save",
            Self::InstallClient { .. } => "mcp.install",
            Self::SourceAlerts { .. } => "settings.source_alerts",
            Self::ProbeNvidia { .. } => "fit.nvidia",
            Self::RememberFit => "fit.remember",
            Self::ClearFit => "fit.clear",
            Self::Family { .. } => "save.family",
            Self::PackSave { .. } => "pack.save",
            Self::PackExport { .. } => "pack.export",
            Self::Organize { .. } => "library.edit",
            Self::UpdateWish { .. } => "library.wish",
            Self::Wish { .. } => "save.later",
            Self::Sources { .. } => "check.sources",
            Self::Adopt { .. } => "recovery.adopt",
            Self::DiscardRepair { .. } => "recovery.discard-repair",
            Self::DiscardTails { .. } => "recovery.discard-tails",
            Self::ExportTails { .. } => "recovery.export-tails",
            Self::Export { .. } => "recovery.export",
            Self::Restore { .. } => "recovery.restore",
            Self::Web { .. } | Self::Hub { .. } => "save",
            Self::Add { .. } => "add",
            Self::Register => "vault.register",
            Self::TrashVault { .. } => "vault.trash",
            Self::RestoreVault { .. } => "vault.restore",
            Self::PurgeVault { .. } => "vault.purge",
            Self::RestoreTrash { .. } => "trash.restore",
            Self::Forget { .. } => "vault.forget",
            Self::ClearHistory => "clear-history",
            Self::RemoveChat { .. } => "remove-chat",
            Self::SaveChat => "chat.save",
            Self::ChatHistory { .. } => "settings.history",
            Self::GatewayIdle { .. } => "settings.idle",
            Self::GatewayPort { .. } => "settings.port",
            Self::DefaultVault { .. } => "settings.default_vault",
            Self::Priority { .. } => "settings.priority",
            Self::CopyGoal { .. } => "settings.copies",
            Self::Destroy { .. } => "remove.now",
            Self::FinishDeletion { .. } => "trash.finish",
            Self::EmptyTrash { .. } => "trash.empty",
            Self::Remove { .. } => "remove",
            Self::Undo => "undo",
            Self::CopyAll { .. } | Self::Copy { .. } => "copy",
            Self::RemoveKit { .. } => "vault.remove-kit",
            Self::AddKit => "vault.add-kit",
            Self::Create { .. } => "vault.create",
            Self::Check { .. } => "check",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Change,
    Costly,
    Permanent,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LicenceReview {
    pub summary: String,
    pub reference: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SealReuse {
    pub model_id: String,
    pub manifest_sha256: String,
    pub observation: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemotePlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse: Option<SealReuse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    pub licence_review: LicenceReview,
    pub variant: String,
    pub recovery_bytes: u64,
    pub index_bytes: u64,
    pub protected_bytes: u64,
    pub missing: Vec<String>,
    pub source_url: String,
    pub retry_allowance_bytes: u64,
    pub revision: String,
    pub licence: Option<String>,
    pub uploader: String,
    pub selected: Vec<RemoteItem>,
    pub excluded: Vec<(String, u64, String)>,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteItem {
    pub role: String,
    pub path: String,
    pub size: u64,
    pub algorithm: String,
    pub hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackupItem {
    pub model: Model,
    pub backup: BackupPlan,
    pub baseline: String,
    pub copy_bytes: u64,
    pub peak_bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GenerationTransfer {
    pub count: usize,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackupPlan {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation_copy: Option<GenerationTransfer>,
    pub mode: CopyMode,
    pub same_volume: bool,
    /// False leaves physical independence unconfirmed.
    pub shared_backing_detected: bool,
    pub source_vault: String,
    pub content_id: String,
    pub damaged_blocks: u64,
    pub damaged_recovery: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    Create,
    Verified,
    Repair,
    Reconcile,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Protection {
    pub content_id: String,
    pub current_vault: String,
    pub current_models: Vec<CopyEvidence>,
    pub remembered_vaults: Vec<String>,
    pub same_volume_history: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_goal: Option<u32>,
    pub high_priority: bool,
    pub at_risk: bool,
    pub independent_backups_confirmed: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct CopyEvidence {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete_scan: bool,
    pub model_id: String,
    pub last_full: Option<i64>,
    pub status: Health,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    UnresolvedFault,
    Changed,
    Unconfirmed,
    NeverChecked,
    Stale,
    Recent,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Deletion {
    pub status: Health,
    pub model: Model,
    pub bytes: u64,
    pub observation: String,
    pub remembered_vaults: Vec<String>,
    pub last_full: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KitPlan {
    pub source: String,
    pub key: String,
    pub id: String,
    pub targets: Vec<String>,
    pub missing: Vec<String>,
    pub bytes: u64,
    pub present: bool,
    pub device: u64,
    pub directory: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EngineDamage {
    pub repairable: bool,
    pub deficit: u64,
    pub long_files: u64,
    pub differing_files: u64,
    pub target: String,
    pub intact: bool,
    pub damaged_blocks: u64,
    pub damaged_recovery: u64,
    pub valid_indexes: [bool; 2],
    pub sums_match: bool,
    pub lengths_changed: u64,
    pub recovery_length_changed: bool,
    pub manifest_sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KitRemovalPlan {
    pub last: bool,
    pub staged: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_removal: Option<KitRemovalPlan>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vault_contents: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adoption: Option<Adoption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removal_history: Vec<RemovalHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_storage: Option<EvidenceStorage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engine_damage: Vec<EngineDamage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependent_kits: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack_items: Vec<RemotePlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<KitPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse: Option<Inverse>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deletions: Vec<Deletion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<Protection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<BackupPlan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub batch: Vec<BackupItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_retry_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemotePlan>,
    pub version: u32,
    pub plan_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub caller: String,
    pub private_context: String,
    pub input: Input,
    pub destination: String,
    pub vault_id: Option<String>,
    pub device: u64,
    pub directory: u64,
    pub baseline: String,
    pub effect: Effect,
    pub offline: bool,
    pub network: bool,
    pub execution: bool,
    pub disclosure: bool,
    pub trust_change: bool,
    pub permanent: bool,
    pub download_bytes: u64,
    pub copy_bytes: u64,
    pub peak_bytes: u64,
    pub free_bytes: u64,
    pub files: Vec<Selection>,
    pub plan_hash: String,
}
impl RemotePlan {
    pub fn download_bytes(&self) -> u64 {
        if self.reuse.is_some() { 0 } else { self.bytes }
    }
}
impl Plan {
    #[cfg(all(unix, feature = "https"))]
    pub(crate) fn is_desktop_alternative(&self) -> bool {
        self.input.validate_alternative().is_ok()
            && self.vault_id.is_some()
            && self.caller == "desktop"
            && self.effect == Effect::Costly
            && self.network
            && !self.offline
            && !self.execution
            && !self.trust_change
            && !self.disclosure
            && !self.permanent
            && self.deletions.is_empty()
            && self.download_bytes > 0
            && self.copy_bytes == self.download_bytes
            && self.web_retry_bytes == Some(self.download_bytes)
            && self.remote.is_none()
            && self.kit.is_none()
            && self.batch.is_empty()
            && self.pack_items.is_empty()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn desktop_install_phrase(&self) -> Result<&'static str> {
        let Input::InstallClient { registration } = &self.input else {
            return Err(Fault::Restricted);
        };
        if self.caller != "desktop"
            || self.effect != Effect::Change
            || !self.offline
            || !self.trust_change
            || !self.disclosure
            || self.permanent
            || self.network
            || self.execution
            || self.download_bytes != 0
            || self.copy_bytes != 0
            || !(1..=1 << 20).contains(&self.peak_bytes)
            || self
                .vault_id
                .as_deref()
                .is_none_or(|id| records::id(id).is_err())
            || self.inverse.is_some()
            || self.remote.is_some()
            || self.adoption.is_some()
            || self.kit.is_some()
            || self.kit_removal.is_some()
            || self.removal.is_some()
            || self.backup.is_some()
            || self.evidence_storage.is_some()
            || self.web_retry_bytes.is_some()
            || !self.files.is_empty()
            || !self.deletions.is_empty()
            || !self.removal_history.is_empty()
            || !self.vault_contents.is_empty()
            || !self.engine_damage.is_empty()
            || !self.batch.is_empty()
            || !self.pack_items.is_empty()
        {
            return Err(Fault::Restricted);
        }
        let inventory = registration.inventory;
        match self.destination.as_str() {
            "CODEX_HOME/config.toml"
                if *registration == crate::Client::Codex.registration(inventory) =>
            {
                Ok(if inventory {
                    "INSTALL codex INVENTORY"
                } else {
                    "INSTALL codex"
                })
            }
            "HOME/.claude.json" | "CLAUDE_CONFIG_DIR/.claude.json"
                if *registration == crate::Client::ClaudeCode.registration(inventory) =>
            {
                Ok(if inventory {
                    "INSTALL claude-code INVENTORY"
                } else {
                    "INSTALL claude-code"
                })
            }
            _ => Err(Fault::Restricted),
        }
    }

    #[cfg(unix)]
    pub(crate) fn is_desktop_adoption(&self) -> bool {
        let Input::Adopt {
            initialize: false,
            model,
            evidence,
            identity_sha256,
        } = &self.input
        else {
            return false;
        };
        self.is_desktop_local_change(true)
            && records::id(model).is_ok()
            && self
                .vault_id
                .as_deref()
                .is_some_and(|id| records::id(id).is_ok())
            && std::path::Path::new(evidence).is_absolute()
            && crate::validate_identity_digest(identity_sha256).is_ok()
            && self.destination == "RELIQUARY_HOME"
            && self.adoption.is_some()
            && self.inverse.is_none()
            && self.removal.is_none()
            && self.backup.is_none()
            && self.evidence_storage.is_none()
            && self.vault_contents.is_empty()
            && self.engine_damage.is_empty()
            && self.removal_history.is_empty()
            && self.web_retry_bytes.is_none()
    }

    #[cfg(unix)]
    pub(crate) fn is_desktop_tails(&self) -> bool {
        let (model, export) = match &self.input {
            Input::ExportTails { model, to } => {
                let path = std::path::Path::new(to);
                if to != &self.destination
                    || !path.is_absolute()
                    || path.file_name() != Some(std::ffi::OsStr::new(&format!("extra-{model}")))
                    || self.effect != Effect::Costly
                    || self.copy_bytes == 0
                {
                    return false;
                }
                (model, true)
            }
            Input::DiscardTails { model } => {
                if self.destination != "VAULT"
                    || self.effect != Effect::Permanent
                    || self.copy_bytes != 0
                {
                    return false;
                }
                (model, false)
            }
            _ => return false,
        };
        self.caller == "desktop"
            && self.offline
            && self.vault_id.is_some()
            && records::id(model).is_ok()
            && self.disclosure == export
            && self.permanent != export
            && !self.network
            && !self.execution
            && !self.trust_change
            && self.download_bytes == 0
            && self.remote.is_none()
            && self.kit.is_none()
            && self.inverse.is_none()
            && self.deletions.is_empty()
            && !self.files.is_empty()
            && self
                .files
                .iter()
                .all(|f| f.size > 0 && crate::catalogue::hex(&f.sha256, 64))
    }

    #[cfg(unix)]
    pub(crate) fn is_desktop_preference(&self) -> bool {
        let opt_in = match self.input {
            Input::ChatHistory { enabled } => enabled == Some(true),
            Input::GatewayIdle { minutes } if valid_idle(minutes) => false,
            Input::GatewayPort { port } if port != Some(0) => false,
            _ => return false,
        };
        self.is_desktop_local_change(opt_in)
            && self.destination == "RELIQUARY_HOME/config.toml"
            && self.inverse.is_none()
    }

    #[cfg(unix)]
    pub(crate) fn is_desktop_undo(&self) -> bool {
        let opt_in = match &self.inverse {
            Some(Inverse::ChatHistory { previous, current }) => {
                if previous == current {
                    return false;
                }
                *previous == Some(true)
            }
            Some(Inverse::GatewayIdle { previous, current }) => {
                if previous == current || !valid_idle(*previous) || !valid_idle(*current) {
                    return false;
                }
                false
            }
            Some(
                Inverse::DefaultVault { .. }
                | Inverse::GatewayPort { .. }
                | Inverse::Added { .. }
                | Inverse::Priority { .. }
                | Inverse::CopyGoal { .. },
            )
            | None => false,
        };
        self.input == Input::Undo
            && self.removal.is_some() == matches!(self.inverse, Some(Inverse::Added { .. }))
            && self.is_desktop_local_change(opt_in)
    }

    #[cfg(unix)]
    fn is_desktop_local_change(&self, opt_in: bool) -> bool {
        self.is_desktop_profile_change(opt_in, false)
    }

    #[cfg(unix)]
    pub(crate) fn is_desktop_source_alerts(&self) -> bool {
        let Input::SourceAlerts { targets } = &self.input else {
            return false;
        };
        self.is_desktop_profile_change(false, targets.is_some())
            && targets
                .as_ref()
                .is_none_or(|items| (1..=128).contains(&items.len()))
            && self.destination == "RELIQUARY_HOME/drives.json"
            && self.inverse.is_none()
            && self.peak_bytes == 0
            && self
                .vault_id
                .as_deref()
                .is_some_and(|id| records::id(id).is_ok())
    }

    #[cfg(unix)]
    fn is_desktop_profile_change(&self, opt_in: bool, disclosure: bool) -> bool {
        self.caller == "desktop"
            && self.vault_id.is_some()
            && self.effect == Effect::Change
            && self.trust_change == opt_in
            && self.offline
            && !self.network
            && !self.execution
            && self.disclosure == disclosure
            && !self.permanent
            && self.deletions.is_empty()
            && self.files.is_empty()
            && self.copy_bytes == 0
            && self.download_bytes == 0
            && self.remote.is_none()
            && self.kit.is_none()
            && self.batch.is_empty()
            && self.pack_items.is_empty()
    }

    pub fn clears_deletion_hint(&self) -> bool {
        matches!(self.input, Input::FinishDeletion { .. })
            && self.destination == "RELIQUARY_HOME/drives.json"
            && self.files.is_empty()
    }
    #[cfg(all(unix, feature = "https"))]
    pub(crate) fn is_desktop_source_check(&self) -> bool {
        matches!(&self.input, Input::Sources { targets } if (1..=128).contains(&targets.len()))
            && self.caller == "desktop"
            && self.vault_id.is_some()
            && self.disclosure
            && self.network
            && !self.offline
            && !self.execution
            && !self.permanent
            && !self.trust_change
            && self.deletions.is_empty()
            && self.download_bytes == 0
            && self.copy_bytes == 0
            && self.remote.is_none()
    }
    pub(crate) fn is_engine_cache(&self) -> bool {
        let Input::CacheEngine {
            version,
            target,
            signer,
            initialize,
            clear,
            finish_removal,
        } = &self.input
        else {
            return false;
        };
        // CacheRemoval authenticates the exact remaining suffix in unlink
        // order. Only the retired directory may have no files left.
        let prefix = if *finish_removal {
            "RELIQUARY_HOME/.removing-engine-cache-"
        } else {
            "RELIQUARY_HOME/engine-cache-"
        };
        let caller =
            self.caller == "cli" || (self.caller == "desktop" && self.offline && !initialize);
        let costs = if *clear {
            !initialize
                && self.effect == Effect::Permanent
                && self.copy_bytes == 0
                && self.peak_bytes == 0
        } else {
            !finish_removal
                && self.effect == Effect::Costly
                && ((self.copy_bytes == 0 && self.peak_bytes == 0)
                    || (self.copy_bytes > 0
                        && self.peak_bytes >= self.copy_bytes
                        && self
                            .files
                            .iter()
                            .try_fold(0u64, |sum, f| sum.checked_add(f.size))
                            == Some(self.copy_bytes)))
        };
        caller
            && costs
            && *clear == self.permanent
            && self
                .destination
                .strip_prefix(prefix)
                .is_some_and(|key| crate::validate_identity_digest(key).is_ok())
            && rlq_engine::release::stable_tag(version)
            && rlq_engine::release::STANDARD
                .iter()
                .chain(rlq_engine::release::EXTRA)
                .any(|(id, _)| *id == target)
            && crate::validate_identity_digest(signer).is_ok()
            && self.vault_id.is_some()
            && !self.network
            && !self.execution
            && !self.disclosure
            && !self.trust_change
            && self.deletions.is_empty()
            && self.inverse.is_none()
            && self.kit.is_none()
            && self.download_bytes == 0
            && self.engine_damage.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.remote.is_none()
            && (*finish_removal
                || matches!(self.files.as_slice(),[a,b,_,..] if a.path == "engine.json" && b.path == "engine.json.sig"))
            && self.files.iter().all(|f| {
                crate::validate_identity_digest(&f.sha256).is_ok()
                    && (matches!(f.path.as_str(), "engine.json" | "engine.json.sig")
                        || f.path
                            .strip_prefix("payload/")
                            .is_some_and(|name| name.split('/').all(rlq_vault::paths::component)))
            })
    }

    pub fn confirmation(&self) -> Result<&str> {
        self.check_kit_dependencies()?;
        if let Input::RemoveChat { chat, partial } = &self.input {
            records::id(chat).map_err(|_| Fault::Invalid)?;
            let [file] = self.files.as_slice() else {
                return Err(Fault::Invalid);
            };
            let suffix = if *partial { "partial" } else { "json" };
            if file.path != format!("chat-{chat}.{suffix}")
                || !matches!(self.caller.as_str(), "cli" | "desktop")
                || self.destination != "RELIQUARY_HOME/chat-history"
                || self.vault_id.is_some()
                || !self.deletions.is_empty()
                || !self.offline
                || self.network
                || self.execution
                || self.disclosure
                || self.trust_change
                || !self.permanent
                || self.effect != Effect::Permanent
            {
                return Err(Fault::Invalid);
            }
            return Ok(chat);
        }
        if let Input::PurgeVault { vault } = &self.input {
            if !matches!(self.caller.as_str(), "cli" | "desktop")
                || self.vault_id.as_ref() != Some(vault)
            {
                return Err(Fault::Invalid);
            }
            records::id(vault).map_err(|_| Fault::Invalid)?;
            return Ok(vault);
        }
        if let Input::FinishDeletion { model } | Input::DiscardRepair { job: model } = &self.input {
            if !matches!(self.caller.as_str(), "cli" | "desktop") || !self.deletions.is_empty() {
                return Err(Fault::Invalid);
            }
            records::id(model).map_err(|_| Fault::Invalid)?;
            if self.caller == "desktop" && matches!(self.input, Input::FinishDeletion { .. }) {
                // A signed cleanup may leave an empty staging directory. Only
                // the explicit profile destination means it was already absent.
                let staged = self
                    .destination
                    .strip_prefix("VAULT/.reliquary/staging/delete-")
                    .and_then(|leaf| leaf.strip_suffix(&format!("-{model}")))
                    .is_some_and(|operation| records::id(operation).is_ok());
                if !self.offline
                    || self.network
                    || self.execution
                    || self.disclosure
                    || self.trust_change
                    || !self.permanent
                    || self.effect != Effect::Permanent
                    || self.vault_id.is_none()
                    || self.inverse.is_some()
                    || self.kit.is_some()
                    || self.copy_bytes != 0
                    || self.download_bytes != 0
                    || !(staged || self.clears_deletion_hint())
                {
                    return Err(Fault::Invalid);
                }
            }
            return Ok(model);
        }
        if let Input::DiscardTails { model } = &self.input {
            #[cfg(unix)]
            let desktop = self.is_desktop_tails();
            #[cfg(not(unix))]
            let desktop = false;
            if (self.caller != "cli" && !desktop)
                || !self.deletions.is_empty()
                || self.files.is_empty()
            {
                return Err(Fault::Invalid);
            }
            records::id(model).map_err(|_| Fault::Invalid)?;
            return Ok(model);
        }
        if let Input::RemoveKit { id, signer } = &self.input {
            let detail = self.kit_removal.as_ref().ok_or(Fault::Invalid)?;
            crate::validate_identity_digest(id)?;
            crate::validate_identity_digest(signer)?;
            let names = ["kit.json", "kit.sig", "kit.tar.gz"];
            let mut remaining = names.as_slice();
            for file in &self.files {
                let index = remaining
                    .iter()
                    .position(|name| *name == file.path)
                    .ok_or(Fault::Invalid)?;
                remaining = remaining.get(index + 1..).ok_or(Fault::Invalid)?;
                crate::validate_identity_digest(&file.sha256)?;
                if file.size == 0
                    || match file.path.as_str() {
                        "kit.json" => file.sha256 != *id || file.size > 4096,
                        "kit.sig" => file.size != 88,
                        "kit.tar.gz" => file.size > 16 << 30,
                        _ => true,
                    }
                {
                    return Err(Fault::Invalid);
                }
            }
            let destination_ok = if detail.staged {
                self.destination
                    .strip_prefix("VAULT/.reliquary/staging/remove-kit-")
                    .is_some_and(|op| records::id(op).is_ok())
            } else {
                self.destination == format!("VAULT/recovery/kit-{id}")
                    && self.files.len() == names.len()
            };
            if !destination_ok
                || !matches!(self.caller.as_str(), "cli" | "desktop")
                || (self.caller == "desktop" && !self.offline)
                || self
                    .vault_id
                    .as_deref()
                    .is_none_or(|v| records::id(v).is_err())
                || !self.permanent
                || self.effect != Effect::Permanent
                || self.network
                || self.execution
                || self.disclosure
                || self.trust_change
                || self.inverse.is_some()
                || self.kit.is_some()
                || self.remote.is_some()
                || self.copy_bytes != 0
                || self.download_bytes != 0
                || self.peak_bytes != 0
                || !self.engine_damage.is_empty()
                || !self.pack_items.is_empty()
                || !self.batch.is_empty()
                || !self.deletions.is_empty()
                || self.adoption.is_some()
                || self.backup.is_some()
                || self.removal.is_some()
                || self.web_retry_bytes.is_some()
                || !self.vault_contents.is_empty()
                || self.evidence_storage.is_some()
                || !self.removal_history.is_empty()
            {
                return Err(Fault::Invalid);
            }
            return Ok(id);
        }
        if let Input::RemoveEngine {
            version, signer, ..
        } = &self.input
        {
            // An authenticated ticket can survive the last unlink. Only the
            // exact staged scope may have an empty selection. Both callers
            // revalidate the ticket and remaining tree before any writes.
            let staged = self
                .destination
                .strip_prefix("VAULT/.reliquary/staging/remove-engine-")
                .is_some_and(|id| records::id(id).is_ok());
            if !matches!(self.caller.as_str(), "cli" | "desktop")
                || !self.deletions.is_empty()
                || !self.permanent
                || self.effect != Effect::Permanent
                || (!staged
                    && (self.files.is_empty()
                        || self.destination != format!("VAULT/engines/llama.cpp/{version}")))
                || !rlq_engine::release::stable_tag(version)
                || crate::validate_identity_digest(signer).is_err()
                || self.vault_id.is_none()
                || self.network
                || self.execution
                || self.disclosure
                || self.trust_change
                || self.inverse.is_some()
                || self.kit.is_some()
                || self.copy_bytes != 0
                || self.download_bytes != 0
                || self.peak_bytes != 0
                || !self.engine_damage.is_empty()
                || !self.pack_items.is_empty()
                || !self.batch.is_empty()
                || self.remote.is_some()
                || (self.caller == "desktop" && !self.offline)
            {
                return Err(Fault::Invalid);
            }
            return Ok(version);
        }
        if (matches!(self.input, Input::CacheEngine { clear: true, .. }) && self.is_engine_cache())
            || (self.input == Input::ClearHistory
                && matches!(self.caller.as_str(), "cli" | "desktop")
                && self.deletions.is_empty()
                && !self.files.is_empty())
        {
            records::id(&self.plan_id).map_err(|_| Fault::Invalid)?;
            return Ok(&self.plan_id);
        }
        match self.deletions.as_slice() {
            [] => Err(Fault::Invalid),
            [one] => Ok(&one.model.id),
            _ => self.vault_id.as_deref().ok_or(Fault::Invalid),
        }
    }
    fn check_kit_dependencies(&self) -> Result<()> {
        if !self.dependent_kits.is_empty()
            && (!matches!(self.input, Input::RemoveEngine { .. })
                || !self
                    .dependent_kits
                    .iter()
                    .all(|t| rlq_vault::kit::TARGETS.contains(&t.as_str()))
                || !self.dependent_kits.iter().is_sorted_by(|a, b| a < b))
        {
            return Err(Fault::Invalid);
        }
        Ok(())
    }
    pub fn digest(&self) -> Result<String> {
        self.check_kit_dependencies()?;
        let mut value = serde_json::to_value(self).map_err(|_| Fault::Invalid)?;
        let map = value.as_object_mut().ok_or(Fault::Invalid)?;
        map.remove("plan_hash");
        map.remove("free_bytes");
        Ok(records::digest(
            &serde_json::to_vec(&value).map_err(|_| Fault::Invalid)?,
        ))
    }
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut v = records::parse(bytes).map_err(|_| Fault::Invalid)?;
        if v.get("ok").and_then(|x| x.as_bool()) == Some(true)
            && let Some(data) = v.get_mut("data")
        {
            v = data.take();
        }
        serde_json::from_value(v).map_err(|_| Fault::Invalid)
    }
}

pub struct Approval {
    permanent: bool,
    pub(crate) hash: String,
}
impl Approval {
    #[cfg(all(unix, feature = "https"))]
    pub(crate) fn desktop_alternative(plan: &Plan) -> Result<Self> {
        if !plan.is_desktop_alternative() {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn desktop_install(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if typed != Some(plan.desktop_install_phrase()?) {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    pub fn matches(&self, p: &Plan) -> bool {
        self.hash == p.plan_hash && self.permanent == p.permanent
    }
    pub fn permanent(plan: &Plan, typed: &str) -> Result<Self> {
        if !plan.permanent
            || plan.effect != Effect::Permanent
            || (plan.deletions.is_empty()
                && !matches!(
                    plan.input,
                    Input::ClearHistory
                        | Input::RemoveChat { .. }
                        | Input::PurgeVault { .. }
                        | Input::DiscardRepair { .. }
                        | Input::DiscardTails { .. }
                        | Input::FinishDeletion { .. }
                        | Input::RemoveKit { .. }
                        | Input::RemoveEngine { .. }
                        | Input::CacheEngine { clear: true, .. }
                ))
            || typed != plan.confirmation()?
        {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            permanent: true,
            hash: plan.plan_hash.clone(),
        })
    }
    #[cfg(unix)]
    pub(crate) fn delegated(plan: &Plan, target: Option<&str>) -> Result<Self> {
        let full = plan.caller.starts_with("mcp.full.");
        if let Some(typed) = target {
            if !full || !matches!(plan.input, Input::Destroy { .. }) || plan.deletions.len() != 1 {
                return Err(Fault::Restricted);
            }
            return Self::permanent(plan, typed);
        }
        if plan.permanent || !(full || plan.caller.starts_with("mcp.save.")) {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }
    #[cfg(unix)]
    pub(crate) fn desktop_tails(plan: &Plan, destination: &str) -> Result<Self> {
        if !matches!(&plan.input, Input::ExportTails { to, .. } if to == destination)
            || !plan.is_desktop_tails()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_export(plan: &Plan, destination: &str) -> Result<Self> {
        if !matches!(&plan.input, Input::Export { to, index: true, .. } if to == destination)
            || plan.destination != destination
            || plan.caller != "desktop"
            || !plan.disclosure
            || !plan.offline
            || plan.network
            || plan.permanent
            || plan.execution
            || plan.trust_change
            || !plan.deletions.is_empty()
            || plan.evidence_storage.is_none()
            || plan.files.is_empty()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(all(unix, feature = "https"))]
    pub(crate) fn desktop_sources(plan: &Plan) -> Result<Self> {
        if !plan.is_desktop_source_check() {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_pack_export(plan: &Plan, destination: &str) -> Result<Self> {
        if !matches!(&plan.input, Input::PackExport { to } if to == destination)
            || plan.destination != destination
            || plan.caller != "desktop"
            || plan.vault_id.is_none()
            || !plan.offline
            || plan.network
            || plan.execution
            || plan.disclosure
            || plan.permanent
            || plan.trust_change
            || !plan.deletions.is_empty()
            || plan.copy_bytes == 0
            || plan.download_bytes != 0
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_source_alerts(plan: &Plan) -> Result<Self> {
        if !plan.is_desktop_source_alerts() {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_preference(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if !plan.is_desktop_preference() {
            return Err(Fault::Restricted);
        }
        Self::confirm_local_change(plan, typed)
    }

    #[cfg(unix)]
    pub(crate) fn desktop_undo(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if !plan.is_desktop_undo() {
            return Err(Fault::Restricted);
        }
        Self::confirm_local_change(plan, typed)
    }

    #[cfg(unix)]
    fn confirm_local_change(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if plan.trust_change && typed != Some(plan.plan_id.as_str()) {
            return Err(Fault::Restricted);
        }
        if !plan.trust_change && typed.is_some() {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_adoption(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if !plan.is_desktop_adoption()
            || !matches!(&plan.input, Input::Adopt { model, .. } if typed == Some(model.as_str()))
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }

    #[cfg(unix)]
    pub(crate) fn desktop_kit(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if plan.caller != "desktop"
            || plan.input != Input::AddKit
            || plan.effect != Effect::Costly
            || !plan.trust_change
            || !plan.offline
            || plan.execution
            || plan.network
            || plan.disclosure
            || plan.permanent
            || plan.vault_id.is_none()
            || plan.remote.is_some()
            || plan.download_bytes != 0
            || !plan.files.is_empty()
            || !plan.deletions.is_empty()
            || !plan.batch.is_empty()
            || !plan.pack_items.is_empty()
            || !plan.kit.as_ref().is_some_and(|kit| {
                crate::catalogue::hex(&kit.id, 64) && typed == Some(kit.id.as_str())
            })
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }
    #[cfg(unix)]
    pub(crate) fn desktop_engine(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        match &plan.input {
            Input::CacheEngine {
                signer,
                clear: false,
                ..
            } if plan.caller == "desktop"
                && typed == Some(signer.as_str())
                && plan.is_engine_cache() => {}
            Input::AddEngine { signer, .. }
                if typed == Some(signer.as_str()) && plan.is_desktop_engine() => {}
            Input::AddConversion { signer, .. }
                if typed == Some(signer.as_str()) && plan.is_desktop_conversion() => {}
            #[cfg(feature = "https")]
            Input::FetchEngine { signer, .. }
                if typed == Some(signer.as_str()) && plan.is_desktop_fetch() => {}
            Input::ExportEngineRecovery { signer, .. }
                if typed == Some(signer.as_str()) && plan.is_desktop_engine_export() => {}
            Input::RepairEngine { signer, .. }
                if typed == Some(signer.as_str()) && plan.is_desktop_engine_repair() =>
            {
                if plan.engine_damage.iter().all(|d| d.intact) {
                    return Err(Fault::Changed);
                }
            }
            _ => return Err(Fault::Restricted),
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }
    #[cfg(unix)]
    pub(crate) fn desktop_ollama(plan: &Plan, typed: Option<&str>) -> Result<Self> {
        if !plan.is_desktop_ollama()
            || typed != plan.destination.split_once('/').map(|(host, _)| host)
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }
    #[cfg(unix)]
    pub(crate) fn desktop(plan: &Plan) -> Result<Self> {
        if plan.kit.is_some()
            || matches!(
                plan.input,
                Input::AddKit
                    | Input::Web {
                        alternative: Some(_),
                        ..
                    }
                    | Input::SourceAlerts { .. }
                    | Input::InstallClient { .. }
                    | Input::ImportOllama { .. }
                    | Input::FetchEngine { .. }
                    | Input::AddEngine { .. }
                    | Input::AddConversion { .. }
                    | Input::ExportEngineRecovery { .. }
                    | Input::RepairEngine { .. }
                    | Input::RemoveKit { .. }
                    | Input::RemoveEngine { .. }
                    | Input::CacheEngine { .. }
                    | Input::PackExport { .. }
                    | Input::ExportTails { .. }
                    | Input::DiscardTails { .. }
                    | Input::ChatHistory { .. }
                    | Input::GatewayIdle { .. }
                    | Input::GatewayPort { .. }
                    | Input::Undo
            )
            || (matches!(plan.input, Input::PackSave { .. } | Input::Family { .. })
                && !plan.network)
        {
            return Err(Fault::Restricted);
        }
        let download = matches!(
            &plan.input,
            Input::Hub {
                use_hf_token: false,
                cached_token: false,
                ..
            } | Input::Web {
                alternative: None,
                ..
            }
        ) || matches!(&plan.input, Input::PackSave { pack }
            if (2..=128).contains(&pack.models.len())
                && pack.models.len() == plan.pack_items.len()
                && plan.remote.is_none()
                && pack.models.iter().zip(&plan.pack_items).all(|(entry, item)|
                    entry.source == "huggingface" && entry.revision == item.revision
                    && !entry.files.is_empty() && entry.files.len() == item.selected.len()));
        #[cfg(feature = "https")]
        let download = download
            || matches!(&plan.input, Input::Family { alias, variant }
            if plan.remote.is_none() && crate::catalogue::family_requests(alias, variant)
                .is_ok_and(|requests| (1..=2).contains(&requests.len())
                    && requests.len() == plan.pack_items.len()
                    && requests.iter().zip(&plan.pack_items).all(|(request, item)|
                        matches!(request, Input::Hub { repo, revision, use_hf_token:false, cached_token:false, .. }
                            if !item.selected.is_empty() && revision == &item.revision
                            && item.source_url == format!("https://huggingface.co/{repo}/tree/{revision}")))));
        if plan.caller != "desktop"
            || plan.offline == download
            || plan.network != download
            || plan.permanent
            || plan.execution
            || plan.disclosure
            || plan.trust_change
            || !plan.deletions.is_empty()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        })
    }
    /// Only the trusted script front end may call this after an explicit --yes.
    pub fn script(plan: &Plan) -> Self {
        Self {
            permanent: false,
            hash: plan.plan_hash.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Event {
    pub operation_id: String,
    pub sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    pub phase: String,
    pub message_key: String,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FittingModel {
    pub model_id: String,
    pub name: String,
    pub content_id: String,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Output {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devices: Option<Vec<rlq_fit::DeviceMemory>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub donor_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconstructed_blocks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ollama_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newly_fitting: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fitting_models: Vec<FittingModel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<SourceNotice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reused_bytes: Option<u64>,
    pub operation_id: String,
    pub vault_id: String,
    pub model_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct FileEvidence {
    pub matched: usize,
    pub files: usize,
    pub purpose: String,
    pub missing: usize,
    pub incomplete_chat: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub location: String,
    pub content_id: String,
    pub total_bytes: u64,
    pub confirmed: bool,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct AffectedFile {
    pub path: String,
    pub expected_bytes: u64,
    pub actual_bytes: Option<u64>,
    pub reason: FileReason,
}
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileReason {
    Missing,
    Short,
    Long,
    Changed,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SealIssue {
    pub path: &'static str,
    pub status: SealStatus,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SealStatus {
    Missing,
    Altered,
    Failed,
    Unverified,
}

/// Full read-only results for every live model in one connected vault.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectionReport {
    pub checks: Vec<Inspection>,
}

impl InspectionReport {
    #[cfg(any(unix, windows))]
    pub(crate) fn new(mut checks: Vec<Inspection>) -> Result<Self> {
        let first = checks.first().ok_or(Fault::Missing)?;
        if checks.iter().any(|row| row.vault_id != first.vault_id) {
            return Err(Fault::Changed);
        }
        checks.sort_unstable_by(|a, b| a.model.id.cmp(&b.model.id));
        if checks
            .windows(2)
            .any(|pair| matches!(pair, [a,b] if a.model.id == b.model.id))
        {
            return Err(Fault::Damage);
        }
        Ok(Self { checks })
    }

    pub fn fault(&self) -> Option<Fault> {
        if self.checks.is_empty() {
            return Some(Fault::Missing);
        }
        self.checks
            .iter()
            .filter_map(Inspection::fault)
            .max_by_key(|f| match f {
                Fault::Altered => 3,
                Fault::Damage => 2,
                Fault::LongFiles => 1,
                _ => 0,
            })
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Inspection {
    pub seal_issues: Vec<SealIssue>,
    pub index_valid: [bool; 2],
    /// The scan permits a repair preview. Space, permissions and approval still apply.
    pub repair_candidate: bool,
    pub affected_files: Vec<AffectedFile>,
    pub omitted_files: u64,
    pub unexpected_files: bool,
    pub vault_id: String,
    pub fingerprint: String,
    pub record_sha256: String,
    pub integrity_matches: bool,
    pub model: Model,
    pub intact: bool,
    pub damaged_blocks: Option<u64>,
    pub missing_blocks: Option<u64>,
    pub long_files: u64,
    pub altered: bool,
    pub lengths_changed: u64,
    pub repair_blocks_damaged: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct QuickInspection {
    pub status: Health,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete_scan: bool,
    pub model: Model,
    pub quick: bool,
    pub complete: bool,
    pub unchanged: Option<bool>,
    pub last_full: Option<i64>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct FamilyOffer {
    pub alias: String,
    pub both_bytes: u64,
    pub images_extra_bytes: Option<u64>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct Search {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<FamilyOffer>,
    pub choices: Vec<Choice>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct Choice {
    pub unofficial: bool,
    pub licence_review: Option<LicenceReview>,
    pub repo: String,
    pub uploader: String,
    pub creator: Option<String>,
    pub licence: Option<String>,
    pub bytes: Option<u64>,
    pub revision: Option<String>,
    pub restricted: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct Unfinished {
    pub operation_id: String,
    pub action: String,
}
#[derive(Default, Serialize, JsonSchema)]
pub struct JournalReport {
    pub torn: u32,
    pub invalid: u32,
    pub incomplete: bool,
}
#[cfg(any(unix, windows))]
impl From<rlq_vault::fsx::JournalHealth> for JournalReport {
    fn from(value: rlq_vault::fsx::JournalHealth) -> Self {
        Self {
            torn: value.torn,
            invalid: value.invalid,
            incomplete: value.incomplete,
        }
    }
}
/// Presentation only. The watcher keeps the reviewed resources in memory.
#[derive(Serialize, JsonSchema)]
pub struct DiagnosticPlan {
    pub version: u32,
    pub plan_id: String,
    pub plan_hash: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub caller: String,
    pub action: String,
    pub effect: Effect,
    pub vault_id: String,
    pub model_id: String,
    pub content_id: String,
    pub inputs: rlq_engine::inputs::InputSummary,
    pub runtime: rlq_engine::release::Candidate,
    pub isolation: String,
    pub offline: bool,
    pub network: bool,
    pub execution: bool,
    pub record_measurement: bool,
    pub history: bool,
    pub max_tokens: u32,
    pub reserve_bytes: u64,
    pub state_budget_bytes: u64,
    pub profile_budget_bytes: u64,
    pub workspace_budget_bytes: u64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticReceipt {
    pub plan_id: String,
    pub plan_hash: String,
    pub vault_id: String,
    pub model_id: String,
    pub visible_tokens: u32,
    pub measured_millitokens_per_second: u64,
    pub chat_passed: bool,
}

pub fn schemas() -> serde_json::Value {
    serde_json::json!({"backup_report":schemars::schema_for!(BackupReport),"journal":schemars::schema_for!(JournalReport),"evidence":schemars::schema_for!(BTreeMap<String,FileEvidence>),"ask_reply":crate::reply_schema(),"shrink":schemars::schema_for!(ShrinkCheck),"sizing_plan":schemars::schema_for!(SizingPlan),"sizing_receipt":schemars::schema_for!(SizingReceipt),"quantize_plan":schemars::schema_for!(QuantizePlan),"conversion_receipt":schemars::schema_for!(ConversionReceipt),"space_plan":schemars::schema_for!(SpacePlan),"drill":schemars::schema_for!(Drill),"provider_review":schemars::schema_for!(ProviderReview),"diagnostic_plan":schemars::schema_for!(DiagnosticPlan),"diagnostic_receipt":schemars::schema_for!(DiagnosticReceipt),"run":schemars::schema_for!(RunCheck),"device_inventory":schemars::schema_for!(DeviceInventory),"fit":schemars::schema_for!(FitReport),"checks":schemars::schema_for!(Vec<HistoricalCheck>),"unfinished":schemars::schema_for!(Vec<Unfinished>),"discovery":schemars::schema_for!(Discovery),"protection":schemars::schema_for!(Vec<Protection>),"search":schemars::schema_for!(Search),"quick":schemars::schema_for!(QuickInspection),"catalogue":schemars::schema_for!(Catalogue),"input":schemars::schema_for!(Input),"plan":schemars::schema_for!(Plan),"output":schemars::schema_for!(Output),"event":schemars::schema_for!(Event),"error":schemars::schema_for!(Fault),"list":schemars::schema_for!(Vec<Model>),"inspection_report":schemars::schema_for!(InspectionReport),"inspection":schemars::schema_for!(Inspection)})
}

use std::collections::BTreeMap;
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Inverse {
    ChatHistory {
        previous: Option<bool>,
        current: Option<bool>,
    },
    GatewayIdle {
        #[schemars(range(min = 1, max = 1440))]
        previous: Option<u16>,
        #[schemars(range(min = 1, max = 1440))]
        current: Option<u16>,
    },
    GatewayPort {
        previous: Option<u16>,
        current: Option<u16>,
    },
    DefaultVault {
        previous: Option<String>,
        current: Option<String>,
    },
    CopyGoal {
        model: String,
        content: String,
        current: Option<u32>,
        previous: Option<u32>,
    },
    Added {
        model: String,
        record: String,
    },
    Priority {
        model: String,
        content: String,
        current: bool,
        previous: Option<bool>,
    },
}
#[cfg(unix)]
impl Inverse {
    pub(crate) fn input(&self) -> Input {
        match self {
            Self::ChatHistory { previous, .. } => Input::ChatHistory { enabled: *previous },
            Self::GatewayIdle { previous, .. } => Input::GatewayIdle { minutes: *previous },
            Self::GatewayPort { previous, .. } => Input::GatewayPort { port: *previous },
            Self::DefaultVault { previous, .. } => Input::DefaultVault {
                vault: previous.clone(),
            },
            Self::CopyGoal {
                model, previous, ..
            } => Input::CopyGoal {
                model: model.clone(),
                copies: *previous,
            },
            Self::Added { model, .. } => Input::Remove {
                model: model.clone(),
            },
            Self::Priority {
                model, previous, ..
            } => Input::Priority {
                model: model.clone(),
                high: previous.unwrap_or(false),
            },
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortTransition {
    pub(crate) previous: Option<u16>,
    pub(crate) current: Option<u16>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdleTransition {
    #[schemars(range(min = 1, max = 1440))]
    pub(crate) previous: Option<u16>,
    #[schemars(range(min = 1, max = 1440))]
    pub(crate) current: Option<u16>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryTransition {
    pub(crate) previous: Option<bool>,
    pub(crate) current: Option<bool>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PendingDefault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) chat_history: Option<HistoryTransition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) port: Option<PortTransition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) idle_minutes: Option<IdleTransition>,
    pub(crate) receipt: String,
    pub(crate) operation: String,
    pub(crate) scope: String,
    pub(crate) previous: Option<String>,
    pub(crate) current: Option<String>,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) undo: bool,
}
#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VaultTrash {
    pub parent: String,
    pub ticket: String,
    pub root: String,
    pub entries: BTreeMap<String, String>,
    pub purging: bool,
}
#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vault_trash: BTreeMap<String, VaultTrash>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) model_removals: BTreeMap<String, (String, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) kit_removals: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) engine_removals: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) engine_recovery: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) source_alerts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) alert_attempts: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) capacity: BTreeMap<String, Capacity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pending_default: Option<PendingDefault>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub wishes: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_state: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<SourceNotice>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub retiring: BTreeMap<String, PendingDisposal>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inverse: BTreeMap<String, Inverse>,
    #[serde(default)]
    pub pending: BTreeMap<String, PendingMove>,
    pub drives: BTreeMap<String, Remembered>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub goals: BTreeMap<String, u32>,
    pub high: BTreeMap<String, bool>,
    pub trash: Vec<Removed>,
    pub history: Vec<(String, String, String)>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remembered {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub descriptor: Option<String>,
    pub path: String,
    pub seen: i64,
    pub key: String,
    pub device: u64,
    pub independent: Option<String>,
    pub models: Vec<Model>,
}
#[derive(Serialize, Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct Removed {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_add: bool,
    pub vault: String,
    pub original: Model,
    pub leaf: String,
    pub observation: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PendingMove {
    pub operation: String,
    pub undo: bool,
    pub item: Removed,
    pub device: u64,
    pub inode: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Discovery {
    pub candidates: Vec<LocalCandidate>,
    pub unavailable: Vec<String>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct LocalCandidate {
    // Bind the private discovery choice to the original directory. It is
    // neither portable evidence nor an input supplied by the UI.
    #[cfg(unix)]
    #[serde(skip)]
    pub(crate) discovery: String,
    pub source: String,
    pub folder: String,
    pub item: Option<String>,
    pub verified: bool,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PendingDisposal {
    pub operation: String,
    pub approval: String,
    pub model: Model,
    pub trash_leaf: Option<String>,
    pub observation: String,
    pub device: u64,
    pub inode: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct HistoricalCheck {
    pub status: Health,
    pub vault_id: String,
    pub model_id: String,
    pub record_id: String,
    pub last_full: Option<String>,
    pub last_fault: Option<HistoricalFault>,
    pub incomplete_scan: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct HistoricalFault {
    pub time: String,
    pub damaged_blocks: u64,
    pub damaged_recovery: u64,
    pub lengths_changed: u64,
    pub differing_files: u64,
    pub metadata_changed: bool,
    pub extra: bool,
    pub recovery_length_changed: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct DeviceInventory {
    pub devices: Vec<rlq_fit::DeviceMemory>,
}
pub fn device_inventory(input: impl std::io::Read) -> Result<DeviceInventory> {
    let data = rlq_fit::read_listing(input).map_err(|_| Fault::DeviceListing)?;
    Ok(DeviceInventory {
        devices: rlq_fit::inventory(&data).map_err(|_| Fault::DeviceListing)?,
    })
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FitReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supplied_device: Option<String>,
    pub hardware: rlq_fit::Hardware,
    pub estimates: Vec<FitRow>,
    pub hypothetical: bool,
    pub measured: bool,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatInput {
    Unconfirmed,
    ArchiveOnly,
    Incomplete,
    Declared,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ContextExceeded {
    pub requested: u64,
    pub maximum: u64,
}
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SmallerModel {
    pub model_id: String,
    pub name: String,
    pub context: u64,
    pub minimum_bytes: u64,
}
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FitRow {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smaller_model: Option<SmallerModel>,
    pub weight_files: usize,
    pub auxiliary_files: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_exceeded: Option<ContextExceeded>,
    pub chat_input: ChatInput,
    pub model_id: String,
    pub name: String,
    pub variant: Option<String>,
    pub estimate: Option<rlq_fit::Estimate>,
}

#[derive(Serialize, JsonSchema)]
pub struct ProviderReview {
    #[serde(flatten)]
    pub run: RunCheck,
    pub provider: Option<ProviderCost>,
}
#[derive(Serialize, JsonSchema)]
pub struct LmStudioPlacement {
    pub repository: String,
    pub mode: String,
    pub source_sha256: String,
    pub compared_sha256: Option<String>,
}
#[derive(Serialize, JsonSchema)]
pub struct ProviderCost {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lmstudio: Option<LmStudioPlacement>,
    pub engine: String,
    pub weight_match: Option<bool>,
    pub weight_copy_bytes: u64,
    pub requires_drive: bool,
    pub installation_checked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tested_cli_version: Option<String>,
    pub import_approved: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct DriveRead {
    pub sample_bytes: u64,
    pub bytes_per_second: u64,
    pub below_threshold: bool,
    pub copy_bytes: u64,
    pub copy_peak_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_peak_bytes: Option<u64>,
    pub required_local_bytes: u64,
    pub local_shortfall_bytes: u64,
    pub local_space_sufficient: bool,
    pub same_volume: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct DrillMeasurement {
    pub visible_tokens: u32,
    pub measured_millitokens_per_second: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct RunCheck {
    /// Current diagnostic only. Historical results stay in the runtime summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measurement: Option<DrillMeasurement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<rlq_engine::inputs::InputSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive_read: Option<DriveRead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<rlq_engine::release::Candidate>,
    pub model_id: String,
    pub status: RunStatus,
    pub execution: bool,
    pub history: bool,
}
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    FailedVerification,
    IdentityUnconfirmed,
    ArchiveOnly,
    Incomplete,
    TooLarge,
    Unsupported,
    MissingRuntime,
    RuntimeChecksPending,
    RuntimeVerificationFailed,
    ChatPassed,
    ChatFailed,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryKitStatus {
    Missing,
    Unverified,
    Unreadable,
}

#[derive(Serialize, JsonSchema)]
pub struct Drill {
    pub recovery_kit: RecoveryKitStatus,
    pub offline: bool,
    pub isolation_verified: bool,
    pub isolation: rlq_engine::isolation::Evidence,
    pub protection: rlq_engine::isolation::Protection,
    pub capability_passes: u64,
    pub outcomes: Vec<RunCheck>,
}

#[derive(Serialize, JsonSchema)]
pub struct VolumeBudget {
    pub vault_id: String,
    pub same_volume: bool,
    pub shared_backing_detected: bool,
    pub independence_confirmed: bool,
    pub allocation_unit: u64,
    pub available_bytes: u64,
    pub budget_bytes: u64,
    pub proposed_bytes: u64,
}
#[derive(Serialize, JsonSchema)]
pub struct Recommendation {
    pub repo: String,
    pub revision: String,
    pub licence: String,
    pub reason: String,
    pub files: Vec<RemoteItem>,
    pub ratings: BTreeMap<String, u8>,
    pub covers: Vec<String>,
    pub additional: bool,
    pub present: bool,
    pub data_bytes: u64,
    pub repair_bytes: u64,
    pub memory_floor_bytes: u64,
    pub peak_bytes: u64,
}
#[derive(Serialize, JsonSchema)]
pub struct EngineBudget {
    pub version: String,
    pub commit: String,
    pub targets: Vec<String>,
    pub missing_digests: Vec<String>,
    pub installed: bool,
    pub reuse_staged: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct SpacePlan {
    pub engine: Option<EngineBudget>,
    pub engine_shortfall_bytes: u64,
    pub observed_utc: String,
    pub recommendations: Vec<Recommendation>,
    pub new_peak_bytes: u64,
    pub uncovered: Vec<String>,
    pub volume: Option<VolumeBudget>,
    pub capacity_bytes: u64,
    pub reserve_bytes: u64,
    pub uses: Vec<String>,
    pub copies: Vec<CopyEstimate>,
    pub extra_device_bytes: u64,
    pub refresh_required: bool,
    pub engine_bytes: Option<u64>,
    pub destination_verified: bool,
}
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VolumeLoss {
    UnknownBacking,
    SharedBacking,
    SharedVolume,
    SourceOnly,
    EitherVolume,
}
#[derive(Serialize, JsonSchema)]
pub struct CopyEstimate {
    pub volume_loss: Option<VolumeLoss>,
    pub target_mode: Option<CopyMode>,
    pub allocated_bytes: Option<u64>,
    pub content_id: String,
    pub high_priority: bool,
    pub data_bytes: u64,
    pub repair_bytes: u64,
    pub temporary_bytes: u64,
    pub peak_bytes: u64,
    pub proposed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct SourceTarget {
    pub repo: String,
    pub pin: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceNotice {
    pub target: SourceTarget,
    pub revision: Option<String>,
    pub licence: Option<String>,
    pub restricted: bool,
    pub pin_available: Option<bool>,
    pub uncertain: bool,
    pub changed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShrinkInput {
    Gguf,
    Safetensors,
    Unsupported,
}
// The key is always serialized, including when the bound is null.
fn minimum_layout_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    Option::<std::num::NonZeroU64>::json_schema(generator)
}

#[derive(Serialize, JsonSchema)]
pub struct ShrinkBudget {
    pub hypothetical: bool,
    pub context: u64,
    pub kv_bytes: u64,
    pub memory_ceiling_bytes: u64,
    pub weight_ceiling_bytes: u64,
    /// A structural lower bound. Null if no tensor can use a smaller supported encoding.
    #[schemars(schema_with = "minimum_layout_schema")]
    pub minimum_layout_bytes: Option<u64>,
    pub retained_bytes: u64,
    pub repair_at_ceiling_bytes: u64,
    pub peak_with_reserve_bytes: u64,
}
#[derive(Serialize, JsonSchema)]
pub struct ShrinkOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derived_model_id: Option<String>,
    pub projected_content_id: String,
    pub sha256: String,
    pub estimate: rlq_fit::Estimate,
    pub repair_bytes: u64,
    pub peak_with_reserve_bytes: u64,
    pub measured: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct KitProof {
    pub release: String,
    pub target: String,
    pub manifest_sha256: String,
    pub source_sha256: String,
    pub signer_sha256: String,
    pub python: String,
    pub qualified: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct QuantizerProof {
    pub qualification: rlq_engine::release::Qualification,
    pub build: Option<String>,
    pub release: String,
    pub target: String,
    pub signer_sha256: String,
    pub manifest_sha256: String,
    pub executable_sha256: String,
    pub source_sha256: String,
    pub imports_matched: bool,
    /// Unpacked executable and statically imported bundled libraries only.
    pub startup_code_bytes: Option<u64>,
    pub startup_library_count: Option<usize>,
    pub session_peak_bytes: Option<u64>,
    pub cache_verified: Option<bool>,
    pub cache_peak_bytes: Option<u64>,
    pub companion_sha256: Option<String>,
}
#[derive(Clone, Copy)]
pub enum ShrinkCandidate<'a> {
    Folder(&'a str),
    Derived(&'a str),
}
pub enum ShrinkTool<'a> {
    Conversion(KitSelection<'a>),
    Quantizer(KitSelection<'a>),
}
pub struct SizingSelection<'a> {
    pub model: &'a str,
    pub folder: &'a std::path::Path,
    pub on: Option<&'a str>,
    pub context: Option<u64>,
    pub kit: KitSelection<'a>,
    pub manifest: &'a str,
    pub model_sha256: &'a str,
    pub imatrix_sha256: &'a str,
}

/// Display evidence only. The one-use approval lives in the reviewing process.
#[derive(Serialize, JsonSchema)]
pub struct SizingPlan {
    pub id: String,
    pub drive: String,
    pub model: String,
    pub content_id: String,
    pub release: String,
    pub target: String,
    pub signer_sha256: String,
    pub manifest_sha256: String,
    pub executable_sha256: String,
    pub model_sha256: String,
    pub imatrix_sha256: String,
    pub private_sha256: String,
    pub private_bytes: u64,
    pub context: u64,
    pub target_bytes: u64,
    /// Rounded tool and private matrix allocation excluding the reserve.
    #[schemars(schema_with = "minimum_layout_schema")]
    pub temporary_bytes: Option<u64>,
    pub status: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SizingReceipt {
    pub id: String,
    pub target_bytes: u64,
    pub minimum_tensor_bytes: u64,
    pub maximum_tensor_bytes: u64,
}

/// Presentation only. The approval is bound to the original owner process.
#[derive(Serialize, JsonSchema)]
pub struct QuantizePlan {
    pub sizing: SizingPlan,
    pub status: String,
    pub hash: String,
    pub original_bytes: u64,
    pub requantize: bool,
    pub build: Option<String>,
    pub temporary_bytes: Option<u64>,
    pub vault_bytes: Option<u64>,
    pub shared_volume: Option<bool>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConversionReceipt {
    pub id: String,
    pub drive: String,
    pub parent: String,
    pub model: String,
    pub content_id: String,
    pub sha256: String,
    pub bytes: u64,
    pub created: bool,
}

pub struct KitSelection<'a> {
    pub release: &'a str,
    pub target: &'a str,
    pub key: &'a str,
}
#[derive(Serialize, JsonSchema)]
pub struct ImportanceMatrixCheck {
    /// Projected size with the dataset names removed. No file is written.
    pub private_bytes: u64,
    /// Digest of the projected private copy, never the original approval hash.
    pub private_sha256: String,
    /// Digest of the signed weight file, distinct from the content ID.
    pub model_sha256: String,
    pub hashes_matched: bool,
    pub sha256: String,
    pub bytes: u64,
    pub entries: usize,
    pub matched_tensors: usize,
    pub chunk_count: u32,
    pub chunk_size: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct ShrinkCheck {
    pub matrix_check_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub importance_matrix: Option<ImportanceMatrixCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversion_kit: Option<KitProof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate: Option<ShrinkOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ShrinkBudget>,
    pub parent_content_id: String,
    pub input_kind: ShrinkInput,
    pub weight_bytes: u64,
    pub tensor_count: usize,
    pub free_bytes: u64,
    pub budget_bytes: u64,
    pub conversion_kit_verified: bool,
    pub model_id: String,
    pub original_bytes: u64,
    pub eligible_precision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantizer: Option<QuantizerProof>,
    pub quantizer_verified: bool,
    pub output_bytes: Option<u64>,
    pub workspace_bytes: Option<u64>,
    pub execution: bool,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Capacity {
    pub fingerprint: String,
    pub eligible: std::collections::BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StarterPack {
    pub format: u8,
    pub name: String,
    pub description: String,
    pub models: Vec<PackEntry>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackEntry {
    pub source: String,
    pub repo: String,
    pub revision: String,
    pub variant: String,
    pub notes: Option<String>,
    pub files: Vec<PackFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub adapter_version: u32,
    pub client: String,
    pub tested_version: Option<String>,
    pub arguments: Vec<String>,
    pub client_scope: String,
    pub inventory: bool,
    pub installed: bool,
    pub execution: bool,
}
pub const DEFAULT_IDLE_MINUTES: u16 = 10;
#[cfg(unix)]
pub(crate) fn valid_idle(minutes: Option<u16>) -> bool {
    matches!(minutes, None | Some(1..=1440))
}
pub const DEFAULT_PORT: u16 = 8642;

impl Catalogue {
    #[cfg(unix)]
    pub(crate) fn requires_drive_record(&self, vault: &str) -> bool {
        self.kit_removals.contains_key(vault)
            || self.engine_removals.contains_key(vault)
            || self.pending.contains_key(vault)
            || self.retiring.contains_key(vault)
            || self
                .model_removals
                .keys()
                .any(|key| key.split_once('/').is_some_and(|(id, _)| id == vault))
    }
    /// Hints only. A fresh review must authenticate the ticket and the staged tree.
    pub fn interrupted_deletions(&self) -> Vec<(&str, &str)> {
        self.model_removals
            .keys()
            .filter_map(|key| {
                let (vault, model) = key.split_once('/')?;
                records::id(vault).ok()?;
                records::id(model).ok()?;
                Some((vault, model))
            })
            .collect()
    }
}

#[test]
fn legacy_ollama_input_does_not_acquire_probe_consent() -> Result<()> {
    let old = serde_json::json!({"action":"import_ollama","folder_digest":"abc","model":"example","port":11434,"version":"0.35.1"});
    let input: Input = serde_json::from_value(old.clone()).map_err(|_| Fault::Invalid)?;
    assert!(matches!(
        input,
        Input::ImportOllama {
            store_probe_bytes: None,
            context: None,
            ..
        }
    ));
    assert_eq!(
        serde_json::to_value(&input).map_err(|_| Fault::Invalid)?,
        old
    );
    let mut current = old;
    current
        .as_object_mut()
        .ok_or(Fault::Invalid)?
        .insert("store_probe_bytes".into(), serde_json::json!(32));
    let fresh: Input = serde_json::from_value(current.clone()).map_err(|_| Fault::Invalid)?;
    assert_ne!(input, fresh);
    assert_eq!(
        serde_json::to_value(&fresh).map_err(|_| Fault::Invalid)?,
        current
    );
    current
        .as_object_mut()
        .ok_or(Fault::Invalid)?
        .insert("context".into(), serde_json::json!(512));
    let explicit: Input = serde_json::from_value(current.clone()).map_err(|_| Fault::Invalid)?;
    assert_ne!(fresh, explicit);
    assert_eq!(
        serde_json::to_value(explicit).map_err(|_| Fault::Invalid)?,
        current
    );
    Ok(())
}

#[derive(Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackupState {
    Verified,
    Missing,
    Damaged,
    Unconfirmed,
    Unavailable,
    Offline,
}
#[derive(Serialize, JsonSchema)]
pub struct BackupRow {
    pub model_id: String,
    pub source: BackupState,
    pub backup: BackupState,
}
#[derive(Serialize, JsonSchema)]
pub struct BackupReport {
    pub source_vault: String,
    #[serde(flatten)]
    pub primary: BackupPeer,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_backups: Vec<BackupPeer>,
    pub copy_counts: Vec<CopyCount>,
}
#[derive(Serialize, JsonSchema)]
pub struct CopyCount {
    pub model_ids: Vec<String>,
    pub goal_shortfall: Option<u32>,
    pub content_id: String,
    pub verified_vaults: usize,
    pub independent_copies: usize,
    pub at_risk: bool,
    pub copy_goal: Option<u32>,
}
#[derive(Serialize, JsonSchema)]
pub struct BackupPeer {
    pub backup_vault: String,
    pub same_volume: bool,
    pub shared_backing_detected: bool,
    pub independence_confirmed: bool,
    pub backup_checks: Vec<BackupRow>,
}
impl BackupReport {
    pub fn complete(&self) -> bool {
        std::iter::once(&self.primary)
            .chain(&self.additional_backups)
            .all(|peer| {
                !peer.backup_checks.is_empty()
                    && peer.backup_checks.iter().all(|r| {
                        r.source == BackupState::Verified && r.backup == BackupState::Verified
                    })
            })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStorage {
    SameVolume,
    SharedBacking,
    Unconfirmed,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemovalHistory {
    pub content_id: String,
    pub vault_id: String,
    pub model_id: String,
    pub same_volume_history: bool,
    pub last_seen: i64,
    pub last_full: Option<i64>,
    pub last_fault: Option<i64>,
    pub incomplete_scan: bool,
    pub status: Health,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Adoption {
    pub fingerprint: String,
    pub record: String,
    pub content_id: String,
    pub source_vault: String,
}

impl Inspection {
    pub fn fault(&self) -> Option<Fault> {
        if self.altered {
            Some(Fault::Altered)
        } else if self.long_files > 0 && self.model.confirmed {
            Some(Fault::LongFiles)
        } else if !self.integrity_matches {
            Some(Fault::Damage)
        } else if !self.intact {
            Some(Fault::UnknownIdentity)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum Organization {
    LabelVault {
        vault: String,
        name: String,
    },
    LabelModel {
        content: String,
        name: String,
    },
    Favorite {
        content: String,
    },
    Membership {
        name: String,
        content: String,
    },
    Create {
        name: String,
        content: Option<String>,
    },
    Rename {
        name: String,
        new_name: String,
    },
    Delete {
        name: String,
    },
}
