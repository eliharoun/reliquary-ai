use super::*;
#[cfg(feature = "https")]
mod alternative;
#[cfg(feature = "https")]
pub(super) use alternative::AlternateArchive;
mod drive_history;
pub use drive_history::desktop_history;
mod emergency;
pub use emergency::DesktopEmergency;
mod conversion_add;
mod engine_add;
mod engine_repair_local;
mod engines;
#[cfg(feature = "https")]
mod fetch;
#[cfg(feature = "https")]
mod hub_shortcut;
pub(super) use engines::ENGINE_LIMIT;
mod kits;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use ollama_import::OllamaAttempt;
mod ollama_import;
mod packs;
pub use packs::DesktopPack;

/// Only the worker owns this pair. The view cannot supply a plan or caller.
pub struct DesktopReview {
    context: Context,
    plan: Plan,
}

impl Catalogue {
    /// The gallery needs only the saved state for the selected vault.
    pub fn capacity_saved(&self, vault: &str) -> bool {
        self.capacity.contains_key(vault)
    }
}

impl Context {
    pub fn desktop(home: PathBuf, vault: PathBuf) -> Result<Self> {
        let mut cx = Self::new(home, vault, true)?;
        cx.caller = "desktop".into();
        Ok(cx)
    }

    fn undo_model(
        &self,
        plan: &Plan,
        vault: &Vault,
        catalogue: &Catalogue,
    ) -> Result<Option<Model>> {
        let scope = vault.id.to_string();
        if plan.vault_id.as_ref() != Some(&scope)
            || catalogue.inverse.get(&scope) != plan.inverse.as_ref()
        {
            return Err(Fault::Changed);
        }
        let (dir, model, baseline) = match &plan.inverse {
            Some(
                inverse @ (Inverse::Added { model, .. }
                | Inverse::Priority { model, .. }
                | Inverse::CopyGoal { model, .. }),
            ) => {
                let (source, dir, active, check) = self.scan(model)?;
                let same_record = match inverse {
                    Inverse::Added { record, .. } => *record == check.pin.record,
                    Inverse::Priority { content, .. } | Inverse::CopyGoal { content, .. } => {
                        *content == active.content_id
                    }
                    _ => false,
                };
                if source.root.identity() != vault.root.identity()
                    || !same_record
                    || active.id != *model
                    || !active.confirmed
                    || !check.intact()
                {
                    return Err(Fault::Changed);
                }
                let baseline = digest(&(&active, &check.observation))?;
                (dir, active, baseline)
            }
            None => {
                // Undo restores the last eligible removal, skipping copies
                // already moved to trash by undoing an addition.
                let item = catalogue
                    .trash
                    .iter()
                    .rev()
                    .find(|item| item.vault == scope && !item.from_add)
                    .ok_or(Fault::Changed)?;
                let dir = vault.trash.child(&item.leaf)?;
                let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
                let actual = info(&dir, vault, Some(&local), item.original.location.clone())?;
                if !actual.confirmed || actual != item.original {
                    return Err(Fault::Changed);
                }
                (dir, actual, digest(item)?)
            }
            Some(
                Inverse::ChatHistory { .. }
                | Inverse::GatewayPort { .. }
                | Inverse::GatewayIdle { .. }
                | Inverse::DefaultVault { .. },
            ) => return Ok(None),
        };
        if (plan.device, plan.directory) != (dir.identity().device, dir.identity().inode)
            || plan.baseline != digest(&(baseline, catalogue))?
        {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        Ok(Some(model))
    }
}

impl DesktopReview {
    pub fn source_alerts(mut context: Context, enabled: bool) -> Result<Self> {
        let (selection, input) = wishes::Alerts::select(&context, enabled)?;
        context.desktop_alerts = Some(Box::new(selection));
        let plan = context.plan(input)?;
        if !plan.is_desktop_source_alerts() {
            return Err(Fault::Restricted);
        }
        context
            .desktop_alerts
            .as_ref()
            .ok_or(Fault::Restricted)?
            .verify(&context, &plan.input)?;
        Ok(Self { context, plan })
    }

