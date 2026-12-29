use super::*;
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
}

impl DesktopReview {
    pub fn preference(
        context: Context,
        input: Input,
        expected: &serde_json::Value,
    ) -> Result<Self> {
        if !matches!(input, Input::ChatHistory { .. } | Input::GatewayPort { .. }) {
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
            } => kind == "folder",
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

    pub fn purge(context: Context, input: Input) -> Result<Self> {
        if context.caller != "desktop"
            || !context.offline
            || context.kit.is_some()
            || !matches!(
                input,
                Input::PurgeVault { .. }
                    | Input::EmptyTrash { model: Some(_) }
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
            || matches!(&plan.input, Input::DiscardRepair {job} if plan.confirmation()? != job)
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
            include: vec![],
            exclude: vec![],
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

    pub fn import_candidate(context: Context, candidate: &LocalCandidate) -> Result<Self> {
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
        let plan = context.plan(Input::Add {
            name: crate::archive_name(candidate.item.as_ref().unwrap_or(&candidate.folder))?,
            source: candidate.folder.clone(),
            kind: candidate.source.clone(),
            item: candidate.item.clone(),
        })?;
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
            confirmation
                if matches!(
                    p.input,
                    Input::ChatHistory { .. } | Input::GatewayPort { .. }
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
            Some(text)
                if matches!(
                    p.input,
                    Input::PurgeVault { .. }
                        | Input::EmptyTrash { model: Some(_) }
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
        self.context
            .apply_guarded(&p.input, p, approval, events, |_| Ok(()), &|_| Ok(()))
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
        Input::ChatHistory {
            enabled: Some(true),
        },
        Input::GatewayPort { port: Some(8080) },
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

#[test]
fn desktop_preferences_require_the_displayed_state_and_typed_opt_in() -> Result<()> {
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
    let before = desktop()?.desktop_settings()?;
    assert_eq!(
        before,
        serde_json::json!({
            "history":false,"history_custom":false,"port":DEFAULT_PORT,
            "port_custom":false,"default_port":DEFAULT_PORT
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
    for input in [
        Input::ChatHistory { enabled: None },
        Input::GatewayPort { port: None },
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
