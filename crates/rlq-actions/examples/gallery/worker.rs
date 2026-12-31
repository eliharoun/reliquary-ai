use rlq_actions::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

fn picker_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|value| {
        value.get_version_num() == 7
            && value.get_variant() == uuid::Variant::RFC4122
            && value.to_string() == id
    })
}

// Only omission may select defaults. Explicit null must not drop a donor or runtime pin.
fn selected_value<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatrixRequest {
    drive: String,
    model: String,
    version: String,
    target: String,
    key: String,
    manifest: String,
    model_sha256: String,
    imatrix_sha256: String,
    folder: PathBuf,
    #[serde(default, deserialize_with = "selected_value")]
    context: Option<u64>,
    #[serde(default, deserialize_with = "selected_value")]
    on: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultEvidence {
    vault: String,
    evidence: String,
    expected: String,
    donors: String,
    backups: String,
}

impl VaultEvidence {
    fn inspect(self, trial: bool) -> Result<Value> {
        let donors: Vec<String> = serde_json::from_str(&self.donors).map_err(|_| Fault::Invalid)?;
        let backups: Vec<String> =
            serde_json::from_str(&self.backups).map_err(|_| Fault::Invalid)?;
        if donors.len().saturating_add(backups.len()) > 32 {
            return Err(Fault::Invalid);
        }
        // Only the independently pinned export selects the model. Verification
        // reopens the evidence against the same digest and checks the full pin.
        let report = verify_evidence_against(&self.evidence, Some(&self.expected))?;
        let model = report
            .pointer("/pin/model")
            .and_then(Value::as_str)
            .ok_or(Fault::Damage)?;
        independent_vault_group(
            &self.vault,
            model,
            &self.evidence,
            &self.expected,
            &donors,
            &backups,
            trial,
        )
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    List {
        drive: Option<String>,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Vaultchat {
        drive: String,
        model: String,
        context: u32,
        version: String,
        key: String,
        inputs: String,
        manifest: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Vaultturn {
        id: String,
        drive: String,
        model: String,
        prompt: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Vaultend {
        id: String,
        drive: String,
        model: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Diagnostic {
        drive: String,
        model: String,
        context: u32,
        version: String,
        key: String,
        inputs: String,
        manifest: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Servetext {
        client: String,
        prompt: String,
        drive: String,
        model: String,
        #[serde(default, deserialize_with = "selected_value")]
        second: Option<String>,
        context: u32,
        version: String,
        key: String,
        inputs: String,
        manifest: String,
    },
    Runcheck {
        drive: String,
        model: String,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
        #[serde(default, deserialize_with = "selected_value")]
        key: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        version: Option<String>,
    },
    Ollamahints {
        drive: String,
        model: String,
    },
    Lmstudiofolder {
        drive: String,
        model: String,
        mode: String,
        folder: String,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
    },
    Providercheck {
        drive: String,
        model: String,
        engine: String,
        mode: String,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
        #[serde(default, deserialize_with = "selected_value")]
        index: Option<String>,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamarecover {
        drive: String,
        model: String,
        attempt: String,
        folder: String,
    },
    #[cfg(feature = "https")]
    Ollamaimport {
        drive: String,
        model: String,
        folder: String,
        context: u64,
    },
    #[cfg(feature = "https")]
    Providerloaded {
        #[serde(default, deserialize_with = "selected_value")]
        followup: Option<String>,
        id: String,
        drive: String,
        model: String,
        engine: String,
        confirmation: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamamemory {
        id: String,
        drive: String,
        model: String,
        action: String,
        confirmation: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Askestimates {
        id: String,
        drive: String,
        model: String,
        engine: String,
        offset: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Askpreview {
        id: String,
        drive: String,
        model: String,
        engine: String,
        prompt: String,
        scope: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Lmstudioask {
        id: String,
        drive: String,
        model: String,
        prompt: String,
        scope: String,
        confirmation: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamaask {
        id: String,
        drive: String,
        model: String,
        prompt: String,
        scope: String,
        confirmation: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamachat {
        id: String,
        drive: String,
        model: String,
        confirmation: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamaend {
        id: String,
        drive: String,
        model: String,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Ollamaturn {
        id: String,
        drive: String,
        model: String,
        prompt: String,
    },
    Engines {
        drive: String,
        key: Option<String>,
    },
    Checkengines {
        drive: String,
        key: Option<String>,
    },
    #[cfg(feature = "https")]
    Fetchengine {
        drive: String,
        version: String,
        folder: String,
        output: String,
        key: String,
        selection: String,
        resume: String,
    },
    Addengine {
        drive: String,
        version: String,
        folder: String,
        key: String,
        selection: String,
    },
    Addconversion {
        drive: String,
        version: String,
        key: String,
        target: String,
        folder: String,
    },
    Engineexport {
        drive: String,
        version: String,
        key: String,
        folder: String,
    },
    Enginerecordrepair {
        drive: String,
        version: String,
        key: String,
        digest: String,
        file: String,
    },
    Repairengine {
        drive: String,
        version: String,
        key: String,
    },
    Removeengine {
        drive: String,
        version: String,
        key: String,
        retention: String,
    },
    Cacheengine {
        drive: String,
        version: String,
        target: String,
        key: String,
        mode: String,
    },
    Kits {
        drive: String,
    },
    Verifykit {
        drive: String,
        id: String,
        key: String,
    },
    Removekit {
        drive: String,
        id: String,
        key: String,
    },
    Addkit {
        drive: String,
        folder: String,
        key: String,
    },
    #[cfg(feature = "https")]
    Browse {
        order: String,
    },
    #[cfg(feature = "https")]
    Search {
        term: String,
    },
    #[cfg(feature = "https")]
    Familyinfo {
        alias: String,
    },
    #[cfg(feature = "https")]
    Reviewfamily {
        drive: String,
        alias: String,
        variant: String,
    },
    #[cfg(feature = "https")]
    Repository {
        repo: String,
        revision: String,
    },
    #[cfg(feature = "https")]
    Rememberhub {
        drive: String,
        job: String,
        hash: String,
    },
    #[cfg(feature = "https")]
    Savedhub {},
    #[cfg(feature = "https")]
    Forgethub {
        digest: String,
        confirmation: String,
    },
    #[cfg(feature = "https")]
    Restorehub {
        drive: String,
        digest: String,
    },
    #[cfg(feature = "https")]
    Hub {
        repo: String,
        revision: String,
        variant: String,
        #[serde(default, deserialize_with = "selected_value")]
        drive: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        include: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        exclude: Option<String>,
        limit: Option<String>,
        between: Option<String>,
    },
    #[cfg(feature = "https")]
    Helperdownload {
        drive: String,
        digest: String,
        #[serde(default, deserialize_with = "selected_value")]
        limit: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        between: Option<String>,
    },
    #[cfg(feature = "https")]
    Recommend {
        repo: String,
        revision: String,
        target: Option<String>,
        limit: Option<String>,
        between: Option<String>,
    },
    #[cfg(feature = "https")]
    Alternative {
        url: String,
        sha256: String,
        repo: String,
        revision: String,
        path: String,
        #[serde(default, deserialize_with = "selected_value")]
        limit: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        between: Option<String>,
    },
    #[cfg(feature = "https")]
    Direct {
        url: String,
        sha256: Option<String>,
        limit: Option<String>,
        between: Option<String>,
    },
    Discover {
        kind: String,
        folder: Option<String>,
    },
    Import {
        index: String,
    },
    Drillexport {
        #[serde(default, deserialize_with = "selected_value")]
        folder: Option<PathBuf>,
    },
    Drillsave {
        hash: String,
    },
    Drill {
        key: Option<String>,
        version: Option<String>,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Drillchat {
        drive: String,
        key: String,
        #[serde(default, deserialize_with = "selected_value")]
        version: Option<String>,
    },
    Helpers {
        drive: String,
    },
    Helpercopies {
        drive: String,
        digest: String,
    },
    Helperevidence {
        drive: String,
        folder: String,
        observer: String,
        digest: String,
        #[serde(default, deserialize_with = "selected_value")]
        key: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        version: Option<String>,
    },
    Compare {
        file: String,
        models: String,
        repeat: String,
        blind: String,
        #[serde(default, deserialize_with = "selected_value")]
        judge: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        key: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        version: Option<String>,
    },
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    Comparerun {
        drive: String,
        review: String,
    },
    Packexport {
        folder: String,
    },
    Openpack {
        file: String,
    },
    #[cfg(feature = "https")]
    Reviewpack {
        index: Option<String>,
    },
    #[cfg(feature = "https")]
    Disclosure {
        drive: String,
        provider: String,
        inventory: String,
    },
    #[cfg(target_os = "macos")]
    Changeclient {
        drive: String,
        client: String,
        change: String,
    },
    #[cfg(target_os = "macos")]
    Installclient {
        drive: String,
        client: String,
        inventory: String,
    },
    Approvals {
        offset: Option<String>,
    },
    Approvalestimate {
        id: String,
    },
    Declinereview {
        id: String,
    },
    Decline {
        id: String,
        binding: String,
        typed: String,
    },
    Reports {
        offset: String,
    },
    Reportlocation {
        id: String,
        state: String,
    },
    Reportreview {
        id: String,
        action: String,
    },
    Reportapply {
        hash: String,
        confirmation: String,
    },
    Transferusage {},
    Jobs {
        offset: Option<String>,
    },
    Job {
        plan: String,
    },
    Stopjob {
        confirmation: String,
    },
    Sourcehistory {},
    Sourcealerts {},
    Reviewalerts {
        enabled: String,
    },
    Drivehistory {
        drive: String,
        section: String,
        offset: String,
    },
    #[cfg(feature = "https")]
    Checksources {},
    Runtimeplan {
        drive: String,
        size: String,
        uses: String,
        priority: String,
        #[serde(default, deserialize_with = "selected_value")]
        target: Option<String>,
        mode: String,
        version: String,
        key: String,
        selection: String,
        #[serde(default, deserialize_with = "selected_value")]
        folder: Option<String>,
    },
    Spaceplan {
        size: String,
        uses: String,
        priority: String,
        target: Option<String>,
    },
    Shrink {
        model: String,
        on: Option<String>,
        context: Option<u64>,
    },
    Shrinkchildren {
        drive: String,
        model: String,
    },
    Sizereview(MatrixRequest),
    Convertreview(MatrixRequest),
    Convertapprove {
        drive: String,
        model: String,
        id: String,
    },
    Sizeapprove {
        drive: String,
        model: String,
        id: String,
        confirmation: String,
    },
    Shrinkmatrix {
        #[serde(default, deserialize_with = "selected_value")]
        model_sha256: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        imatrix_sha256: Option<String>,
        drive: String,
        model: String,
        folder: String,
        #[serde(default, deserialize_with = "selected_value")]
        on: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
    },
    Shrinkfolder {
        drive: String,
        model: String,
        folder: String,
        #[serde(default, deserialize_with = "selected_value")]
        on: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
    },
    Shrinkderived {
        drive: String,
        model: String,
        child: String,
        #[serde(default, deserialize_with = "selected_value")]
        on: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
    },
    Shrinktool {
        drive: String,
        model: String,
        tool: String,
        version: String,
        target: String,
        key: String,
        #[serde(default, deserialize_with = "selected_value")]
        on: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        context: Option<u64>,
    },
    Fit {
        model: Option<String>,
        on: Option<String>,
        context: Option<u64>,
    },
    Rememberfit {},
    Clearfit {},
    Undo {},
    Preferences {},
    Chathistory {
        choice: String,
    },
    Gatewayport {
        choice: String,
    },
    Gatewayidle {
        choice: String,
    },
    Specs {
        model: String,
    },
    Organize {
        revision: String,
        change: Organization,
    },
    Remove {
        model: String,
    },
    Restore {
        model: String,
    },
    Discardrepair {
        job: String,
    },
    Exporttails {
        model: String,
        folder: String,
    },
    Discardtails {
        model: String,
    },
    Finishdeletion {
        model: String,
    },
    Purge {
        model: String,
    },
    Trashvault {
        drive: String,
    },
    Restorevault {
        drive: String,
    },
    Purgevault {
        drive: String,
    },
    Forget {
        drive: String,
    },
    Defaultvault {
        choice: String,
    },
    Wish {
        repo: String,
    },
    Updatewish {
        repo: String,
        replacement: Option<String>,
    },
    Copies {
        model: String,
        count: Option<String>,
    },
    Priority {
        model: String,
        level: String,
    },
    Clearchats,
    Savedchats,
    Chatlocation {
        chat: String,
        digest: String,
    },
    Removechat {
        chat: String,
        kind: String,
        digest: String,
    },
    Cancel,
    Approve {
        hash: String,
        confirmation: Option<String>,
    },
    Create {
        folder: String,
        name: String,
    },
    Register {
        folder: String,
    },
    Save {
        folder: String,
        name: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        mode: Option<String>,
    },
    Evidence {
        folder: String,
        model: String,
    },
    Adopt {
        drive: String,
        model: String,
        folder: String,
        expected: String,
    },
    Verifyrecords {
        folder: String,
        expected: Option<String>,
    },
    Vaultinspect(VaultEvidence),
    Vaulttrial(VaultEvidence),
    Inspectsealed {
        model: String,
        evidence: String,
        expected: String,
    },
    Inspectdonors {
        model: String,
        evidence: String,
        expected: String,
        donors: String,
    },
    Testrecovery {
        model: String,
        evidence: String,
        expected: String,
        donors: String,
    },
    Emergency {
        model: String,
        evidence: String,
        expected: String,
        folder: String,
        donors: String,
    },
    Repair {
        model: String,
    },
    Copyall {
        target: String,
    },
    Verifyall {
        target: String,
    },
    Verifybackups {
        drive: String,
        #[serde(default, deserialize_with = "selected_value")]
        model: Option<String>,
        targets: String,
    },
    Copy {
        model: String,
        target: String,
        #[serde(default, deserialize_with = "selected_value")]
        donor: Option<String>,
        #[serde(default, deserialize_with = "selected_value")]
        donors: Option<String>,
    },
    Inspectall {
        drive: String,
    },
    Inspect {
        model: String,
    },
    Verify {
        model: String,
        target: String,
    },
}
struct Session {
    home: PathBuf,
    drives: Vec<ConnectedVault>,
    selected: Option<String>,
    review: Option<DesktopReview>,
    #[cfg(feature = "https")]
    picker_review: bool,
    #[cfg(feature = "https")]
    interrupted_hub: Option<Plan>,
    #[cfg(target_os = "macos")]
    client_change: Option<(String, ClientChange)>,
    decline: Option<(String, DeclineReview)>,
    report_change: Option<ReportChange>,
    drill: Option<DrillSnapshot>,
    export: Option<DrillExport>,
    sizing: Option<SizingReview>,
    conversion: Option<ConversionReview>,
    emergency: Option<DesktopEmergency>,
    preferences: Option<Value>,
    job: Option<(String, String, String)>,
    pack: Option<DesktopPack>,
    sealed: Vec<String>,
    chat_clear: Option<Plan>,
    candidates: Vec<LocalCandidate>,
    #[cfg(feature = "https")]
    inquiry: Option<DesktopLoaded>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    interrupted_import: Option<(std::time::Instant, OllamaAttempt)>,
    #[cfg(feature = "https")]
    imported: Option<(String, String, LocalCandidate)>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    vault_chat: Option<DesktopVaultChat>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    conversation: Option<DesktopConversation>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    comparison: Option<DesktopComparison>,
}
enum ProviderSelection<'a> {
    Estimate,
    Discovered(&'a str, &'a LocalCandidate),
    LmFolder(String),
}

impl Session {
    fn check_provider(
        &mut self,
        drive: &str,
        model: &str,
        engine: &str,
        mode: &str,
        context: Option<u64>,
        selection: ProviderSelection<'_>,
    ) -> Result<Value> {
        let connected = match (engine, mode) {
            ("ollama" | "lmstudio", "copy") => false,
            ("lmstudio", "connected") => true,
            _ => return Err(Fault::Invalid),
        };
        let cx = self.active_model_context(drive, model)?;

        let exact;
        let (index, candidate) = match selection {
            ProviderSelection::Estimate => (None, None),
            ProviderSelection::Discovered(i, item) => (Some(i), Some(item)),
            ProviderSelection::LmFolder(folder) => {
                exact = cx.desktop_lmstudio_folder(folder)?;
                (Some("0"), Some(&exact))
            }
        };
        #[cfg(not(feature = "https"))]
        let report = cx.desktop_provider_check(model, context, engine, connected, candidate)?;
        #[cfg(feature = "https")]
        let (report, token) =
            cx.desktop_provider_preview(model, context, engine, connected, candidate)?;
        self.active_model_context(drive, model)?;
        let response = json!({
            "vault_id":drive, "engine":engine, "mode":mode, "index":index, "report":report
        });
        #[cfg(feature = "https")]
        if let Some(token) = token {
            let mut response = response;
            response.as_object_mut().ok_or(Fault::Invalid)?.insert(
                "inquiry".into(),
                json!({"id":token.id(), "address":token.address()}),
            );
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if token.can_ask_lm() {
                response
                    .as_object_mut()
                    .ok_or(Fault::Invalid)?
                    .insert("can_ask_lm".into(), Value::Bool(true));
            }
            self.inquiry = Some(token);
            return Ok(response);
        }
        Ok(response)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        self.drives
            .iter()
            .find(|d| d.id == id)
            .ok_or(Fault::Missing)?
            .confirm(&self.home)
    }
    fn registered(&self, id: &str) -> Result<Context> {
        Context::desktop(
            self.home.clone(),
            history(&self.home)?
                .drives
                .get(id)
                .ok_or(Fault::Missing)?
                .path
                .clone()
                .into(),
        )
    }
    fn current(&self) -> Result<Context> {
        Context::desktop(
            self.home.clone(),
            self.path(self.selected.as_deref().ok_or(Fault::Missing)?)?,
        )
    }
    fn active_model_context(&self, drive: &str, model: &str) -> Result<Context> {
        if !picker_id(model) {
            return Err(Fault::Invalid);
        }
        self.active_context(drive)
    }
    fn active_context(&self, drive: &str) -> Result<Context> {
        if !picker_id(drive) {
            return Err(Fault::Invalid);
        }
        if self.selected.as_deref().ok_or(Fault::Missing)? != drive {
            return Err(Fault::Changed);
        }
        self.connected_context(drive)
    }
    // Drive controls belong to the selected row in Drives, which need not
    // be the active collection. Never fall back to a remembered path.
    fn connected_context(&self, drive: &str) -> Result<Context> {
        if !picker_id(drive) {
            return Err(Fault::Invalid);
        }
        if history(&self.home)?.vault_trash.contains_key(drive) {
            return Err(Fault::Missing);
        }
        Context::desktop(self.home.clone(), self.path(drive)?)
    }
    fn engines(&self, drive: &str, check: bool, key: Option<&str>) -> Result<Value> {
        let context = self.connected_context(drive)?;
        let mut report = context.desktop_engines(check, key)?;
        self.connected_context(drive)?;
        let fields = report.as_object_mut().ok_or(Fault::Changed)?;
        if fields.get("checked_online").and_then(Value::as_bool) != Some(check)
            || fields.contains_key("vault_id")
        {
            return Err(Fault::Changed);
        }
        fields.insert("vault_id".into(), json!(drive));
        Ok(report)
    }
    fn kits(&self, drive: &str, verify: Option<(&str, &str)>) -> Result<Value> {
        let context = self.connected_context(drive)?;
        let mut report = context.recovery_kits(verify.map(|v| v.0), verify.map(|v| v.1))?;
        self.path(drive)?;
        let pending: Vec<String> = report
            .get("pending_kit_removals")
            .map(|value| serde_json::from_value(value.clone()).map_err(|_| Fault::Changed))
            .transpose()?
            .unwrap_or_default();
        let rows = report
            .get_mut("recovery_kits")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Changed)?;
        match verify {
            Some((id, _)) => match rows.as_mut_slice() {
                [row]
                    if row.get("id").and_then(Value::as_str) == Some(id)
                        && row.get("verified").and_then(Value::as_bool) == Some(true) =>
                {
                    Ok(row.take())
                }
                _ => Err(Fault::Changed),
            },
            None => {
                rows.retain(|r| {
                    !pending
                        .iter()
                        .any(|id| r.get("id").and_then(Value::as_str) == Some(id.as_str()))
                });
                rows.extend(
                    pending
                        .into_iter()
                        .map(|id| json!({"id":id,"verified":false,"pending":true})),
                );
                Ok(Value::Array(std::mem::take(rows)))
            }
        }
    }
    fn list(&mut self, drive: Option<String>) -> Result<Value> {
        let catalogue = history(&self.home)?;
        let prefs = settings(&self.home)?;
        let annotations = catalogue.drives.values().next().and_then(|d| {
            Context::desktop(self.home.clone(), d.path.clone().into())
                .ok()?
                .organizer()
                .ok()
        });
        self.drives.clear();
        let mut rows = vec![];
        for (id, d) in &catalogue.drives {
            let connected = connected_vaults(&self.home, std::slice::from_ref(id))
                .ok()
                .and_then(|mut v| v.pop());
            rows.push(
                json!({"id":id,"label":connected.as_ref().map(|c|&c.label).or(d.label.as_ref()),
                "display_name":annotations.as_ref().and_then(|v|v.get("vault_names")?.get(id)),"default":prefs.get("default_vault").and_then(Value::as_str)==Some(id),"trashed":catalogue.vault_trash.contains_key(id),"purging":catalogue.vault_trash.get(id).is_some_and(|s|s.purging),"path":d.path,"seen":d.seen,"free":connected.as_ref().map(|c|c.free_bytes)}),
            );
            self.drives.extend(connected);
        }
        self.selected = match drive {
            Some(id) => Some(id),
            None => match select_vault(
                &self.home,
                &env::current_exe().map_err(|_| Fault::Invalid)?,
                false,
            ) {
                Ok(VaultChoice::Known(path)) => self
                    .drives
                    .iter()
                    .find(|d| d.confirm(&self.home).ok().as_ref() == Some(&path))
                    .map(|d| d.id.clone()),
                _ => None,
            },
        };
        let offline =
            !cfg!(feature = "https") || env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1");
        let mut data = json!({"offline":offline, "drives":rows});
        if let Some(id) = &self.selected {
            let inventory = || -> Result<Value> {
                let cx = self.current()?;
                // Global registrations alone cannot resolve a pending model
                // move. Project the selected vault before showing its Trash.
                let catalogue = cx.catalogue()?;
                let (models, evidence) = cx.inventory()?;
                let groups = cx.protection(&models, &catalogue)?;
                let unfinished = cx.unfinished()?;
                // An interrupted unlink may have already removed its staging
                // directory. These profile hints never authorize cleanup.
                let interrupted_deletions = catalogue
                    .interrupted_deletions()
                    .into_iter()
                    .filter_map(|(vault, model)| (vault == id).then_some(model))
                    .collect::<Vec<_>>();
                self.path(id)?;
                Ok(
                    json!({"id":id,"capacity_saved":catalogue.capacity_saved(id),
                    "native_drill":cfg!(all(target_os = "macos", target_arch = "aarch64", feature = "https")),
                    "interrupted_deletions":interrupted_deletions,
                    "wishes":catalogue.wishes,"trash":catalogue.trash.iter().filter(|x|x.vault==*id).map(|x|&x.original).collect::<Vec<_>>(),"organizer":cx.organizer().ok(),"evidence":evidence,"models":models,"groups":groups,"unfinished":unfinished}),
                )
            };
            data = match inventory() {
                Ok(collection) => {
                    json!({"offline":offline, "drives":rows,"collection":collection})
                }
                Err(f) => {
                    json!({"offline":offline, "drives":rows,"issue":f.status().1})
                }
            };
        }
        Ok(data)
    }
    fn present(&mut self, review: DesktopReview) -> Result<Value> {
        let plan = json!(review.plan());
        self.review = Some(review);
        Ok(plan)
    }
    fn present_for_drive(&mut self, drive: &str, review: DesktopReview) -> Result<Value> {
        self.connected_context(drive)?;
        if review.plan().vault_id.as_deref() != Some(drive) {
            return Err(Fault::Changed);
        }
        self.present(review)
    }
    fn preference(&mut self, input: Input, displayed: Option<Value>) -> Result<Value> {
        let context = self.current()?;
        let expected = displayed.ok_or(Fault::Changed)?;
        self.present(DesktopReview::preference(context, input, &expected)?)
    }
    fn handle(&mut self, req: Request) -> Result<Value> {
        let decline = self.decline.take();
        let report_change = self.report_change.take();
        let drill = self.drill.take();
        let export = self.export.take();
        let pending = self.review.take();
        #[cfg(feature = "https")]
        let picker_review = std::mem::take(&mut self.picker_review);
        #[cfg(feature = "https")]
        let interrupted_hub = self.interrupted_hub.take();
        #[cfg(target_os = "macos")]
        let client_change = self.client_change.take();
        let sizing = self.sizing.take();
        let conversion = self.conversion.take();
        let converting = matches!(&req, Request::Convertreview(_));
        let emergency = self.emergency.take();
        let displayed = self.preferences.take();
        let job = self.job.take();
        let _opened = self.pack.take();
        let chat = self.chat_clear.take();
        let candidates = std::mem::take(&mut self.candidates);
        #[cfg(feature = "https")]
        let inquiry = self.inquiry.take();
        // A reported absence permits a load review only. All other
        // requests retire it, including a new local preview or cancellation.
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        let inquiry = inquiry.filter(|token| {
            !token.load_only()
                || matches!(&req, Request::Ollamamemory { action, .. } if action == "load")
        });
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        let interrupted_import = self.interrupted_import.take();
        #[cfg(feature = "https")]
        let imported = self.imported.take();
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        let vault_chat = match &req {
            Request::Vaultturn { .. } | Request::Vaultend { .. } => self.vault_chat.take(),
            _ => {
                // Abandon the worker before dispatching any unrelated operation.
                self.vault_chat = None;
                None
            }
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        let conversation = self.conversation.take();
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        let comparison = self.comparison.take();
        let (cx, input) = match req {
            Request::List { drive } => return self.list(drive),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Vaultchat {
                drive,
                model,
                context,
                version,
                key,
                inputs,
                manifest,
            } => {
                if env::var_os("RELIQUARY_OFFLINE").is_none_or(|v| v != "1") {
                    return Err(Fault::Restricted);
                }
                let cx = self.active_model_context(&drive, &model)?;
                let Some(session) = DesktopVaultChat::start(
                    cx, &drive, &model, context, &version, &key, &inputs, &manifest,
                )?
                else {
                    return Ok(Value::Bool(false));
                };
                self.active_model_context(&drive, &model)?;
                let status = session.status();
                self.vault_chat = Some(session);
                return Ok(status);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Vaultturn {
                id,
                drive,
                model,
                prompt,
            } => {
                self.active_model_context(&drive, &model)?;
                let session = vault_chat.ok_or(Fault::Replay)?.send(
                    &id,
                    &drive,
                    &model,
                    &prompt,
                    |text| {
                        emit(&json!({"delta":{"id":id,"text":text}})).map_err(|_| Fault::Cancelled)
                    },
                )?;
                self.active_model_context(&drive, &model)?;
                let status = session.status();
                self.vault_chat = Some(session);
                return Ok(status);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Vaultend { id, drive, model } => {
                self.active_model_context(&drive, &model)?;
                vault_chat.ok_or(Fault::Replay)?.end(&id, &drive, &model)?;
                return Ok(Value::Bool(true));
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Diagnostic {
                drive,
                model,
                context,
                version,
                key,
                inputs,
                manifest,
            } => {
                let review = self
                    .active_model_context(&drive, &model)?
                    .review_diagnostic(&drive, &model, context, &version, &key)?;
                self.connected_context(&drive)?;
                if review.plan().inputs.inputs_sha256 != inputs
                    || review.plan().runtime.manifest_sha256 != manifest
                {
                    return Err(Fault::Changed);
                }
                return Ok(match review.approve_native()? {
                    Some(receipt) => json!(receipt),
                    None => Value::Bool(false),
                });
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Servetext {
                drive,
                model,
                second,
                client,
                prompt,
                context,
                version,
                key,
                inputs,
                manifest,
            } => {
                validate_gallery_prompt(&prompt)?;
                let selection = ServingSelection {
                    client: Client::parse(&client)?,
                    port: None,
                    context,
                    version,
                    verification_key: key,
                };
                let cx = self.active_model_context(&drive, &model)?;
                if let Some(second) = second {
                    if !picker_id(&second) || second == model || second == drive {
                        return Err(Fault::Invalid);
                    }
                    let review = cx.review_serving_pair(&drive, &model, &second, selection)?;
                    self.connected_context(&drive)?;
                    let plan = review.plan();
                    let [first, next] = plan
                        .get("targets")
                        .and_then(Value::as_array)
                        .ok_or(Fault::Changed)?
                        .as_slice()
                    else {
                        return Err(Fault::Changed);
                    };
                    for (target, id) in [(first, &model), (next, &second)] {
                        if target.get("model_id").and_then(Value::as_str) != Some(id.as_str())
                            || target.get("vault_id").and_then(Value::as_str)
                                != Some(drive.as_str())
                            || target
                                .pointer("/runtime/manifest_sha256")
                                .and_then(Value::as_str)
                                != Some(manifest.as_str())
                        {
                            return Err(Fault::Changed);
                        }
                    }
                    if first
                        .pointer("/inputs/inputs_sha256")
                        .and_then(Value::as_str)
                        != Some(inputs.as_str())
                    {
                        return Err(Fault::Changed);
                    }
                    let plan_hash = plan
                        .get("plan_hash")
                        .and_then(Value::as_str)
                        .ok_or(Fault::Changed)?
                        .to_owned();
                    let Some(answers) = review.approve_native(&prompt)? else {
                        return Ok(Value::Bool(false));
                    };
                    self.active_model_context(&drive, &model)?;
                    return Ok(json!({"drive":drive,"model":model,"second":second,
                        "client":client,"plan_hash":plan_hash,"answers":answers}));
                }
                let review = cx.review_serving(&drive, &model, selection)?;
                self.connected_context(&drive)?;
                let value = |pointer: &str| {
                    review
                        .plan()
                        .pointer(pointer)
                        .and_then(Value::as_str)
                        .ok_or(Fault::Changed)
                };
                if value("/inputs/inputs_sha256")? != inputs
                    || value("/runtime/manifest_sha256")? != manifest
                {
                    return Err(Fault::Changed);
                }
                let plan_hash = value("/plan_hash")?.to_owned();
                let Some(answer) = review.approve_native(&prompt)? else {
                    return Ok(Value::Bool(false));
                };
                self.active_model_context(&drive, &model)?;
                return Ok(
                    json!({ "drive":drive,"model":model,"client":client,"plan_hash":plan_hash,"answer":answer }),
                );
            }
            Request::Runcheck {
                drive,
                model,
                context,
                key,
                version,
            } => {
                let (report, preview) = self
                    .active_model_context(&drive, &model)?
                    .desktop_client_check(&model, context, key.as_deref(), version.as_deref())?;
                self.connected_context(&drive)?;
                if report.model_id != model || report.execution || report.history {
                    return Err(Fault::Changed);
                }
                return Ok(match preview {
                    Some(routes) => {
                        json!({"vault_id":drive,"report":report,"client_preview":routes})
                    }
                    None => json!({"vault_id":drive,"report":report}),
                });
            }
            Request::Ollamahints { drive, model } => {
                let cx = self.active_model_context(&drive, &model)?;
                let (indices, partial) = cx.desktop_ollama_hints(&model, &candidates)?;
                self.active_model_context(&drive, &model)?;
                let count = candidates.len();
                // A hint never replaces the original discovery or its indices.
                self.candidates = candidates;
                return Ok(json!({ "drive":drive, "model":model, "count":count,
                                  "indices":indices, "partial":partial }));
            }
            Request::Providercheck {
                drive,
                model,
                engine,
                mode,
                context,
                index,
            } => {
                #[cfg(feature = "https")]
                let candidates = match imported {
                    Some((vault, saved, candidate)) => {
                        if vault != drive
                            || saved != model
                            || engine != "ollama"
                            || index.as_deref() != Some("0")
                        {
                            return Err(Fault::Changed);
                        }
                        vec![candidate]
                    }
                    None => candidates,
                };
                let candidate = index
                    .as_deref()
                    .map(|text| {
                        let i = text.parse::<usize>().map_err(|_| Fault::Invalid)?;
                        if i.to_string() != text {
                            return Err(Fault::Invalid);
                        }
                        candidates
                            .get(i)
                            .filter(|c| c.source == engine)
                            .map(|item| ProviderSelection::Discovered(text, item))
                            .ok_or(Fault::Changed)
                    })
                    .transpose()?;
                return self.check_provider(
                    &drive,
                    &model,
                    &engine,
                    &mode,
                    context,
                    candidate.unwrap_or(ProviderSelection::Estimate),
                );
            }
            Request::Lmstudiofolder {
                drive,
                model,
                mode,
                context,
                folder,
            } => {
                return self.check_provider(
                    &drive,
                    &model,
                    "lmstudio",
                    &mode,
                    context,
                    ProviderSelection::LmFolder(folder),
                );
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamarecover {
                drive,
                model,
                attempt,
                folder,
            } => {
                let (created, previous) = interrupted_import.ok_or(Fault::Changed)?;
                if created.elapsed() >= std::time::Duration::from_secs(300) {
                    return Err(Fault::Expired);
                }
                let cx = self.active_model_context(&drive, &model)?;
                let matched = previous.compare(&cx, &drive, &model, &attempt, &folder)?;
                self.active_model_context(&drive, &model)?;
                return Ok(
                    json!({"drive":drive,"model":model,"attempt":attempt,"matched":matched}),
                );
            }
            #[cfg(feature = "https")]
            Request::Ollamaimport {
                drive,
                model,
                folder,
                context,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                if env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
                    return Err(Fault::Offline);
                }
                let review =
                    DesktopReview::import_ollama_at(cx, &model, folder.into(), Some(context))?;
                return self.present_for_drive(&drive, review);
            }
            #[cfg(feature = "https")]
            Request::Providerloaded {
                followup,
                id,
                drive,
                model,
                engine,
                confirmation,
            } => {
                let token = inquiry.ok_or(Fault::Replay)?;
                let cx = self.active_model_context(&drive, &model)?;
                if let Some(request) = followup {
                    if request != "ollama" || engine != "ollama" {
                        return Err(Fault::Invalid);
                    }
                    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                    {
                        let (next, result) = token.check_ollama_for_review(
                            &cx,
                            &id,
                            &drive,
                            &model,
                            &confirmation,
                        )?;
                        self.active_model_context(&drive, &model)?;
                        self.inquiry = next;
                        return Ok(result);
                    }
                    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
                    return Err(Fault::Unsupported);
                }
                let result = token.check(&cx, &id, &drive, &model, &engine, &confirmation)?;
                self.active_model_context(&drive, &model)?;
                return Ok(result);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamamemory {
                id,
                drive,
                model,
                action,
                confirmation,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let (token, report) = inquiry.ok_or(Fault::Replay)?.memory(
                    &cx,
                    &id,
                    &drive,
                    &model,
                    &action,
                    &confirmation,
                )?;
                self.active_model_context(&drive, &model)?;
                self.inquiry = Some(token);
                return Ok(report);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Askestimates {
                id,
                drive,
                model,
                engine,
                offset,
            } => {
                let page = offset
                    .parse::<usize>()
                    .ok()
                    .filter(|n| n.is_multiple_of(32) && n.to_string() == offset)
                    .ok_or(Fault::Invalid)?;
                let cx = self.active_model_context(&drive, &model)?;
                let token = inquiry.ok_or(Fault::Replay)?;
                let result = token.ask_estimates(&cx, (&id, &drive, &model), &engine, page)?;
                self.active_model_context(&drive, &model)?;
                // Browsing signed estimates never refreshes the inquiry.
                self.inquiry = Some(token);
                return Ok(result);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Askpreview {
                id,
                drive,
                model,
                engine,
                prompt,
                scope,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let token = inquiry.ok_or(Fault::Replay)?;
                let result =
                    token.ask_preview(&cx, (&id, &drive, &model), &engine, &prompt, &scope)?;
                self.active_model_context(&drive, &model)?;
                // Preview is local. Preserve exactly the original deadline and consent state.
                self.inquiry = Some(token);
                return Ok(result);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Lmstudioask {
                id,
                drive,
                model,
                prompt,
                scope,
                confirmation,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let result = inquiry.ok_or(Fault::Replay)?.ask_lm(
                    &cx,
                    (&id, &drive, &model),
                    &prompt,
                    &scope,
                    &confirmation,
                )?;
                self.active_model_context(&drive, &model)?;
                return Ok(result);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamaask {
                id,
                drive,
                model,
                prompt,
                scope,
                confirmation,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let (next, result) = inquiry.ok_or(Fault::Replay)?.ask(
                    &cx,
                    (&id, &drive, &model),
                    &prompt,
                    &scope,
                    &confirmation,
                )?;
                self.active_model_context(&drive, &model)?;
                self.inquiry = Some(next);
                return Ok(result);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamachat {
                id,
                drive,
                model,
                confirmation,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let session = inquiry.ok_or(Fault::Replay)?.start_chat(
                    &cx,
                    &id,
                    &drive,
                    &model,
                    &confirmation,
                )?;
                self.active_model_context(&drive, &model)?;
                let status = session.status();
                self.conversation = Some(session);
                return Ok(status);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamaend { id, drive, model } => {
                let cx = self.active_model_context(&drive, &model)?;
                let (token, report) = conversation
                    .ok_or(Fault::Replay)?
                    .end_for_memory(&cx, &id, &drive, &model)?;
                self.active_model_context(&drive, &model)?;
                self.inquiry = Some(token);
                return Ok(report);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Ollamaturn {
                id,
                drive,
                model,
                prompt,
            } => {
                let cx = self.active_model_context(&drive, &model)?;
                let session = conversation.ok_or(Fault::Replay)?.send(
                    &cx,
                    &id,
                    &drive,
                    &model,
                    prompt,
                    |text| {
                        emit(&json!({"delta":{"id":id,"text":text}})).map_err(|_| Fault::Cancelled)
                    },
                )?;
                self.active_model_context(&drive, &model)?;
                let status = session.status();
                self.conversation = Some(session);
                return Ok(status);
            }
            Request::Engines { drive, key } => return self.engines(&drive, false, key.as_deref()),
            Request::Checkengines { drive, key } => {
                return self.engines(&drive, true, key.as_deref());
            }
            #[cfg(feature = "https")]
            Request::Fetchengine {
                drive,
                version,
                folder,
                output,
                key,
                selection,
                resume,
            } => {
                let (target, all) = match selection.as_str() {
                    "standard" => (None, false),
                    "extended" => (None, true),
                    _ => (Some(selection), false),
                };
                let review = DesktopReview::fetch_engine(
                    self.connected_context(&drive)?,
                    EngineRequest {
                        version,
                        key,
                        from: Some(folder.into()),
                        target,
                        all,
                    },
                    output.into(),
                    (!resume.is_empty()).then_some(resume),
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Addengine {
                drive,
                version,
                folder,
                key,
                selection,
            } => {
                let (target, all) = match selection.as_str() {
                    "standard" => (None, false),
                    "extended" => (None, true),
                    _ => (Some(selection), false),
                };
                let review = DesktopReview::add_engine(
                    self.connected_context(&drive)?,
                    version,
                    folder.into(),
                    key,
                    target,
                    all,
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Addconversion {
                drive,
                version,
                key,
                target,
                folder,
            } => {
                let review = DesktopReview::add_conversion(
                    self.connected_context(&drive)?,
                    version,
                    target,
                    folder.into(),
                    key,
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Engineexport {
                drive,
                version,
                key,
                folder,
            } => {
                let review = DesktopReview::export_engine_recovery(
                    self.connected_context(&drive)?,
                    version,
                    key,
                    folder.into(),
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Enginerecordrepair {
                drive,
                version,
                key,
                digest,
                file,
            } => {
                let review = DesktopReview::repair_engine_from_record(
                    self.connected_context(&drive)?,
                    version,
                    key,
                    file.into(),
                    digest,
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Repairengine {
                drive,
                version,
                key,
            } => {
                let review =
                    DesktopReview::repair_engine(self.connected_context(&drive)?, version, key)?;
                return self.present_for_drive(&drive, review);
            }
            Request::Removeengine {
                drive,
                version,
                key,
                retention,
            } => {
                let release = match retention.as_str() {
                    "keep" => false,
                    "release" => true,
                    _ => return Err(Fault::Invalid),
                };
                let review = DesktopReview::remove_engine(
                    self.connected_context(&drive)?,
                    version,
                    key,
                    release,
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Cacheengine {
                drive,
                version,
                target,
                key,
                mode,
            } => {
                let (clear, finish) = match mode.as_str() {
                    "copy" => (false, false),
                    "clear" => (true, false),
                    "finish" => (true, true),
                    _ => return Err(Fault::Invalid),
                };
                let review = DesktopReview::cache_engine(
                    self.connected_context(&drive)?,
                    version,
                    target,
                    key,
                    clear,
                    finish,
                )?;
                return self.present_for_drive(&drive, review);
            }
            Request::Kits { drive } => return self.kits(&drive, None),
            Request::Verifykit { drive, id, key } => return self.kits(&drive, Some((&id, &key))),
            Request::Removekit { drive, id, key } => {
                let review = DesktopReview::remove_kit(self.connected_context(&drive)?, id, key)?;
                return self.present_for_drive(&drive, review);
            }
            Request::Addkit { drive, folder, key } => {
                let review =
                    DesktopReview::add_kit(self.connected_context(&drive)?, folder.into(), key)?;
                return self.present_for_drive(&drive, review);
            }
            #[cfg(feature = "https")]
            Request::Browse { order } => {
                let recent = match order.as_str() {
                    "downloads" => false,
                    "recent" => true,
                    _ => return Err(Fault::Invalid),
                };
                return Ok(json!(desktop_search(None, recent)?));
            }
            #[cfg(feature = "https")]
            Request::Familyinfo { alias } => return Ok(json!(DesktopReview::family_info(&alias)?)),
            #[cfg(feature = "https")]
            Request::Reviewfamily {
                drive,
                alias,
                variant,
            } => {
                let review = DesktopReview::family(self.active_context(&drive)?, alias, variant)?;
                return self.present_for_drive(&drive, review);
            }
            #[cfg(feature = "https")]
            Request::Search { term } => return Ok(json!(desktop_search(Some(&term), false)?)),
            #[cfg(feature = "https")]
            Request::Repository { repo, revision } => return desktop_repository(&repo, &revision),
            #[cfg(feature = "https")]
            Request::Rememberhub { drive, job, hash } => {
                let plan = interrupted_hub.ok_or(Fault::Replay)?;
                if self.selected.as_ref() != Some(&drive)
                    || plan.vault_id.as_ref() != Some(&drive)
                    || plan.plan_id != job
                    || plan.plan_hash != hash
                {
                    return Err(Fault::Changed);
                }
                return self.connected_context(&drive)?.remember_hub(&plan);
            }
            #[cfg(feature = "https")]
            Request::Savedhub {} => return Context::saved_hub(&self.home),
            #[cfg(feature = "https")]
            Request::Forgethub {
                digest,
                confirmation,
            } => return Context::forget_hub(&self.home, &digest, &confirmation),
            #[cfg(feature = "https")]
            Request::Restorehub { drive, digest } => {
                if self.selected.as_ref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                return self.connected_context(&drive)?.restore_hub(&digest);
            }
            #[cfg(feature = "https")]
            Request::Hub {
                repo,
                revision,
                variant,
                drive,
                include,
                exclude,
                limit,
                between,
            } => {
                if drive.is_none() && (include.is_some() || exclude.is_some()) {
                    return Err(Fault::Invalid);
                }
                let drive = drive
                    .or_else(|| self.selected.clone())
                    .ok_or(Fault::Missing)?;
                if !picker_id(&drive) {
                    return Err(Fault::Invalid);
                }
                if self.selected.as_ref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                let review = DesktopReview::filtered_hub(
                    self.connected_context(&drive)?,
                    repo,
                    revision,
                    variant,
                    limit,
                    between,
                    (
                        include.as_deref().unwrap_or_default(),
                        exclude.as_deref().unwrap_or_default(),
                    ),
                )?;
                let preview = self.present_for_drive(&drive, review)?;
                // Helper and recommendation plans also use Input::Hub but
                // depend on catalogue checks outside the ordinary picker.
                self.picker_review = true;
                return Ok(preview);
            }
            #[cfg(feature = "https")]
            Request::Helperdownload {
                drive,
                digest,
                limit,
                between,
            } => {
                let cx = self.connected_context(&drive)?;
                let review = DesktopReview::helper_download(cx, &digest, limit, between)?;
                return self.present_for_drive(&drive, review);
            }
            #[cfg(feature = "https")]
            Request::Recommend {
                repo,
                revision,
                target,
                limit,
                between,
            } => {
                let cx = match target {
                    Some(id) => Context::desktop(self.home.clone(), self.path(&id)?)?,
                    None => self.current()?,
                };
                let review = DesktopReview::recommendation(cx, repo, revision, limit, between)?;
                return self.present(review);
            }
            #[cfg(feature = "https")]
            Request::Alternative {
                url,
                sha256,
                repo,
                revision,
                path,
                limit,
                between,
            } => {
                let drive = self.selected.clone().ok_or(Fault::Missing)?;
                let review = DesktopReview::alternative(
                    self.connected_context(&drive)?,
                    url,
                    sha256,
                    Alternative {
                        repo,
                        revision,
                        path,
                    },
                    limit,
                    between,
                )?;
                return self.present_for_drive(&drive, review);
            }
            #[cfg(feature = "https")]
            Request::Direct {
                url,
                sha256,
                limit,
                between,
            } => {
                let review = DesktopReview::direct(self.current()?, url, sha256, limit, between)?;
                return self.present(review);
            }
            Request::Discover { kind, folder } => {
                let vault = self
                    .selected
                    .as_deref()
                    .map(|id| self.path(id))
                    .transpose()?;
                let found = discover_providers(
                    &self.home,
                    vault.as_deref(),
                    Some(&kind),
                    folder.as_deref(),
                )?;
                let response = json!(found);
                self.candidates = found.candidates;
                return Ok(response);
            }
            Request::Import { index } => {
                let i: usize = index.parse().map_err(|_| Fault::Invalid)?;
                let candidate = candidates.get(i).ok_or(Fault::Changed)?;
                let review = DesktopReview::import_candidate(self.current()?, candidate)?;
                return self.present(review);
            }
            Request::Drill { key, version } => {
                let snapshot = self
                    .current()?
                    .drill_snapshot(key.as_deref(), version.as_deref())?;
                let report = json!(snapshot.report());
                self.drill = Some(snapshot);
                return Ok(report);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Drillchat {
                drive,
                key,
                version,
            } => {
                if self.selected.as_deref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                let snapshot = drill.ok_or(Fault::Changed)?;
                self.connected_context(&drive)?;
                let measured = snapshot.test_chat_native(&drive, &key, version.as_deref())?;
                self.connected_context(&drive)?;
                let response = json!({"vault_id":drive,"report":measured.report()});
                self.drill = Some(measured);
                return Ok(response);
            }
            Request::Drillexport { folder } => {
                self.current()?;
                let snapshot = drill.ok_or(Fault::Changed)?;
                let review = snapshot.review(folder)?;
                let mut value = review.preview().clone();
                value
                    .as_object_mut()
                    .ok_or(Fault::Invalid)?
                    .insert("report".into(), json!(review.report()));
                self.export = Some(review);
                return Ok(value);
            }
            Request::Drillsave { hash } => {
                self.current()?;
                let review = export.ok_or(Fault::Changed)?;
                let folder = review
                    .preview()
                    .get("folder")
                    .cloned()
                    .ok_or(Fault::Invalid)?;
                review.approve(&hash)?;
                return Ok(json!({"saved":true,"folder":folder}));
            }
            Request::Helpers { drive } => {
                let report = self.connected_context(&drive)?.helper_preview()?;
                self.connected_context(&drive)?;
                return Ok(report);
            }
            Request::Helpercopies { drive, digest } => {
                let copies = self.connected_context(&drive)?.helper_copies(&digest)?;
                self.connected_context(&drive)?;
                return Ok(json!({"drive":drive,"digest":digest,"copies":copies}));
            }
            Request::Helperevidence {
                drive,
                folder,
                observer,
                digest,
                key,
                version,
            } => {
                let folder = PathBuf::from(folder);
                if !folder.is_absolute() {
                    return Err(Fault::Invalid);
                }
                let runtime = match (key.as_deref(), version.as_deref()) {
                    (None, None) => None,
                    (Some(key), Some(version)) => Some((key, version)),
                    _ => return Err(Fault::Invalid),
                };
                let report = self
                    .connected_context(&drive)?
                    .reviewed_helper(&folder, &observer, &digest, runtime)?;
                self.connected_context(&drive)?;
                return Ok(report);
            }
            Request::Compare {
                file,
                models,
                repeat,
                blind,
                judge,
                key,
                version,
            } => {
                let file = PathBuf::from(file);
                let models: Vec<String> =
                    serde_json::from_str(&models).map_err(|_| Fault::Invalid)?;
                // Only accept stable picker IDs. CLI name selectors are not desktop selections.
                if !file.is_absolute() || !models.iter().all(|id| picker_id(id)) {
                    return Err(Fault::Invalid);
                }
                let runtime = match (key.as_deref(), version.as_deref()) {
                    (None, None) => None,
                    (Some(key), Some(version)) => Some((key, version)),
                    _ => return Err(Fault::Invalid),
                };
                if let Some(id) = &judge
                    && (!cfg!(all(
                        target_os = "macos",
                        target_arch = "aarch64",
                        feature = "https"
                    )) || !picker_id(id)
                        || models.contains(id)
                        || self.selected.as_ref() == Some(id)
                        || runtime.is_none_or(|(k, v)| k.trim().is_empty() || v.trim().is_empty()))
                {
                    return Err(Fault::Invalid);
                }
                let count = repeat.parse::<u8>().map_err(|_| Fault::Invalid)?;
                if count.to_string() != repeat {
                    return Err(Fault::Invalid);
                }
                let blind = blind.parse::<bool>().map_err(|_| Fault::Invalid)?;
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                {
                    let drive = self.selected.as_deref().ok_or(Fault::Missing)?;
                    let (preview, pending) = DesktopComparison::prepare(
                        self.connected_context(drive)?,
                        drive,
                        &file,
                        &models,
                        count,
                        blind,
                        runtime,
                        judge.as_deref(),
                    )?;
                    self.connected_context(drive)?;
                    self.comparison = pending;
                    return Ok(preview);
                }
                #[cfg(not(all(
                    target_os = "macos",
                    target_arch = "aarch64",
                    feature = "https"
                )))]
                return self
                    .current()?
                    .comparison_preview(&file, &models, count, blind, runtime);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Request::Comparerun { drive, review } => {
                if !picker_id(&drive) || !picker_id(&review) || drive == review {
                    return Err(Fault::Invalid);
                }
                let pending = comparison.ok_or(Fault::Replay)?;
                if self.selected.as_deref() != Some(drive.as_str()) {
                    return Err(Fault::Changed);
                }
                self.connected_context(&drive)?;
                let stop = transfer_cancellation();
                let saved = pending.run(&drive, &review, &|| {
                    !stop.load(std::sync::atomic::Ordering::Acquire)
                })?;
                self.connected_context(&drive)?;
                return Ok(json!({"saved":saved}));
            }
            Request::Packexport { folder } => {
                return self.present(DesktopReview::pack_export(self.current()?, folder.into())?);
            }
            Request::Openpack { file } => {
                let pack = DesktopPack::open(&file)?;
                let displayed = json!(pack.pack());
                self.pack = Some(pack);
                return Ok(displayed);
            }
            #[cfg(feature = "https")]
            Request::Reviewpack { index } => {
                let pack = _opened.ok_or(Fault::Changed)?;
                let index = index
                    .map(|s| {
                        s.parse::<usize>()
                            .ok()
                            .filter(|n| n.to_string() == s)
                            .ok_or(Fault::Invalid)
                    })
                    .transpose()?;
                return self.present(pack.review(self.current()?, index)?);
            }
            #[cfg(feature = "https")]
            Request::Disclosure {
                drive,
                provider,
                inventory,
            } => {
                let inventory = inventory.parse::<bool>().map_err(|_| Fault::Invalid)?;
                let report = self
                    .connected_context(&drive)?
                    .desktop_disclosure(&provider, inventory)?;
                self.connected_context(&drive)?;
                if report.get("vault_id").and_then(Value::as_str) != Some(&drive) {
                    return Err(Fault::Changed);
                }
                return Ok(report);
            }
            #[cfg(target_os = "macos")]
            Request::Changeclient {
                drive,
                client,
                change,
            } => {
                let cx = self.connected_context(&drive)?;
                let review = ClientChange::review(cx, &client, &change)?;
                let plan = review.plan().clone();
                self.connected_context(&drive)?;
                if plan.get("vault_id").and_then(Value::as_str) != Some(&drive) {
                    return Err(Fault::Changed);
                }
                self.client_change = Some((drive, review));
                return Ok(plan);
            }
            #[cfg(target_os = "macos")]
            Request::Installclient {
                drive,
                client,
                inventory,
            } => {
                let context = self.connected_context(&drive)?;
                let inventory = inventory.parse::<bool>().map_err(|_| Fault::Invalid)?;
                let review = DesktopReview::install_client(context, &client, inventory)?;
                return self.present_for_drive(&drive, review);
            }
            Request::Approvals { offset } => {
                let raw = offset.as_deref().unwrap_or("0");
                let offset = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|n| n.to_string() == raw)
                    .ok_or(Fault::Invalid)?;
                return Review::list_approvals(self.home.clone(), offset);
            }
            Request::Approvalestimate { id } => {
                return Review::pending_estimate(self.home.clone(), &id);
            }
            Request::Declinereview { id } => {
                let review = Review::review_decline(self.home.clone(), &id)?;
                let response = json!({"summary":review.summary(),"binding":review.binding()});
                self.decline = Some((id, review));
                return Ok(response);
            }
            Request::Decline { id, binding, typed } => {
                let (expected, review) = decline.ok_or(Fault::Replay)?;
                if expected != id || review.binding() != binding {
                    return Err(Fault::Changed);
                }
                review.decline(&typed)?;
                return Ok(Value::Bool(true));
            }
            Request::Reports { offset } => {
                let page = offset
                    .parse::<usize>()
                    .ok()
                    .filter(|n| n.to_string() == offset)
                    .ok_or(Fault::Invalid)?;
                return ReportChange::list(self.home.clone(), page);
            }
            Request::Reportlocation { id, state } => {
                ReportChange::locate_in(self.home.clone(), &id, &state)?;
                return Ok(json!({"id":id,"state":state}));
            }
            Request::Reportreview { id, action } => {
                let change = ReportChange::review(self.home.clone(), &id, &action)?;
                let plan = change.preview().clone();
                self.report_change = Some(change);
                return Ok(plan);
            }
            Request::Reportapply { hash, confirmation } => {
                return report_change
                    .ok_or(Fault::Replay)?
                    .approve(&hash, &confirmation);
            }
            Request::Transferusage {} => return Review::transfer_usage(self.home.clone()),
            Request::Jobs { offset } => {
                let offset = offset
                    .as_deref()
                    .unwrap_or("0")
                    .parse::<usize>()
                    .map_err(|_| Fault::Invalid)?;
                return Review::list_jobs(self.home.clone(), offset);
            }
            Request::Job { plan } => {
                let status = Review::desktop_job(self.home.clone(), &plan)?;
                let field = |name| {
                    status
                        .get(name)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or(Fault::Damage)
                };
                self.job = Some((plan, field("caller")?, field("job_id")?));
                return Ok(status);
            }
            Request::Stopjob { confirmation } => {
                let (plan, caller, expected) = job.ok_or(Fault::Changed)?;
                if confirmation != expected {
                    return Err(Fault::Cancelled);
                }
                return Review::cancel_job(self.home.clone(), &plan, |current, id| {
                    if current != caller || id != expected {
                        return Err(Fault::Changed);
                    }
                    Ok(confirmation)
                });
            }
            Request::Sourcehistory {} => return Ok(json!(history(&self.home)?.notices)),
            Request::Sourcealerts {} => {
                let drive = self.selected.as_deref().ok_or(Fault::Missing)?;
                let state = self.connected_context(drive)?.desktop_source_alerts()?;
                self.connected_context(drive)?;
                if state.get("vault_id").and_then(Value::as_str) != Some(drive) {
                    return Err(Fault::Changed);
                }
                return Ok(state);
            }
            Request::Reviewalerts { enabled } => {
                let enable = match enabled.as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(Fault::Invalid),
                };
                let drive = self.selected.clone().ok_or(Fault::Missing)?;
                let review = DesktopReview::source_alerts(self.connected_context(&drive)?, enable)?;
                return self.present_for_drive(&drive, review);
            }
            Request::Drivehistory {
                drive,
                section,
                offset,
            } => {
                let start = offset.parse::<usize>().map_err(|_| Fault::Invalid)?;
                if start.to_string() != offset {
                    return Err(Fault::Invalid);
                }
                return desktop_history(&self.home, &drive, &section, start);
            }
            #[cfg(feature = "https")]
            Request::Checksources {} => {
                return self.present(DesktopReview::sources(self.current()?)?);
            }
            Request::Runtimeplan {
                drive,
                size,
                uses,
                priority,
                target,
                mode,
                version,
                key,
                selection,
                folder,
            } => {
                let broad = match priority.as_str() {
                    "backups" => false,
                    "models" => true,
                    _ => return Err(Fault::Invalid),
                };
                let from = match (mode.as_str(), folder) {
                    ("installed", None) => None,
                    ("folder", Some(path)) if std::path::Path::new(&path).is_absolute() => {
                        Some(path.into())
                    }
                    _ => return Err(Fault::Invalid),
                };
                if !picker_id(&drive) {
                    return Err(Fault::Invalid);
                }
                if self.selected.as_ref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                if target.as_ref() == Some(&drive) {
                    return Err(Fault::Invalid);
                }
                let context = self.connected_context(&drive)?;
                let destination = target
                    .as_deref()
                    .map(|id| {
                        self.connected_context(id)?;
                        self.path(id)
                    })
                    .transpose()?;
                let to = destination
                    .as_deref()
                    .map(|path| path.to_str().ok_or(Fault::Invalid))
                    .transpose()?;
                let (platform, all) = match selection.as_str() {
                    "standard" => (None, false),
                    "extended" => (None, true),
                    _ => (Some(selection), false),
                };
                let report = context.desktop_space_plan(
                    &size,
                    &uses,
                    broad,
                    to,
                    EngineRequest {
                        version,
                        key,
                        from,
                        target: platform,
                        all,
                    },
                )?;
                self.connected_context(&drive)?;
                if let Some(id) = target.as_deref() {
                    self.connected_context(id)?;
                }
                if report.volume.as_ref().map(|v| &v.vault_id) != target.as_ref()
                    || report.engine.is_none()
                    || report.engine_bytes.is_none()
                {
                    return Err(Fault::Changed);
                }
                return Ok(json!(report));
            }
            Request::Spaceplan {
                size,
                uses,
                priority,
                target,
            } => {
                let broad = match priority.as_str() {
                    "backups" => false,
                    "models" => true,
                    _ => return Err(Fault::Invalid),
                };
                let path = target.as_deref().map(|id| self.path(id)).transpose()?;
                let to = path
                    .as_deref()
                    .map(|p| p.to_str().ok_or(Fault::Invalid))
                    .transpose()?;
                return Ok(json!(
                    self.current()?
                        .space_plan_for(&size, &uses, broad, to, None)?
                ));
            }
            Request::Shrinkchildren { drive, model } => {
                let children = self
                    .active_model_context(&drive, &model)?
                    .desktop_shrink_children(&model)?;
                self.active_model_context(&drive, &model)?;
                return Ok(children);
            }
            Request::Sizereview(input) | Request::Convertreview(input) => {
                let MatrixRequest {
                    drive,
                    model,
                    version,
                    target,
                    key,
                    manifest,
                    model_sha256,
                    imatrix_sha256,
                    folder,
                    on,
                    context,
                } = input;
                let cx = self.active_model_context(&drive, &model)?;
                let selection = SizingSelection {
                    model: &model,
                    folder: &folder,
                    on: on.as_deref(),
                    context,
                    kit: KitSelection {
                        release: &version,
                        target: &target,
                        key: &key,
                    },
                    manifest: &manifest,
                    model_sha256: &model_sha256,
                    imatrix_sha256: &imatrix_sha256,
                };
                if converting {
                    let review = cx.review_conversion(selection)?;
                    self.connected_context(&drive)?;
                    let plan = review.plan();
                    if plan.sizing.drive != drive || plan.sizing.model != model {
                        return Err(Fault::Changed);
                    }
                    let value = json!(plan);
                    if plan.status == "ready" {
                        self.conversion = Some(review);
                    }
                    return Ok(value);
                }
                let review = cx.review_sizing(selection)?;
                self.connected_context(&drive)?;
                let plan = review.plan();
                if plan.drive != drive || plan.model != model {
                    return Err(Fault::Changed);
                }
                let value = json!(plan);
                if plan.status == "ready" {
                    self.sizing = Some(review);
                }
                return Ok(value);
            }
            Request::Convertapprove { drive, model, id } => {
                // This message may request the native sheet only. The
                // renderer cannot provide the confirmation or choose a path.
                let review = conversion.ok_or(Fault::Changed)?;
                self.active_model_context(&drive, &model)?;
                let p = &review.plan().sizing;
                if p.drive != drive || p.model != model || p.id != id {
                    return Err(Fault::Changed);
                }
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                {
                    let receipt = review.approve_native()?;
                    self.connected_context(&drive)?;
                    return Ok(receipt.map_or(Value::Bool(false), |r| json!(r)));
                }
                #[cfg(not(all(
                    target_os = "macos",
                    target_arch = "aarch64",
                    feature = "https"
                )))]
                return Err(Fault::Unsupported);
            }
            Request::Sizeapprove {
                drive,
                model,
                id,
                confirmation,
            } => {
                let review = sizing.ok_or(Fault::Changed)?;
                self.active_model_context(&drive, &model)?;
                let p = review.plan();
                if p.drive != drive || p.model != model || p.id != id || confirmation != id {
                    return Err(Fault::Changed);
                }
                #[cfg(feature = "https")]
                {
                    let stop = transfer_cancellation();
                    let result = review.approve(&confirmation, || {
                        stop.load(std::sync::atomic::Ordering::Acquire)
                    })?;
                    self.connected_context(&drive)?;
                    return Ok(json!(result));
                }
                #[cfg(not(feature = "https"))]
                return Err(Fault::Unsupported);
            }
            Request::Shrinkmatrix {
                model_sha256,
                imatrix_sha256,
                drive,
                model,
                folder,
                on,
                context,
            } => {
                let digest =
                    |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
                let expected = match (model_sha256.as_deref(), imatrix_sha256.as_deref()) {
                    (None, None) => None,
                    (Some(weights), Some(matrix)) if digest(weights) && digest(matrix) => {
                        Some((weights, matrix))
                    }
                    _ => return Err(Fault::Invalid),
                };
                let check = self
                    .active_model_context(&drive, &model)?
                    .desktop_shrink_matrix(
                        &model,
                        on.as_deref(),
                        context,
                        folder.as_ref(),
                        expected,
                    )?;
                self.active_model_context(&drive, &model)?;
                return Ok(json!(check));
            }
            Request::Shrinkfolder {
                drive,
                model,
                folder,
                on,
                context,
            } => {
                let check = self
                    .active_model_context(&drive, &model)?
                    .desktop_shrink_output(
                        &model,
                        on.as_deref(),
                        context,
                        ShrinkCandidate::Folder(&folder),
                    )?;
                self.active_model_context(&drive, &model)?;
                return Ok(json!(check));
            }
            Request::Shrinkderived {
                drive,
                model,
                child,
                on,
                context,
            } => {
                let check = self
                    .active_model_context(&drive, &model)?
                    .desktop_shrink_output(
                        &model,
                        on.as_deref(),
                        context,
                        ShrinkCandidate::Derived(&child),
                    )?;
                self.active_model_context(&drive, &model)?;
                return Ok(json!(check));
            }
            Request::Shrinktool {
                drive,
                model,
                tool,
                version,
                target,
                key,
                on,
                context,
            } => {
                let selection = KitSelection {
                    release: &version,
                    target: &target,
                    key: &key,
                };
                let selected = match tool.as_str() {
                    "conversion" => ShrinkTool::Conversion(selection),
                    "quantizer" => ShrinkTool::Quantizer(selection),
                    _ => return Err(Fault::Invalid),
                };
                let check = self
                    .active_model_context(&drive, &model)?
                    .desktop_shrink_tool(&model, on.as_deref(), context, selected)?;
                self.active_model_context(&drive, &model)?;
                return Ok(json!(check));
            }
            Request::Shrink { model, on, context } => {
                return Ok(json!(self.current()?.shrink_on(
                    &model,
                    on.as_deref(),
                    context
                )?));
            }
            Request::Fit { model, on, context } => {
                let cx = self.current()?;
                let report = cx.fit(model.as_deref(), on.as_deref(), context)?;
                return Ok(json!(report));
            }
            Request::Rememberfit {} => (self.current()?, Input::RememberFit),
            Request::Clearfit {} => (self.current()?, Input::ClearFit),
            Request::Undo {} => {
                let (review, mut view) = DesktopReview::undo(self.current()?)?;
                if matches!(review.plan().inverse, Some(Inverse::GatewayPort { .. })) {
                    view.as_object_mut()
                        .ok_or(Fault::Invalid)?
                        .insert("default_port".into(), json!(DEFAULT_PORT));
                } else if matches!(review.plan().inverse, Some(Inverse::GatewayIdle { .. })) {
                    view.as_object_mut()
                        .ok_or(Fault::Invalid)?
                        .insert("default_idle_minutes".into(), json!(DEFAULT_IDLE_MINUTES));
                }
                self.review = Some(review);
                return Ok(view);
            }
            Request::Preferences {} => {
                let view = self.current()?.desktop_settings()?;
                self.preferences = Some(view.clone());
                return Ok(view);
            }
            Request::Chathistory { choice } => {
                let enabled = match choice.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    "default" => None,
                    _ => return Err(Fault::Invalid),
                };
                return self.preference(Input::ChatHistory { enabled }, displayed);
            }
            Request::Gatewayport { choice } => {
                return self.preference(Context::port_input(&choice)?, displayed);
            }
            Request::Gatewayidle { choice } => {
                return self.preference(Context::idle_input(&choice)?, displayed);
            }
            Request::Specs { model } => return self.current()?.desktop_specs(&model),
            Request::Organize { revision, change } => {
                return self.current()?.organize(&revision, change);
            }
            Request::Cancel => return Ok(Value::Null),
            Request::Wish { repo } => (self.current()?, Input::Wish { repo }),
            Request::Updatewish { repo, replacement } => {
                (self.current()?, Input::UpdateWish { repo, replacement })
            }
            Request::Copies { model, count } => (
                self.current()?,
                Input::CopyGoal {
                    model,
                    copies: count
                        .map(|n| n.parse().map_err(|_| Fault::Invalid))
                        .transpose()?,
                },
            ),
            Request::Priority { model, level } => (
                self.current()?,
                Input::Priority {
                    model,
                    high: match level.as_str() {
                        "high" => true,
                        "normal" => false,
                        _ => return Err(Fault::Invalid),
                    },
                },
            ),
            Request::Remove { model } => (self.current()?, Input::Remove { model }),
            Request::Restore { model } => (self.current()?, Input::RestoreTrash { model }),
            Request::Discardrepair { job } => {
                return self.present(DesktopReview::purge(
                    self.current()?,
                    Input::DiscardRepair { job },
                )?);
            }
            Request::Exporttails { model, folder } => {
                return self.present(DesktopReview::export_tails(
                    self.current()?,
                    model,
                    folder.into(),
                )?);
            }
            Request::Discardtails { model } => {
                return self.present(DesktopReview::purge(
                    self.current()?,
                    Input::DiscardTails { model },
                )?);
            }
            Request::Finishdeletion { model } => {
                return self.present(DesktopReview::purge(
                    self.current()?,
                    Input::FinishDeletion { model },
                )?);
            }
            Request::Purge { model } => {
                return self.present(DesktopReview::purge(
                    self.current()?,
                    Input::EmptyTrash { model: Some(model) },
                )?);
            }
            Request::Defaultvault { choice } => {
                let cx = self.current()?;
                let input = cx.default_input(&choice)?;
                (cx, input)
            }
            Request::Trashvault { drive } => (
                Context::desktop(self.home.clone(), self.path(&drive)?)?,
                Input::TrashVault { vault: drive },
            ),
            Request::Restorevault { drive } => (
                self.registered(&drive)?,
                Input::RestoreVault { vault: drive },
            ),
            Request::Purgevault { drive } => {
                return self.present(DesktopReview::purge(
                    self.registered(&drive)?,
                    Input::PurgeVault { vault: drive },
                )?);
            }
            Request::Forget { drive } => (self.registered(&drive)?, Input::Forget { vault: drive }),
            Request::Savedchats => return saved_chats(&self.home),
            Request::Chatlocation { chat, digest } => {
                let (binding, _) = desktop_chat_binding(&self.home, &chat, &digest)?;
                return Ok(Value::String(binding));
            }
            Request::Removechat { chat, kind, digest } => {
                let plan = desktop_remove_chat_plan(&self.home, &chat, &kind, &digest)?;
                let review = json!(plan);
                self.chat_clear = Some(plan);
                return Ok(review);
            }
            Request::Clearchats => {
                let plan = desktop_clear_plan(&self.home)?;
                let review = json!(plan);
                self.chat_clear = Some(plan);
                return Ok(review);
            }
            Request::Approve { hash, confirmation } => {
                #[cfg(target_os = "macos")]
                if let Some((drive, review)) = client_change {
                    self.connected_context(&drive)?;
                    return review
                        .approve(&hash, confirmation.as_deref().ok_or(Fault::Restricted)?);
                }
                if let Some(review) = emergency {
                    return review.approve(&hash, confirmation.as_deref());
                }
                if let Some(plan) = chat {
                    if hash != plan.plan_hash {
                        return Err(Fault::Changed);
                    }
                    let grant =
                        Approval::permanent(&plan, confirmation.as_deref().ok_or(Fault::Invalid)?)?;
                    return clear_history(&self.home, &plan, grant);
                }
                let review = pending.ok_or(Fault::Replay)?;
                if matches!(review.plan().input, Input::Family { .. }) {
                    self.active_context(review.plan().vault_id.as_deref().ok_or(Fault::Changed)?)?;
                }
                if let Input::Adopt { model, .. } = &review.plan().input {
                    let id = review.plan().vault_id.as_deref().ok_or(Fault::Changed)?;
                    self.active_model_context(id, model)?;
                }
                if let Input::ImportOllama { model, .. } = &review.plan().input {
                    if !cfg!(feature = "https")
                        || env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
                    {
                        return Err(Fault::Offline);
                    }
                    let id = review.plan().vault_id.as_deref().ok_or(Fault::Changed)?;
                    self.active_model_context(id, model)?;
                }
                if matches!(
                    review.plan().input,
                    Input::Hub { .. }
                        | Input::Web {
                            alternative: Some(_),
                            ..
                        }
                        | Input::SourceAlerts { .. }
                        | Input::InstallClient { .. }
                        | Input::RemoveKit { .. }
                        | Input::AddKit
                        | Input::AddEngine { .. }
                        | Input::AddConversion { .. }
                        | Input::FetchEngine { .. }
                        | Input::ExportEngineRecovery { .. }
                        | Input::RepairEngine { .. }
                        | Input::RemoveEngine { .. }
                        | Input::CacheEngine { .. }
                ) {
                    let id = review.plan().vault_id.as_deref().ok_or(Fault::Changed)?;
                    self.connected_context(id)?;
                }
                let urls = review
                    .plan()
                    .pack_items
                    .iter()
                    .map(|item| item.source_url.clone())
                    .collect::<Vec<_>>();
                #[cfg(feature = "https")]
                let candidate = review.ollama_followup();
                // A stopped download can supply the next request's shortcut
                // metadata only. Never retain the approval or the review.
                #[cfg(feature = "https")]
                let hub = (picker_review
                    && confirmation.is_none()
                    && review.plan().plan_hash == hash
                    && matches!(
                        review.plan().input,
                        Input::Hub {
                            use_hf_token: false,
                            cached_token: false,
                            ..
                        }
                    ))
                .then(|| review.plan().clone());
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                let attempted = review.ollama_attempt(&hash, confirmation.as_deref());
                let output = review.approve_typed(&hash, confirmation.as_deref(), |e| {
                    if e.phase == "entry-sealed"
                        && let Some(url) = urls.get(self.sealed.len())
                    {
                        self.sealed.push(url.clone());
                    }
                    let message = translate(&e.message_key);
                    let _ = emit(&json!({"event":e,"message":message}));
                });
                #[cfg(feature = "https")]
                if matches!(&output, Err(Fault::Cancelled | Fault::Paused)) {
                    self.interrupted_hub = hub;
                }
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                if output.is_err()
                    && let Some(attempt) = attempted.filter(OllamaAttempt::live)
                {
                    self.interrupted_import = Some((std::time::Instant::now(), attempt));
                }
                let output = output?;
                #[cfg(feature = "https")]
                if let (Some(candidate), Some(model)) = (candidate, output.model_id.as_ref())
                    && output.ollama_tag == Some(format!("reliquary/{}", output.operation_id))
                {
                    let mut response = json!(output);
                    self.imported = Some((output.vault_id, model.clone(), candidate));
                    response
                        .as_object_mut()
                        .ok_or(Fault::Invalid)?
                        .insert("continuation".into(), json!(true));
                    return Ok(response);
                }
                return Ok(json!(output));
            }
            Request::Create { folder, name } => {
                if std::path::Path::new(&name).file_name() != Some(std::ffi::OsStr::new(&name)) {
                    return Err(Fault::Invalid);
                }
                (
                    Context::desktop(self.home.clone(), PathBuf::from(folder).join(&name))?,
                    Input::Create { name },
                )
            }
            Request::Register { folder } => (
                Context::desktop(self.home.clone(), folder.into())?,
                Input::Register,
            ),
            Request::Save { folder, name, mode } => {
                let kind = match mode.as_deref() {
                    None => "folder",
                    Some("chat") => "folder-chat",
                    Some(_) => return Err(Fault::Invalid),
                };
                (
                    self.current()?,
                    Input::Add {
                        name: name.map_or_else(|| archive_name(&folder), Ok)?,
                        source: folder,
                        kind: kind.into(),
                        item: None,
                    },
                )
            }
            Request::Adopt {
                drive,
                model,
                folder,
                expected,
            } => {
                let context = self.active_model_context(&drive, &model)?;
                let review = DesktopReview::adopt(context, model, folder.into(), expected)?;
                return self.present_for_drive(&drive, review);
            }
            Request::Verifyrecords { folder, expected } => {
                return verify_evidence_against(&folder, expected.as_deref());
            }
            Request::Vaultinspect(selection) => return selection.inspect(false),
            Request::Vaulttrial(selection) => return selection.inspect(true),
            Request::Inspectsealed {
                model,
                evidence,
                expected,
            } => {
                return independent_check(&model, &evidence, Some(&expected));
            }
            Request::Inspectdonors {
                model,
                evidence,
                expected,
                donors,
            } => {
                let from: Vec<String> =
                    serde_json::from_str(&donors).map_err(|_| Fault::Invalid)?;
                return independent_check_with_donors(&model, &evidence, &expected, &from);
            }
            Request::Testrecovery {
                model,
                evidence,
                expected,
                donors,
            } => {
                let from: Vec<String> =
                    serde_json::from_str(&donors).map_err(|_| Fault::Invalid)?;
                return independent_recovery_test(&model, &evidence, &expected, &from);
            }
            Request::Emergency {
                model,
                evidence,
                expected,
                folder,
                donors,
            } => {
                let from = serde_json::from_str(&donors).map_err(|_| Fault::Invalid)?;
                let review = DesktopEmergency::preview(
                    self.home.clone(),
                    model,
                    evidence,
                    expected,
                    folder.into(),
                    from,
                )?;
                let view = json!(review.plan());
                self.emergency = Some(review);
                return Ok(view);
            }
            Request::Evidence { folder, model } => {
                let review = DesktopReview::evidence(self.current()?, folder.into(), model)?;
                return self.present(review);
            }
            Request::Repair { model } => (self.current()?, Input::Check { model }),
            Request::Copyall { target } => (
                self.current()?,
                Input::CopyAll {
                    to: self
                        .path(&target)?
                        .into_os_string()
                        .into_string()
                        .map_err(|_| Fault::Invalid)?,
                },
            ),
            Request::Verifyall { target } => {
                self.path(&target)?;
                return Ok(json!(self.current()?.verify_backup(None, &target)?));
            }
            Request::Verifybackups {
                drive,
                model,
                targets,
            } => {
                let model = model.as_deref().filter(|id| !id.is_empty());
                let targets: Vec<String> =
                    serde_json::from_str(&targets).map_err(|_| Fault::Invalid)?;
                let mut distinct = std::collections::BTreeSet::from([&drive]);
                if !picker_id(&drive)
                    || model.is_some_and(|id| !picker_id(id))
                    || !(1..=8).contains(&targets.len())
                    || targets
                        .iter()
                        .any(|id| !picker_id(id) || !distinct.insert(id))
                {
                    return Err(Fault::Invalid);
                }
                if self.selected.as_deref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                // Keep the exact connected roots shown to the user. Even a
                // byte-identical replacement needs a new drive selection.
                let connected = || -> Result<Context> {
                    let source = self.connected_context(&drive)?;
                    for id in &targets {
                        self.connected_context(id)?;
                    }
                    Ok(source)
                };
                let report = connected()?.verify_backups(model, &targets)?;
                connected()?;
                if report.source_vault != drive {
                    return Err(Fault::Changed);
                }
                return Ok(json!(report));
            }
            Request::Copy {
                model,
                target,
                donor,
                donors,
            } => {
                let ids = if let Some(raw) = donors {
                    if donor.is_some() || !picker_id(&model) || !picker_id(&target) {
                        return Err(Fault::Invalid);
                    }
                    let ids: Vec<String> =
                        serde_json::from_str(&raw).map_err(|_| Fault::Invalid)?;
                    if !(1..=32).contains(&ids.len()) {
                        return Err(Fault::Invalid);
                    }
                    ids
                } else {
                    donor.into_iter().collect()
                };
                if !ids.is_empty() {
                    let source = self.selected.as_ref().ok_or(Fault::Missing)?;
                    let mut distinct = std::collections::BTreeSet::from([source, &target]);
                    if source == &target
                        || ids.iter().any(|id| !picker_id(id) || !distinct.insert(id))
                    {
                        return Err(Fault::Invalid);
                    }
                }
                let path = |id: String| {
                    self.path(&id)?
                        .into_os_string()
                        .into_string()
                        .map_err(|_| Fault::Invalid)
                };
                (
                    self.current()?,
                    Input::Copy {
                        model,
                        to: path(target)?,
                        from: ids.into_iter().map(path).collect::<Result<_>>()?,
                    },
                )
            }
            Request::Inspectall { drive } => {
                if self.selected.as_deref() != Some(&drive) {
                    return Err(Fault::Changed);
                }
                let report = self.connected_context(&drive)?.inspect_all()?;
                self.connected_context(&drive)?;
                let mut rows = Vec::new();
                for scan in report.checks {
                    if scan.vault_id != drive {
                        return Err(Fault::Changed);
                    }
                    let status = match scan.fault() {
                        None => "verified",
                        Some(Fault::UnknownIdentity) => "unconfirmed",
                        Some(Fault::Altered) => "altered",
                        Some(Fault::Damage | Fault::LongFiles) => "damaged",
                        Some(fault) => return Err(fault),
                    };
                    rows.push(json!({"model_id":scan.model.id,"content_id":scan.model.content_id,"status":status}));
                }
                return Ok(json!({"vault_id":drive,"checks":rows}));
            }
            Request::Inspect { model } => {
                let scan = self.current()?.inspect(&model)?;
                return Ok(json!({"scan":scan,"issue":scan.fault().map(|f|f.status().1)}));
            }
            Request::Verify { model, target } => {
                self.path(&target)?;
                return Ok(json!(self.current()?.verify_backup(Some(&model), &target)?));
            }
        };
        self.present(DesktopReview::prepare(cx, input)?)
    }
}
fn emit(value: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}
fn profile_home() -> io::Result<PathBuf> {
    env::var_os("RELIQUARY_HOME")
        .map(PathBuf::from)
        .map_or_else(default_home, Ok)
        .map_err(|_| io::ErrorKind::InvalidInput.into())
}

const LOCATION_LIMIT: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Location {
    id: String,
    state: String,
}
fn location_request(input: impl Read) -> io::Result<Location> {
    location_fields(input)
}

fn location_fields<T: serde::de::DeserializeOwned>(input: impl Read) -> io::Result<T> {
    let mut bytes = Vec::new();
    input
        .take(LOCATION_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    // Derived structs can also deserialize positional arrays. This protocol
    // permits exactly one object, terminated by EOF.
    if bytes.len() > LOCATION_LIMIT || bytes.trim_ascii_start().first() != Some(&b'{') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidInput.into())
}

// Recheck the reviewed save after native consent. Only this one-shot
// native pipe may receive the path. No transcript is returned.
pub fn chat_location() -> io::Result<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Chat {
        chat: String,
        digest: String,
    }
    let Chat { chat, digest } = location_fields(io::stdin().lock())?;
    let home = profile_home()?;
    let (binding, mut observed) =
        desktop_chat_binding(&home, &chat, &digest).map_err(|_| io::ErrorKind::InvalidData)?;
    let path = home.join("chat-history").join(format!("chat-{chat}.json"));
    let path = path.to_str().ok_or(io::ErrorKind::InvalidData)?;
    observed.insert("binding".into(), binding);
    observed.insert("path".into(), path.to_owned());
    let bytes = serde_json::to_vec(&observed)?;
    if bytes.len() > LOCATION_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    io::stdout().lock().write_all(&bytes)
}

// Only the native one-shot pipe receives a path. This is never invoked by
// Session::handle or by a renderer-supplied flag.
pub fn report_location() -> io::Result<()> {
    let Location { id, state } = location_request(io::stdin().lock())?;
    let path = ReportChange::locate_in(profile_home()?, &id, &state)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    let path = path.to_str().ok_or(io::ErrorKind::InvalidData)?;
    let bytes = serde_json::to_vec(&json!({"id":id,"state":state,"path":path}))?;
    if bytes.len() > LOCATION_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut out = io::stdout().lock();
    out.write_all(&bytes)?;
    out.flush()
}

pub fn run() -> io::Result<()> {
    let home = profile_home()?;
    let mut session = Session {
        home,
        drives: vec![],
        selected: None,
        review: None,
        #[cfg(feature = "https")]
        picker_review: false,
        #[cfg(feature = "https")]
        interrupted_hub: None,
        #[cfg(target_os = "macos")]
        client_change: None,
        decline: None,
        report_change: None,
        drill: None,
        export: None,
        sizing: None,
        conversion: None,
        emergency: None,
        preferences: None,
        job: None,
        pack: None,
        sealed: vec![],
        chat_clear: None,
        candidates: Vec::new(),
        #[cfg(feature = "https")]
        inquiry: None,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        interrupted_import: None,
        #[cfg(feature = "https")]
        imported: None,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        vault_chat: None,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        conversation: None,
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        comparison: None,
    };
    #[cfg(feature = "https")]
    signal_hook::flag::register(signal_hook::consts::SIGUSR1, transfer_cancellation())?;
    let mut input = io::stdin().lock();
    loop {
        #[cfg(feature = "https")]
        transfer_cancellation().store(false, std::sync::atomic::Ordering::SeqCst);
        let mut line = Vec::new();
        if input.by_ref().take(65536).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        session.sealed.clear();
        let response = match serde_json::from_slice(&line) {
            Ok(request) => session.handle(request),
            Err(_) => {
                session.review = None;
                #[cfg(target_os = "macos")]
                {
                    session.client_change = None;
                }
                session.decline = None;
                session.report_change = None;
                session.drill = None;
                session.export = None;
                session.sizing = None;
                session.conversion = None;
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                {
                    session.interrupted_import = None;
                }
                session.candidates.clear();
                #[cfg(feature = "https")]
                {
                    session.picker_review = false;
                    session.interrupted_hub = None;
                    session.inquiry = None;
                    session.imported = None;
                }
                #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
                {
                    session.vault_chat = None;
                    session.conversation = None;
                    session.comparison = None;
                }
                session.emergency = None;
                session.preferences = None;
                session.job = None;
                session.pack = None;
                session.chat_clear = None;
                Err(Fault::Invalid)
            }
        };
        emit(&match response {
            Ok(v) => json!({"result":v}),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
            Err(e) if session.interrupted_import.is_some() => {
                json!({"error":e.status().1,"recoverable":true})
            }
            Err(e) if !session.sealed.is_empty() => json!({
                "error": e.status().1, "sealed": session.sealed,
            }),
            Err(
                e @ Fault::SpaceShortfall {
                    needed_bytes,
                    free_bytes,
                },
            ) => json!({
                "error":e.status().1, "needed_bytes":needed_bytes, "free_bytes":free_bytes,
                "shortfall_bytes":needed_bytes.saturating_sub(free_bytes)
            }),
            Err(Fault::ContextExceeded(limit)) => json!({
                "error":Fault::Invalid.status().1, "context_exceeded":limit
            }),
            Err(Fault::RepairDeficit(windows)) => json!({
                "error":Fault::Damage.status().1,
                "deficit":windows.iter().map(|row| row.blocks).sum::<u64>(),
                "deficit_windows":windows
            }),
            Err(e) => json!({"error":e.status().1}),
        })?;
    }
}

#[test]
fn location_requires_one_bounded_named_object() -> io::Result<()> {
    let bytes = br#"{"id":"token","state":"saved"}"#;
    let request = location_request(bytes.as_slice())?;
    assert_eq!(
        (request.id.as_str(), request.state.as_str()),
        ("token", "saved")
    );
    for input in [
        r#"["token","saved"]"#,
        r#"{"id":"token","state":"saved","path":"/tmp"}"#,
        r#"{"id":"token","id":"other","state":"saved"}"#,
        r#"{"id":"token","state":null}"#,
        r#"{"id":"token","state":"saved"} {}"#,
        r#"{"op":"reportlocation","id":"token","state":"saved"}"#,
    ] {
        assert!(location_request(input.as_bytes()).is_err());
    }
    let mut padded = bytes.to_vec();
    padded.resize(LOCATION_LIMIT, b' ');
    location_request(padded.as_slice())?;
    padded.push(b' ');
    assert!(location_request(padded.as_slice()).is_err());
    Ok(())
}

#[cfg(feature = "https")]
#[test]
fn family_requests_accept_only_catalogue_selectors() {
    let drive = uuid::Uuid::now_v7().to_string();
    let info = json!({"op":"familyinfo","alias":"qwen"});
    let review = json!({"op":"reviewfamily","drive":drive,"alias":"qwen","variant":"both"});
    for request in [info, review] {
        assert!(serde_json::from_value::<Request>(request.clone()).is_ok());
        for field in [
            "repo",
            "revision",
            "use_hf_token",
            "cached_token",
            "include",
            "files",
        ] {
            let mut altered = request.clone();
            altered[field] = json!(true);
            assert!(serde_json::from_value::<Request>(altered).is_err());
        }
    }
    assert!(
        serde_json::from_value::<Request>(json!({
            "op":"reviewfamily","alias":"qwen","variant":"chat"
        }))
        .is_err()
    );
}