    pub fn undo(context: Context) -> Result<(Self, serde_json::Value)> {
        if context.caller != "desktop" || !context.offline || context.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let profile = Profile::capture(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let catalogue = context.catalogue()?;
        let plan = context.plan(Input::Undo)?;
        if !plan.is_desktop_undo() {
            return Err(Fault::Restricted);
        }
        let model = context.undo_model(&plan, &vault, &catalogue)?;
        if digest(&catalogue)? != digest(&context.catalogue()?)? {
            return Err(Fault::Changed);
        }
        generation.verify().map_err(|_| Fault::Changed)?;
        profile.verify(&context, &plan.private_context)?;
        let view = serde_json::json!({
            "plan_id": plan.plan_id, "plan_hash": plan.plan_hash, "vault_id": plan.vault_id,
            "expires_at": plan.expires_at, "trust_change": plan.trust_change,
            "inverse": plan.inverse.as_ref().map_or_else(|| serde_json::json!({"kind":"restore"}), |i| serde_json::json!(i)),
            "model": model.map(|m| serde_json::json!({"id":m.id, "name":m.name, "total_bytes":m.total_bytes})),
        });
        Ok((Self { context, plan }, view))
    }

    pub fn preference(
        context: Context,
        input: Input,
        expected: &serde_json::Value,
    ) -> Result<Self> {
        if !matches!(
            input,
            Input::ChatHistory { .. } | Input::GatewayPort { .. } | Input::GatewayIdle { .. }
        ) {
            return Err(Fault::Restricted);
        }
        if &context.desktop_settings()? != expected {
            return Err(Fault::Changed);
        }
        let plan = context.plan(input)?;
        if !plan.is_desktop_preference() {
            return Err(Fault::Restricted);
        }
        context.verify_preference_view(&plan, expected)?;
        Ok(Self { context, plan })
    }

    pub fn prepare(context: Context, input: Input) -> Result<Self> {
        let allowed = match &input {
            Input::TrashVault { .. }
            | Input::RestoreVault { .. }
            | Input::Forget { .. }
            | Input::Wish { .. }
            | Input::UpdateWish { .. }
            | Input::CopyGoal { .. }
            | Input::Priority { .. }
            | Input::DefaultVault { .. }
            | Input::RememberFit
            | Input::ClearFit
            | Input::Remove { .. }
            | Input::RestoreTrash { .. }
            | Input::Create { .. }
            | Input::Register
            | Input::Check { .. }
            | Input::CopyAll { .. }
            | Input::Copy { .. } => true,
            Input::Add {
                kind, item: None, ..
            } => matches!(kind.as_str(), "folder" | "folder-chat"),
            _ => false,
        };
        if !allowed || context.caller != "desktop" || !context.offline || context.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let plan = context.plan(input)?;
        // Recovery onto a spare may only create a new copy. The normal
        // backup path has separate reviews for repair and reconciliation.
        if matches!(&plan.input, Input::Copy { from, .. } if !from.is_empty())
            && !matches!(
                plan.backup.as_ref().map(|b| &b.mode),
                Some(CopyMode::Create)
            )
        {
            return Err(Fault::Changed);
        }
        if plan.network
            || plan.execution
            || plan.disclosure
            || plan.trust_change
            || plan.permanent
            || !plan.deletions.is_empty()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
    // Local disclosure requires its own destination-bound approval. Never
    // accept an export through the ordinary save/copy review path.
    pub fn evidence(context: Context, parent: PathBuf, model: String) -> Result<Self> {
        if context.caller != "desktop" || !context.offline || context.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let id = records::id(&model).map_err(|_| Fault::Invalid)?;
        let to = parent
            .join(format!("recovery-{id}-{}", Uuid::now_v7()))
            .into_os_string()
            .into_string()
            .map_err(|_| Fault::Invalid)?;
        let plan = context.plan(Input::Export {
            model,
            to,
            index: true,
        })?;
        Ok(Self { context, plan })
    }

    /// Install only the built-in look adapter. No program or configuration
    /// path, argument list or caller identity comes from the web view.
    #[cfg(target_os = "macos")]
    pub fn install_client(mut context: Context, client: &str, inventory: bool) -> Result<Self> {
        if !context.offline_desktop() || context.desktop_install.is_some() {
            return Err(Fault::Restricted);
        }
        let registration = Client::parse(client)?.registration(inventory);
        context.desktop_install = Some(Box::new(clients::DesktopInstall::select(
            &context,
            &registration,
        )?));
        let plan = context.plan(Input::InstallClient { registration })?;
        plan.desktop_install_phrase()?;
        Ok(Self { context, plan })
    }

    /// Restore one local pin from an independently identified export.
    pub fn adopt(
        mut context: Context,
        model: String,
        evidence: PathBuf,
        identity_sha256: String,
    ) -> Result<Self> {
        if !context.offline_desktop() || context.desktop_adoption.is_some() {
            return Err(Fault::Restricted);
        }
        let input = Input::Adopt {
            initialize: false,
            model,
            evidence: evidence
                .into_os_string()
                .into_string()
                .map_err(|_| Fault::Invalid)?,
            identity_sha256,
        };
        context.desktop_adoption = Some(Box::new(input.clone()));
        let plan = context.plan(input)?;
        if !plan.is_desktop_adoption() {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }

    pub fn export_tails(context: Context, model: String, folder: PathBuf) -> Result<Self> {
        if !context.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let id = records::id(&model).map_err(|_| Fault::Invalid)?;
        let to = folder
            .join(format!("extra-{id}"))
            .into_os_string()
            .into_string()
            .map_err(|_| Fault::Invalid)?;
        let plan = context.plan(Input::ExportTails { model, to })?;
        if !plan.is_desktop_tails() {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }

    pub fn purge(context: Context, input: Input) -> Result<Self> {
        if context.caller != "desktop"
            || !context.offline
            || context.kit.is_some()
            || !matches!(
                input,
                Input::PurgeVault { .. }
                    | Input::EmptyTrash { model: Some(_) }
                    | Input::FinishDeletion { .. }
                    | Input::DiscardTails { .. }
                    | Input::DiscardRepair { .. }
            )
        {
            return Err(Fault::Restricted);
        }
        let plan = context.plan(input)?;
        if !plan.permanent
            || plan.network
            || plan.execution
            || plan.disclosure
            || plan.trust_change
            || matches!(&plan.input, Input::DiscardTails {model} if plan.confirmation()? != model)
            || matches!(&plan.input, Input::DiscardRepair {job} | Input::FinishDeletion { model: job } if plan.confirmation()? != job)
            || matches!(&plan.input,Input::EmptyTrash{model:Some(m)} if plan.deletions.len()!=1 || plan.confirmation()?!=m)
        {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
    // Keep this entry point separate from local reviews. Construct the
    // anonymous request here, never accept a serialized plan from WebKit.
    #[cfg(feature = "https")]
    fn online(mut context: Context) -> Result<Context> {
        if context.caller != "desktop"
            || !context.offline
            || context.kit.is_some()
            || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
        {
            return Err(Fault::Restricted);
        }
        context.offline = false;
        Ok(context)
    }

    #[cfg(feature = "https")]
    pub fn hub(
        context: Context,
        repo: String,
        revision: String,
        variant: String,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Self> {
        Self::filtered_hub(context, repo, revision, variant, limit, between, ("", ""))
    }

    #[cfg(feature = "https")]
    pub fn filtered_hub(
        context: Context,
        repo: String,
        revision: String,
        variant: String,
        limit: Option<String>,
        between: Option<String>,
        (include, exclude): (&str, &str),
    ) -> Result<Self> {
        let include = crate::remote::desktop_patterns(include)?;
        let exclude = crate::remote::desktop_patterns(exclude)?;
        if !rlq_source::hub::valid_repo(&repo)
            || !crate::catalogue::hex(&revision, 40)
            || variant.is_empty()
            || variant.len() > 4096
        {
            return Err(Fault::Invalid);
        }
        let context = Self::online(context)?;
        let plan = context.plan(Input::Hub {
            name: crate::archive_name(&repo)?,
            repo,
            revision,
            variant: Some(variant),
            use_hf_token: false,
            cached_token: false,
            include,
            exclude,
            expected: vec![],
            limit,
            between,
        })?;
        if plan.remote.as_ref().is_none_or(
            |r| !matches!(&plan.input, Input::Hub {revision,..} if revision == &r.revision),
        ) {
            return Err(Fault::Changed);
        }
        Self::checked(context, plan)
    }

    /// Only a bundled digest can select the repository and filename. Companion
    /// metadata remains part of the exact Hub plan rechecked on approval.
    #[cfg(feature = "https")]
    pub fn helper_download(
        context: Context,
        digest: &str,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct Candidate {
            repo: String,
            revision: String,
            path: String,
            weight_bytes: u64,
            sha256: String,
            licence: String,
        }
        #[derive(serde::Deserialize)]
        struct Catalog {
            version: u8,
            candidates: Vec<Candidate>,
        }
        let catalog: Catalog =
            serde_json::from_slice(include_bytes!("../../../../data/helpers.json"))
                .map_err(|_| Fault::Invalid)?;
        let mut matches = catalog
            .candidates
            .into_iter()
            .filter(|c| c.sha256 == digest);
        let c = matches.next().ok_or(Fault::Invalid)?;
        if catalog.version != 1 || matches.next().is_some() || !crate::catalogue::hex(digest, 64) {
            return Err(Fault::Invalid);
        }
        let review = Self::hub(
            context,
            c.repo.clone(),
            c.revision.clone(),
            c.path.clone(),
            limit,
            between,
        )?;
        let plan = review.plan.remote.as_ref().ok_or(Fault::Changed)?;
        let mut weights = plan.selected.iter().filter(|file| file.role == "weights");
        let file = weights.next().ok_or(Fault::Changed)?;
        if weights.next().is_some()
            || file.path != c.path
            || file.size != c.weight_bytes
            || file.algorithm != "sha256"
            || file.hash != digest
            || plan.variant != "gguf"
            || plan.licence.as_deref() != Some(c.licence.as_str())
            || plan.source_url != format!("https://huggingface.co/{}/tree/{}", c.repo, c.revision)
            || c.repo
                .split_once('/')
                .is_none_or(|(owner, _)| owner != plan.uploader)
        {
            return Err(Fault::Changed);
        }
        // Preserve any additional companion pins in the bundled model guide.
        for entry in crate::catalogue::Guide::load()?.models {
            if entry.repo == c.repo && entry.revision == c.revision {
                entry.verify_recommendation(plan)?;
            }
        }
        Ok(review)
    }

    #[cfg(feature = "https")]
    pub fn sources(context: Context) -> Result<Self> {
        // Resolve the complete scope locally. The UI may neither supply a
        // repository nor enable a recurring check with this review.
        let context = Self::online(context)?;
        let targets = context.source_targets()?;
        let plan = context.plan(Input::Sources { targets })?;
        if !plan.is_desktop_source_check() {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }

    #[cfg(feature = "https")]
    pub fn recommendation(
        context: Context,
        repo: String,
        revision: String,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Self> {
        let entry = crate::catalogue::Guide::recommendation(&repo, &revision)?;
        let input = entry.recommended_request(limit, between)?;
        let context = Self::online(context)?;
        let plan = context.plan(input)?;
        entry.verify_recommendation(plan.remote.as_ref().ok_or(Fault::Changed)?)?;
        // The standard Hub approval re-resolves and compares the entire
        // reviewed RemotePlan again before any payload is requested.
        Self::checked(context, plan)
    }

    #[cfg(feature = "https")]
    pub fn direct(
        context: Context,
        url: String,
        sha256: Option<String>,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Self> {
        let mut context = Self::online(context)?;
        let input = context.web_input(url, None, sha256, None, limit, between)?;
        let plan = context.plan(input)?;
        Self::checked(context, plan)
    }

    pub fn import_candidate(mut context: Context, candidate: &LocalCandidate) -> Result<Self> {
        if context.caller != "desktop"
            || !context.offline
            || context.kit.is_some()
            || !matches!(
                candidate.source.as_str(),
                "ollama" | "lmstudio" | "hf_cache"
            )
        {
            return Err(Fault::Restricted);
        }
        let selected = candidate.checked_folder()?;
        context.desktop_candidate = Some(candidate.discovery.clone());
        let plan = context.plan(Input::Add {
            name: crate::archive_name(candidate.item.as_ref().unwrap_or(&candidate.folder))?,
            source: candidate.folder.clone(),
            kind: candidate.source.clone(),
            item: candidate.item.clone(),
        })?;
        if candidate.checked_folder()?.identity() != selected.identity() {
            return Err(Fault::Changed);
        }
        Self::checked(context, plan)
    }

    fn checked(context: Context, plan: Plan) -> Result<Self> {
        if context.offline != plan.offline
            || plan.network == context.offline
            || plan.permanent
            || plan.execution
            || plan.disclosure
            || plan.trust_change
            || !plan.deletions.is_empty()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Consume even a rejected approval. Dropping a review has no side effects.
    pub fn approve(self, displayed_hash: &str, events: impl FnMut(Event)) -> Result<Output> {
        self.approve_typed(displayed_hash, None, events)
    }
    pub fn approve_typed(
        self,
        displayed_hash: &str,
        typed: Option<&str>,
        events: impl FnMut(Event),
    ) -> Result<Output> {
        let p = &self.plan;
        if p.caller != "desktop" || p.plan_hash != displayed_hash {
            return Err(Fault::Changed);
        }
        let approval = match typed {
            #[cfg(feature = "https")]
            None if matches!(
                p.input,
                Input::Web {
                    alternative: Some(_),
                    ..
                }
            ) =>
            {
                self.alternative_approval()?
            }
            None if matches!(p.input, Input::SourceAlerts { .. }) => {
                Approval::desktop_source_alerts(p)?
            }
            #[cfg(target_os = "macos")]
            confirmation if matches!(p.input, Input::InstallClient { .. }) => {
                Approval::desktop_install(p, confirmation)?
            }
            confirmation if matches!(p.input, Input::Adopt { .. }) => {
                Approval::desktop_adoption(p, confirmation)?
            }
            confirmation if matches!(p.input, Input::ImportOllama { .. }) => {
                Approval::desktop_ollama(p, confirmation)?
            }
            confirmation
                if matches!(
                    p.input,
                    Input::AddEngine { .. }
                        | Input::AddConversion { .. }
                        | Input::FetchEngine { .. }
                        | Input::ExportEngineRecovery { .. }
                        | Input::RepairEngine { .. }
                        | Input::CacheEngine { clear: false, .. }
                ) =>
            {
                Approval::desktop_engine(p, confirmation)?
            }
            confirmation if p.input == Input::AddKit => {
                self.context.check_kit_plan(p)?;
                Approval::desktop_kit(p, confirmation)?
            }
            confirmation if p.input == Input::Undo => Approval::desktop_undo(p, confirmation)?,
            confirmation
                if matches!(
                    p.input,
                    Input::ChatHistory { .. }
                        | Input::GatewayPort { .. }
                        | Input::GatewayIdle { .. }
                ) =>
            {
                Approval::desktop_preference(p, confirmation)?
            }
            Some(destination) if matches!(p.input, Input::PackExport { .. }) => {
                Approval::desktop_pack_export(p, destination)?
            }
            Some(destination) if matches!(p.input, Input::Export { .. }) => {
                Approval::desktop_export(p, destination)?
            }
            Some(destination) if matches!(p.input, Input::ExportTails { .. }) => {
                Approval::desktop_tails(p, destination)?
            }
            Some(text)
                if matches!(
                    p.input,
                    Input::PurgeVault { .. }
                        | Input::RemoveKit { .. }
                        | Input::RemoveEngine { .. }
                        | Input::CacheEngine { clear: true, .. }
                        | Input::EmptyTrash { model: Some(_) }
                        | Input::FinishDeletion { .. }
                        | Input::DiscardTails { .. }
                        | Input::DiscardRepair { .. }
                ) =>
            {
                Approval::permanent(p, text)?
            }
            Some(_) => return Err(Fault::Invalid),
            #[cfg(feature = "https")]
            None if matches!(p.input, Input::Sources { .. }) => Approval::desktop_sources(p)?,
            None => Approval::desktop(p)?,
        };
        let apply = || {
            self.context
                .apply_guarded(&p.input, p, approval, events, |_| Ok(()), &|_| Ok(()))
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
        if p.is_desktop_ollama() {
            // Cover preflight, staging, supervision and receipt delivery with
            // one owner. A stopped import may leave provider data.
            let owner =
                rlq_engine::supervision::GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
            return rlq_source::local_chat::while_owned(move || owner.live(), apply).map_err(
                |error| match error {
                    rlq_source::Error::Cancelled => Fault::Cancelled,
                    _ => Fault::Restricted,
                },
            )?;
        }
        apply()
    }
}

#[test]
fn preview_rejects_other_principals_and_effects_before_planning() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let home = root.join(Uuid::now_v7().to_string());
    let drive = root.join(Uuid::now_v7().to_string());
    #[cfg(feature = "https")]
    {
        let cli = Context::new(home.clone(), drive.clone(), true)?;
        assert!(matches!(
            DesktopReview::sources(cli),
            Err(Fault::Restricted)
        ));
        let entry = crate::catalogue::Guide::load()?
            .models
            .pop()
            .ok_or(Fault::Invalid)?;
        let cli = Context::new(home.clone(), drive.clone(), true)?;
        assert!(matches!(
            DesktopReview::recommendation(cli, entry.repo, entry.revision, None, None),
            Err(Fault::Restricted)
        ));
    }
    let cli = Context::new(home.clone(), drive.clone(), true)?;
    assert_eq!(cli.desktop_settings(), Err(Fault::Restricted));
    let mut online = Context::desktop(home.clone(), drive.clone())?;
    online.offline = false;
    assert_eq!(online.desktop_settings(), Err(Fault::Restricted));
    assert!(matches!(
        DesktopReview::preference(
            online,
            Input::GatewayPort { port: None },
            &serde_json::Value::Null
        ),
        Err(Fault::Restricted)
    ));
    let desktop = Context::desktop(home.clone(), drive.clone())?;
    assert!(matches!(
        DesktopReview::preference(desktop, Input::ClearHistory, &serde_json::Value::Null),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::prepare(cli, Input::Register),
        Err(Fault::Restricted)
    ));
    for input in [
        Input::Export {
            model: "x".into(),
            to: "x".into(),
            index: true,
        },
        Input::ClearHistory,
        Input::ExportTails {
            model: Uuid::now_v7().to_string(),
            to: "forged".into(),
        },
        Input::DiscardTails {
            model: Uuid::now_v7().to_string(),
        },
        Input::FinishDeletion {
            model: Uuid::now_v7().to_string(),
        },
        Input::Undo,
        Input::ChatHistory {
            enabled: Some(true),
        },
        Input::GatewayPort { port: Some(8080) },
        Input::GatewayIdle { minutes: Some(30) },
        Input::Sources { targets: vec![] },
        Input::Destroy { model: "x".into() },
        Input::Add {
            name: "x".into(),
            source: "x".into(),
            kind: "ollama".into(),
            item: None,
        },
    ] {
        let desktop = Context::desktop(home.clone(), drive.clone())?;
        assert!(matches!(
            DesktopReview::prepare(desktop, input),
            Err(Fault::Restricted)
        ));
    }
    assert!(!home.exists() && !drive.exists());
    Ok(())
}

#[cfg(test)]
fn desktop_fixture() -> Result<PathBuf> {
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    Directory::absolute(&temp)?.mkdir(&name)?;
    let root = temp.join(name);
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let create = DesktopReview::prepare(
        desktop()?,
        Input::Create {
            name: "Travel".into(),
        },
    )?;
    let hash = create.plan().plan_hash.clone();
    create.approve(&hash, |_| {})?;
    Ok(root)
}

#[cfg(target_os = "macos")]
#[test]
fn desktop_client_install_requires_exact_offline_selection() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let mut online = desktop()?;
    online.offline = false;
    for context in [cli, online] {
        assert!(matches!(
            DesktopReview::install_client(context, "codex", false),
            Err(Fault::Restricted)
        ));
    }
    assert!(matches!(
        DesktopReview::install_client(desktop()?, "claude", false),
        Err(Fault::Invalid)
    ));
    let registration = Client::Codex.registration(false);
    let input = Input::InstallClient {
        registration: registration.clone(),
    };
    assert!(matches!(
        desktop()?.plan(input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::prepare(desktop()?, input),
        Err(Fault::Restricted)
    ));
    // No test here should read a real client profile even on a pinned build.
    if option_env!("RLQ_CLIENT_PROGRAM_SHA256").is_none() {
        assert!(matches!(
            DesktopReview::install_client(desktop()?, "codex", false),
            Err(Fault::Unsupported)
        ));
    }
    let mut context = desktop()?;
    context.desktop_install = Some(Box::new(clients::DesktopInstall::select(
        &context,
        &registration,
    )?));
    assert!(matches!(
        context.install_review(&Client::Codex.registration(true)),
        Err(Fault::Restricted)
    ));
    drop(context.open()?.writer(Uuid::now_v7())?);
    assert!(matches!(
        context.install_review(&registration),
        Err(Fault::Changed)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[cfg(target_os = "macos")]
#[test]
fn desktop_client_install_binds_exact_adapter_and_disclosure() -> Result<()> {
    let root = desktop_fixture()?;
    let mut plan =
        Context::desktop(root.join("private"), root.join("vault"))?.plan(Input::Register)?;
    plan.trust_change = true;
    plan.disclosure = true;
    plan.peak_bytes = 256;
    for (client, name, destination) in [
        (Client::Codex, "codex", "CODEX_HOME/config.toml"),
        (Client::ClaudeCode, "claude-code", "HOME/.claude.json"),
        (
            Client::ClaudeCode,
            "claude-code",
            "CLAUDE_CONFIG_DIR/.claude.json",
        ),
    ] {
        for inventory in [false, true] {
            let mut registration = client.registration(inventory);
            plan.input = Input::InstallClient {
                registration: registration.clone(),
            };
            plan.destination = destination.to_owned();
            let basic = format!("INSTALL {name}");
            let expanded = format!("{basic} INVENTORY");
            let (typed, wrong) = if inventory {
                (expanded, basic)
            } else {
                (basic, expanded)
            };
            assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
            for phrase in [
                None,
                Some(""),
                Some(wrong.as_str()),
                Some(plan.plan_id.as_str()),
            ] {
                assert!(matches!(
                    Approval::desktop_install(&plan, phrase),
                    Err(Fault::Restricted)
                ));
            }
            let approve = |p: &Plan| Approval::desktop_install(p, Some(&typed));
            assert!(approve(&plan)?.matches(&plan));
            plan.network = true;
            assert!(matches!(approve(&plan), Err(Fault::Restricted)));
            plan.network = false;
            plan.destination = "/tmp/profile".into();
            assert!(matches!(approve(&plan), Err(Fault::Restricted)));
            plan.destination = destination.into();
            registration.arguments.push("--level".into());
            plan.input = Input::InstallClient { registration };
            assert!(matches!(approve(&plan), Err(Fault::Restricted)));
        }
    }
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_adoption_binds_one_registered_model_and_independent_proof() -> Result<()> {
    let root = desktop_fixture()?;
    let owner = || Context::desktop(root.join("private"), root.join("vault"));
    let fresh = || Context::desktop(root.join("fresh"), root.join("vault"));
    let base = Directory::absolute(&root)?;
    base.mkdir("sample")?.put_new("file.bin", b"abc")?;
    let add = DesktopReview::prepare(
        owner()?,
        Input::Add {
            name: "sample".into(),
            source: root.join("sample").to_str().ok_or(Fault::Invalid)?.into(),
            kind: "folder".into(),
            item: None,
        },
    )?;
    let hash = add.plan().plan_hash.clone();
    let id = add.approve(&hash, |_| {})?.model_id.ok_or(Fault::Missing)?;
    let exports = base.mkdir("exports")?;
    let export = DesktopReview::evidence(owner()?, root.join("exports"), id.clone())?;
    let hash = export.plan().plan_hash.clone();
    let to = export.plan().destination.clone();
    let digest = export
        .approve_typed(&hash, Some(&to), |_| {})?
        .identity_sha256
        .ok_or(Fault::Missing)?;
    let review = || DesktopReview::adopt(fresh()?, id.clone(), to.clone().into(), digest.clone());
    assert!(matches!(review(), Err(Fault::Missing)));
    assert!(!root.join("fresh").exists());
    let register = DesktopReview::prepare(fresh()?, Input::Register)?;
    let hash = register.plan().plan_hash.clone();
    register.approve(&hash, |_| {})?;
    let generation = fresh()?.open()?.generation(&root.join("vault"))?;
    assert!(matches!(
        DesktopReview::adopt(fresh()?, id.clone(), to.clone().into(), "0".repeat(64)),
        Err(Fault::Damage)
    ));
    let pending = review()?;
    let p = pending.plan().clone();
    assert!(p.is_desktop_adoption());
    assert!(matches!(
        fresh()?.plan(p.input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::prepare(fresh()?, p.input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(Approval::desktop(&p), Err(Fault::Restricted)));
    assert!(matches!(
        pending.approve(&p.plan_hash, |_| {}),
        Err(Fault::Restricted)
    ));
    let wrong = review()?;
    let hash = wrong.plan().plan_hash.clone();
    assert!(matches!(
        wrong.approve_typed(&hash, Some(&p.plan_id), |_| {}),
        Err(Fault::Restricted)
    ));
    let stale = review()?;
    let hash = stale.plan().plan_hash.clone();
    let folder = Path::new(&to)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::Invalid)?;
    let original = exports.child(folder)?;
    exports.promote(folder, original.identity(), &exports, "old")?;
    let replacement = exports.mkdir(folder)?;
    let old = exports.child("old")?;
    for (name, _) in old.entries()? {
        let mut bytes = Vec::new();
        old.read(&name)?
            .read_to_end(&mut bytes)
            .map_err(Failure::from)?;
        replacement.put_new(&name, &bytes)?;
    }
    assert!(matches!(
        stale.approve_typed(&hash, Some(&id), |_| {}),
        Err(Fault::Changed)
    ));
    assert!(fresh()?.list()?.iter().all(|m| !m.confirmed));
    let ready = review()?;
    let hash = ready.plan().plan_hash.clone();
    let output = ready.approve_typed(&hash, Some(&id), |_| {})?;
    assert_eq!(output.model_id.as_deref(), Some(id.as_str()));
    assert!(fresh()?.list()?.iter().any(|m| m.id == id && m.confirmed));
    assert!(matches!(review(), Err(Fault::Changed)));
    generation.verify()?;
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn extra_bytes_require_distinct_exact_approvals() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let model = Uuid::now_v7().to_string();
    let mut online = desktop()?;
    online.offline = false;
    assert!(matches!(
        DesktopReview::export_tails(online, model.clone(), root.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::export_tails(desktop()?, "sample".into(), root.clone()),
        Err(Fault::Invalid)
    ));
    let mut plan = desktop()?.plan(Input::Register)?;
    let to = root
        .join(format!("extra-{model}"))
        .into_os_string()
        .into_string()
        .map_err(|_| Fault::Invalid)?;
    plan.input = Input::ExportTails {
        model: model.clone(),
        to: to.clone(),
    };
    plan.destination.clone_from(&to);
    plan.files.push(Selection {
        path: "files/data".into(),
        size: 3,
        sha256: records::digest(b"abc"),
    });
    plan.effect = Effect::Costly;
    plan.copy_bytes = 256;
    plan.disclosure = true;
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    assert!(matches!(
        Approval::desktop_tails(&plan, &model),
        Err(Fault::Restricted)
    ));
    Approval::desktop_tails(&plan, &to)?;
    plan.execution = true;
    assert!(matches!(
        Approval::desktop_tails(&plan, &to),
        Err(Fault::Restricted)
    ));
    plan.execution = false;
    plan.input = Input::DiscardTails {
        model: model.clone(),
    };
    plan.destination = "VAULT".into();
    plan.effect = Effect::Permanent;
    plan.permanent = true;
    plan.copy_bytes = 0;
    assert!(matches!(
        Approval::permanent(&plan, &model),
        Err(Fault::Invalid)
    ));
    plan.disclosure = false;
    assert!(matches!(
        Approval::permanent(&plan, &to),
        Err(Fault::Invalid)
    ));
    Approval::permanent(&plan, &model)?;
    plan.files.clear();
    assert!(matches!(
        Approval::permanent(&plan, &model),
        Err(Fault::Invalid)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_finish_deletion_requires_a_ticket_and_typed_model_id() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let model = Uuid::now_v7().to_string();
    let input = Input::FinishDeletion {
        model: model.clone(),
    };
    let mut online = desktop()?;
    online.offline = false;
    assert!(matches!(online.plan(input.clone()), Err(Fault::Invalid)));
    assert!(matches!(
        DesktopReview::purge(online, input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::purge(desktop()?, input.clone()),
        Err(Fault::Missing)
    ));
    // Exercise the consent checks without manufacturing a deletion ticket.
    let mut plan = desktop()?.plan(Input::Register)?;
    plan.input = input;
    plan.effect = Effect::Permanent;
    plan.permanent = true;
    plan.destination = "RELIQUARY_HOME/drives.json".into();
    assert!(plan.clears_deletion_hint());
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    assert!(matches!(
        Approval::permanent(&plan, &plan.plan_id),
        Err(Fault::Invalid)
    ));
    assert_eq!(plan.confirmation()?, model);
    plan.destination = format!("VAULT/.reliquary/staging/delete-{}-{model}", Uuid::now_v7());
    assert_eq!(plan.confirmation()?, model);
    plan.network = true;
    assert!(matches!(plan.confirmation(), Err(Fault::Invalid)));
    plan.network = false;
    plan.destination.push_str("-other");
    assert!(matches!(plan.confirmation(), Err(Fault::Invalid)));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn undo_binds_verified_models_and_the_exact_restore_entry() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let save = |input| {
        let review = DesktopReview::prepare(desktop()?, input)?;
        let hash = review.plan().plan_hash.clone();
        review.approve(&hash, |_| {})
    };
    Directory::absolute(&root)?
        .mkdir("sample")?
        .put_new("file.bin", b"abc")?;
    let id = save(Input::Add {
        name: "sample".into(),
        source: root
            .join("sample")
            .into_os_string()
            .into_string()
            .map_err(|_| Fault::Invalid)?,
        kind: "folder".into(),
        item: None,
    })?
    .model_id
    .ok_or(Fault::Missing)?;
    let (review, view) = DesktopReview::undo(desktop()?)?;
    let expected = serde_json::json!({"id":id,"name":"sample","total_bytes":3});
    assert_eq!(view.get("model"), Some(&expected));
    assert!(
        !view
            .to_string()
            .contains(root.to_str().ok_or(Fault::Invalid)?)
    );
    assert!(matches!(
        Approval::desktop(review.plan()),
        Err(Fault::Restricted)
    ));
    let hash = review.plan().plan_hash.clone();
    save(Input::Remove { model: id.clone() })?;
    assert!(matches!(review.approve(&hash, |_| {}), Err(Fault::Changed)));
    let (restore, view) = DesktopReview::undo(desktop()?)?;
    assert_eq!(
        view.get("inverse"),
        Some(&serde_json::json!({"kind":"restore"}))
    );
    assert_eq!(view.get("model"), Some(&expected));
    let cx = desktop()?;
    let v = cx.open()?;
    let mut changed = cx.catalogue()?;
    changed
        .trash
        .last_mut()
        .ok_or(Fault::Missing)?
        .observation
        .clear();
    assert_eq!(
        cx.undo_model(restore.plan(), &v, &changed),
        Err(Fault::Changed)
    );
    let mut changed = cx.catalogue()?;
    changed
        .trash
        .last_mut()
        .ok_or(Fault::Missing)?
        .original
        .name = "wrong".into();
    let mut forged = restore.plan().clone();
    forged.baseline = digest(&(
        digest(changed.trash.last().ok_or(Fault::Missing)?)?,
        &changed,
    ))?;
    assert_eq!(cx.undo_model(&forged, &v, &changed), Err(Fault::Changed));
    let hash = restore.plan().plan_hash.clone();
    assert_eq!(restore.approve(&hash, |_| {})?.model_id, Some(id));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn undo_enabling_history_requires_fresh_typed_confirmation() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    for enabled in [true, false] {
        let change = DesktopReview::preference(
            desktop()?,
            Input::ChatHistory {
                enabled: Some(enabled),
            },
            &desktop()?.desktop_settings()?,
        )?;
        let p = change.plan().clone();
        change.approve_typed(&p.plan_hash, enabled.then_some(p.plan_id.as_str()), |_| {})?;
    }
    let (review, view) = DesktopReview::undo(desktop()?)?;
    let plan = review.plan().clone();
    assert!(plan.trust_change && view.get("model").is_some_and(serde_json::Value::is_null));
    assert!(matches!(
        review.approve(&plan.plan_hash, |_| {}),
        Err(Fault::Restricted)
    ));
    let (wrong, _) = DesktopReview::undo(desktop()?)?;
    let hash = wrong.plan().plan_hash.clone();
    assert!(matches!(
        wrong.approve_typed(&hash, Some(&plan.plan_id), |_| {}),
        Err(Fault::Restricted)
    ));
    assert!(!desktop()?.chat_history_enabled(false)?);
    let (review, _) = DesktopReview::undo(desktop()?)?;
    let mut plan = review.plan().clone();
    plan.network = true;
    assert!(matches!(
        Approval::desktop_undo(&plan, Some(&plan.plan_id)),
        Err(Fault::Restricted)
    ));
    review.approve_typed(&plan.plan_hash, Some(&plan.plan_id), |_| {})?;
    assert!(desktop()?.chat_history_enabled(false)?);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_preferences_require_the_displayed_state_and_typed_opt_in() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let before = desktop()?.desktop_settings()?;
    assert_eq!(
        before,
        serde_json::json!({
            "history":false,"history_custom":false,"port":DEFAULT_PORT,
            "port_custom":false,"default_port":DEFAULT_PORT,
            "idle_minutes":DEFAULT_IDLE_MINUTES,"idle_custom":false,
            "default_idle_minutes":DEFAULT_IDLE_MINUTES
        })
    );
    let on = || {
        DesktopReview::preference(
            desktop()?,
            Input::ChatHistory {
                enabled: Some(true),
            },
            &before,
        )
    };
    let review = on()?;
    let plan = review.plan().clone();
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    assert!(matches!(
        desktop()?.apply(&plan.input, &plan, Approval::script(&plan), |_| {}),
        Err(Fault::Restricted)
    ));
    let mut altered = plan.clone();
    altered.trust_change = false;
    assert!(matches!(
        Approval::desktop_preference(&altered, None),
        Err(Fault::Restricted)
    ));
    altered.trust_change = true;
    altered.execution = true;
    assert!(matches!(
        Approval::desktop_preference(&altered, Some(&plan.plan_id)),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        review.approve(&plan.plan_hash, |_| {}),
        Err(Fault::Restricted)
    ));
    let wrong = on()?;
    let hash = wrong.plan().plan_hash.clone();
    assert!(matches!(
        wrong.approve_typed(&hash, Some(&plan.plan_id), |_| {}),
        Err(Fault::Restricted)
    ));
    assert_eq!(desktop()?.desktop_settings()?, before);
    let pending = on()?;
    let pending_plan = pending.plan().clone();
    let custom = DesktopReview::preference(
        desktop()?,
        Input::GatewayPort {
            port: Some(DEFAULT_PORT),
        },
        &before,
    )?;
    let hash = custom.plan().plan_hash.clone();
    custom.approve(&hash, |_| {})?;
    assert!(matches!(on(), Err(Fault::Changed)));
    assert!(matches!(
        pending.approve_typed(&pending_plan.plan_hash, Some(&pending_plan.plan_id), |_| {}),
        Err(Fault::Changed)
    ));
    let latest = desktop()?.desktop_settings()?;
    assert_eq!(
        latest.get("port_custom"),
        Some(&serde_json::Value::Bool(true))
    );
    let review = DesktopReview::preference(
        desktop()?,
        Input::ChatHistory {
            enabled: Some(true),
        },
        &latest,
    )?;
    let plan = review.plan().clone();
    review.approve_typed(&plan.plan_hash, Some(&plan.plan_id), |_| {})?;
    assert!(desktop()?.chat_history_enabled(false)?);
    let current = desktop()?.desktop_settings()?;
    let idle = DesktopReview::preference(
        desktop()?,
        Input::GatewayIdle {
            minutes: Some(DEFAULT_IDLE_MINUTES),
        },
        &current,
    )?;
    let hash = idle.plan().plan_hash.clone();
    idle.approve(&hash, |_| {})?;
    assert!(matches!(
        DesktopReview::preference(desktop()?, Input::GatewayPort { port: None }, &current),
        Err(Fault::Changed)
    ));
    for input in [
        Input::ChatHistory { enabled: None },
        Input::GatewayPort { port: None },
        Input::GatewayIdle { minutes: None },
    ] {
        let change = DesktopReview::preference(desktop()?, input, &desktop()?.desktop_settings()?)?;
        let hash = change.plan().plan_hash.clone();
        change.approve(&hash, |_| {})?;
    }
    assert_eq!(desktop()?.desktop_settings()?, before);
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[cfg(feature = "https")]
pub fn desktop_search(term: Option<&str>, recent: bool) -> Result<Vec<serde_json::Value>> {
    rlq_source::hub::Hub::scoped(false)
        .map_err(crate::remote::fault)?
        .browse(term, recent)
        .map_err(crate::remote::fault)
        .map(|items| {
            items
                .into_iter()
                .map(|m| {
                    serde_json::json!({
                        "repo":m.repo, "downloads":m.downloads,"restricted":m.restricted,
                    })
                })
                .collect()
        })
}

#[cfg(feature = "https")]
pub fn desktop_repository(repo: &str, revision: &str) -> Result<serde_json::Value> {
    let snapshot = rlq_source::hub::Hub::scoped(false)
        .map_err(crate::remote::fault)?
        .resolve(repo, revision)
        .map_err(crate::remote::fault)?;
    let commit = &snapshot.files.first().ok_or(Fault::Missing)?.revision;
    let files = snapshot
        .files
        .iter()
        .map(|f| {
            serde_json::json!({
                "path":f.path, "size":f.size, "role":rlq_model::role(&f.path,None).label()
            })
        })
        .collect::<Vec<_>>();
    Ok(
        serde_json::json!({"repo":repo, "revision":commit, "licence":snapshot.licence,
        "creator":crate::catalogue::Guide::load()?.creator(repo, commit), "files":files}),
    )
}

#[test]
fn desktop_output_requires_offline_exact_selections() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let id = Uuid::now_v7().to_string();
    let cx = desktop()?;
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let mut online = desktop()?;
    online.offline = false;
    let folder = || ShrinkCandidate::Folder("/candidate");
    for invalid in [&cli, &online] {
        assert!(matches!(
            invalid.desktop_shrink_children(&id),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            invalid.desktop_shrink_output(&id, None, None, folder()),
            Err(Fault::Restricted)
        ));
    }
    assert!(
        cx.shrink_candidate(&id, None, None, Some(folder()), None)
            .is_err()
    );
    assert!(cx.desktop_shrink_children("alias").is_err());
    for (model, context, candidate) in [
        ("alias", None, folder()),
        (id.as_str(), Some(0), folder()),
        (&id, None, ShrinkCandidate::Folder("relative")),
        (&id, None, ShrinkCandidate::Derived(&id)),
        (&id, None, ShrinkCandidate::Derived("alias")),
    ] {
        assert!(
            cx.desktop_shrink_output(model, None, context, candidate)
                .is_err()
        );
    }
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[cfg(test)]
#[test]
fn matrix_requires_offline_desktop_and_native_selection() -> Result<()> {
    let root = desktop_fixture()?;
    let mut desktop = Context::desktop(root.join("private"), root.join("vault"))?;
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let id = Uuid::now_v7().to_string();
    assert!(matches!(
        cli.desktop_shrink_matrix(&id, None, None, &root, None),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        desktop.shrink_matrix(&id, None, None, "/tmp", None),
        Err(Fault::Restricted)
    ));
    for (model, context, path) in [
        ("alias", None, "/tmp"),
        (&id, Some(0), "/tmp"),
        (&id, None, "relative"),
    ] {
        assert!(matches!(
            desktop.desktop_shrink_matrix(model, None, context, std::path::Path::new(path), None),
            Err(Fault::Invalid)
        ));
    }
    desktop.offline = false;
    assert!(matches!(
        desktop.desktop_shrink_matrix(&id, None, None, &root, None),
        Err(Fault::Restricted)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_shrink_tool_requires_an_offline_exact_selection() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let id = Uuid::now_v7().to_string();
    let key = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
    let kit = || {
        ShrinkTool::Conversion(KitSelection {
            key,
            release: "v1.2.3",
            target: "aarch64-apple-darwin",
        })
    };
    let cx = desktop()?;
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let mut online = desktop()?;
    online.offline = false;
    for invalid in [&cli, &online] {
        assert!(matches!(
            invalid.desktop_shrink_tool(&id, None, None, kit()),
            Err(Fault::Restricted)
        ));
    }
    for (model, context) in [("name", None), (id.as_str(), Some(0))] {
        assert!(matches!(
            cx.desktop_shrink_tool(model, None, context, kit()),
            Err(Fault::Invalid)
        ));
    }
    for target in ["linux-x64-cudart", "aarch64-apple-darwin", "../other"] {
        let tool = ShrinkTool::Quantizer(KitSelection {
            key,
            release: "v1.2.3",
            target,
        });
        assert!(matches!(
            cx.desktop_shrink_tool(&id, None, None, tool),
            Err(Fault::Invalid)
        ));
    }
    for path in [None, Some("/tmp")] {
        assert!(matches!(
            cx.shrink_preview_with_tool(&id, None, None, path, Some(kit())),
            Err(Fault::Invalid)
        ));
    }
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_run_check_requires_exact_offline_selection_and_is_read_only() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let home = Directory::absolute(&root.join("private"))?;
    Directory::absolute(&root)?
        .mkdir("sample")?
        .put_new("file.bin", b"abc")?;
    let add = DesktopReview::prepare(
        desktop()?,
        Input::Add {
            name: "sample".into(),
            source: root
                .join("sample")
                .into_os_string()
                .into_string()
                .map_err(|_| Fault::Invalid)?,
            kind: "folder".into(),
            item: None,
        },
    )?;
    let hash = add.plan().plan_hash.clone();
    let id = add.approve(&hash, |_| {})?.model_id.ok_or(Fault::Missing)?;
    let cx = desktop()?;
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let before = home.entries()?;
    let generation = cx.open()?.generation(&cx.vault)?;
    let mut online = desktop()?;
    online.offline = false;
    for invalid in [&cli, &online] {
        assert!(matches!(
            invalid.desktop_client_check(&id, None, None, None),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            invalid.desktop_run_check(&id, None, None, None),
            Err(Fault::Restricted)
        ));
    }
    for invalid in [
        "sample",
        "",
        "018f7c60-2222-7777-9999-11111111111A",
        "../other",
    ] {
        assert!(matches!(
            cx.desktop_run_check(invalid, None, None, None),
            Err(Fault::Invalid)
        ));
    }
    let key = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
    let pin = "v1.2.3";
    assert!(matches!(
        cx.desktop_run_check(&id, Some(0), Some(key), None),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        cx.desktop_run_check(&id, None, None, Some(pin)),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        cx.desktop_run_check(&id, None, Some(key), Some("latest")),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        cx.desktop_run_check(&id, None, Some("bad"), None),
        Err(Fault::UnknownIdentity)
    ));
    assert!(matches!(
        cx.desktop_run_check(&Uuid::now_v7().to_string(), None, None, None),
        Err(Fault::Missing)
    ));
    let expected =
        serde_json::to_value(cli.run_check("sample", None)?).map_err(|_| Fault::Invalid)?;
    for (key, version) in [(None, None), (Some(key), None), (Some(key), Some(pin))] {
        let (row, preview) = cx.desktop_client_check(&id, Some(2048), key, version)?;
        assert!(preview.is_none());
        assert_eq!(row.model_id, id);
        assert!(matches!(row.status, RunStatus::ArchiveOnly));
        assert!(!row.execution && !row.history && row.runtime.is_none());
        assert_eq!(
            serde_json::to_value(&row).map_err(|_| Fault::Invalid)?,
            expected
        );
    }
    generation.verify()?;
    assert_eq!(home.entries()?, before);
    let (_, dir, _) = cx.resolve(&id)?;
    dir.child("files")?.put_new("unexpected", b"changed")?;
    assert!(matches!(
        cx.desktop_run_check(&id, None, None, None),
        Err(Fault::Damage)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_provider_check_binds_discovery_and_rejects_replaced_folders() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let dir = Directory::absolute(&root)?;
    dir.mkdir("sample")?.put_new("file.bin", b"archive")?;
    let save = DesktopReview::prepare(
        desktop()?,
        Input::Add {
            name: "sample".into(),
            kind: "folder".into(),
            item: None,
            source: root
                .join("sample")
                .to_str()
                .ok_or(Fault::Invalid)?
                .to_owned(),
        },
    )?;
    let hash = save.plan().plan_hash.clone();
    let id = save
        .approve(&hash, |_| {})?
        .model_id
        .ok_or(Fault::Missing)?;
    let library = dir.mkdir("library")?;
    let publisher = library.mkdir("publisher")?;
    publisher.mkdir("repo")?.put_new("model.gguf", b"inert")?;
    let cx = desktop()?;
    let mut candidate = discover_providers(
        &cx.home,
        Some(&cx.vault),
        Some("lmstudio"),
        root.join("library").to_str(),
    )?
    .candidates
    .pop()
    .ok_or(Fault::Missing)?;
    let raw = serde_json::to_value(&candidate).map_err(|_| Fault::Invalid)?;
    assert_eq!(
        raw,
        serde_json::json!({"source":"lmstudio","item":null,"folder":candidate.folder,"verified":false})
    );
    let inspect = |candidate: &LocalCandidate| {
        cx.desktop_provider_check(&id, None, "lmstudio", false, Some(candidate))
    };
    let direct = cx.desktop_lmstudio_folder(candidate.folder.clone())?;
    assert_eq!(direct.discovery, candidate.discovery);
    assert!(inspect(&direct).is_ok());
    for invalid in ["/", "../model", "model"] {
        assert!(cx.desktop_lmstudio_folder(invalid.into()).is_err());
    }
    let before = cx.open()?.generation(&cx.vault)?;
    let report = inspect(&candidate)?;
    assert!(report.provider.is_none() && matches!(report.run.status, RunStatus::ArchiveOnly));
    assert!(!report.run.execution && !report.run.history);
    assert!(matches!(
        cx.desktop_provider_check(&id, None, "ollama", false, Some(&candidate)),
        Err(Fault::Changed)
    ));
    assert!(matches!(
        cx.desktop_provider_check("sample", None, "lmstudio", false, None),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        cx.desktop_provider_check(&id, Some(0), "lmstudio", true, None),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        cx.desktop_provider_check(&id, None, "ollama", true, None),
        Err(Fault::Invalid)
    ));
    let cli = Context::new(cx.home.clone(), cx.vault.clone(), true)?;
    let mut online = desktop()?;
    online.offline = false;
    for rejected in [cli, online] {
        assert!(matches!(
            rejected.desktop_lmstudio_folder(candidate.folder.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            rejected.desktop_provider_check(&id, None, "ollama", false, None),
            Err(Fault::Restricted)
        ));
    }
    candidate.verified = true;
    assert!(inspect(&candidate).is_err());
    assert!(DesktopReview::import_candidate(desktop()?, &candidate).is_err());
    candidate.verified = false;
    candidate.item = Some("other".into());
    assert!(inspect(&candidate).is_err());
    candidate.item = None;
    std::fs::rename(&candidate.folder, root.join("original")).map_err(|_| Fault::Storage)?;
    publisher.mkdir("repo")?.put_new("model.gguf", b"inert")?;
    assert!(matches!(inspect(&direct), Err(Fault::Changed)));
    assert!(matches!(inspect(&candidate), Err(Fault::Changed)));
    assert!(matches!(
        DesktopReview::import_candidate(desktop()?, &candidate),
        Err(Fault::Changed)
    ));
    before.verify()?;
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_source_alerts_revoke_without_current_targets() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let vault = desktop()?.open()?.id.to_string();
    let view = |state: &str| serde_json::json!({"vault_id": vault, "state":state});
    let mut online = desktop()?;
    online.offline = false;
    assert_eq!(online.desktop_source_alerts(), Err(Fault::Restricted));
    assert!(matches!(
        DesktopReview::source_alerts(online, false),
        Err(Fault::Restricted)
    ));
    assert_eq!(desktop()?.desktop_source_alerts()?, view("off"));
    assert!(matches!(
        DesktopReview::source_alerts(desktop()?, true),
        Err(Fault::Invalid)
    ));
    assert!(matches!(
        DesktopReview::source_alerts(desktop()?, false),
        Err(Fault::Changed)
    ));
    let local = Directory::absolute(&root.join("private"))?;
    let mut records = desktop()?.catalogue()?;
    records.source_alerts.insert(vault.clone(), "a".repeat(64));
    persist_catalogue(&local, &records)?;
    assert_eq!(desktop()?.desktop_source_alerts()?, view("changed"));
    let off = || DesktopReview::source_alerts(desktop()?, false);
    let stale = off()?;
    let hash = stale.plan().plan_hash.clone();
    persist_catalogue(&local, &records)?;
    assert!(matches!(stale.approve(&hash, |_| {}), Err(Fault::Changed)));
    let stale = off()?;
    let hash = stale.plan().plan_hash.clone();
    local.put_new("config.toml", b"# settings\n")?;
    assert!(matches!(stale.approve(&hash, |_| {}), Err(Fault::Changed)));
    let stale = off()?;
    let hash = stale.plan().plan_hash.clone();
    let original = local.local_id(false)?;
    let host = root.join("private/host.id");
    std::fs::rename(&host, root.join("old-host")).map_err(|_| Fault::Storage)?;
    local.put_new("host.id", original.to_string().as_bytes())?;
    assert!(matches!(stale.approve(&hash, |_| {}), Err(Fault::Changed)));
    std::fs::rename(&host, root.join("other-host")).map_err(|_| Fault::Storage)?;
    let review = off()?;
    assert!(!host.exists());
    let plan = review.plan().clone();
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    assert!(matches!(
        desktop()?.plan(plan.input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        DesktopReview::prepare(desktop()?, plan.input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(!plan.network && !plan.disclosure && plan.offline);
    assert_eq!(plan.destination, "RELIQUARY_HOME/drives.json");
    let replay = DesktopReview {
        context: review.context,
        plan: plan.clone(),
    };
    let approval = Approval::desktop_source_alerts(&plan)?;
    replay.context.apply_guarded(
        &plan.input,
        &plan,
        approval,
        |_| {},
        |_| Ok(()),
        &|_| Ok(()),
    )?;
    assert_ne!(local.local_id(false)?, original);
    assert_eq!(desktop()?.desktop_source_alerts()?, view("off"));
    assert!(matches!(
        replay.approve(&plan.plan_hash, |_| {}),
        Err(Fault::Replay)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[cfg(feature = "https")]
#[test]
fn desktop_source_alerts_require_exact_current_scope_and_disclosure() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let vault = desktop()?.open()?.id.to_string();
    let view = |state: &str| serde_json::json!({"vault_id": vault, "state":state});
    let wish = |repo: &str| -> Result<()> {
        let review = DesktopReview::prepare(desktop()?, Input::Wish { repo: repo.into() })?;
        let hash = review.plan().plan_hash.clone();
        review.approve(&hash, |_| {})?;
        Ok(())
    };
    wish("maker/demo")?;
    let enable = || DesktopReview::source_alerts(desktop()?, true);
    let stale = enable()?;
    let hash = stale.plan().plan_hash.clone();
    wish("maker/other")?;
    assert!(matches!(stale.approve(&hash, |_| {}), Err(Fault::Changed)));
    assert_eq!(desktop()?.desktop_source_alerts()?, view("off"));
    let review = enable()?;
    let mut plan = review.plan().clone();
    let targets = desktop()?.source_targets()?;
    assert_eq!(
        plan.input,
        Input::SourceAlerts {
            targets: Some(targets.clone())
        }
    );
    assert!(plan.disclosure && !plan.network && !plan.execution && plan.offline);
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    plan.disclosure = false;
    assert!(matches!(
        Approval::desktop_source_alerts(&plan),
        Err(Fault::Restricted)
    ));
    review.approve(&plan.plan_hash, |_| {})?;
    assert_eq!(desktop()?.desktop_source_alerts()?, view("on"));
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let records = cli.catalogue()?;
    let (_, expected) = cli.alert_scope(&records, Some(&targets))?;
    assert_eq!(records.source_alerts.get(&vault), Some(&expected));
    assert!(records.alert_attempts.is_empty() && records.notices.is_empty());
    assert!(matches!(enable(), Err(Fault::Changed)));
    wish("maker/added")?;
    assert_eq!(desktop()?.desktop_source_alerts()?, view("changed"));
    let update = enable()?;
    let hash = update.plan().plan_hash.clone();
    update.approve(&hash, |_| {})?;
    assert_eq!(desktop()?.desktop_source_alerts()?, view("on"));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}

#[test]
fn desktop_catalogue_writer_rechecks_before_consuming_approval() -> Result<()> {
    let root = desktop_fixture()?;
    let home = root.join("private");
    let review = DesktopReview::prepare(
        Context::desktop(home.clone(), root.join("vault"))?,
        Input::Wish {
            repo: "example/pending".into(),
        },
    )?;
    let p = review.plan();
    let file = home.join("drives.json");
    let bytes = std::fs::read(&file).map_err(|_| Fault::Storage)?;
    let mut replaced = false;
    let result = review.context.apply_guarded(
        &p.input,
        p,
        Approval::desktop(p)?,
        |_| panic!("operation started after catalogue replacement"),
        |local| {
            std::fs::rename(&file, root.join("previous")).map_err(|_| Fault::Storage)?;
            local.put_new("drives.json", &bytes)?;
            replaced = true;
            Ok(())
        },
        &|_| Ok(()),
    );
    assert!(replaced);
    assert!(matches!(result, Err(Fault::Changed)));
    assert_eq!(std::fs::read(file).map_err(|_| Fault::Storage)?, bytes);
    assert!(
        !home
            .join(format!("{}.receipt", p.plan_id))
            .try_exists()
            .map_err(|_| Fault::Storage)?
    );
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
