//! Each session owns one fixed vault and explicit capabilities. No tool takes paths,
//! credentials, caller identity, policy flags or commands.
mod approval;
mod online;
mod usage;
use super::*;
pub use approval::{DeclineReview, Review};
pub(super) use online::allowance;
use rlq_vault::fsx::Stamp;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Selected {
    model_id: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShrinkSelection {
    model_id: String,
    on: Option<String>,
    context: Option<u64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveSelection {
    model_id: String,
    #[serde(default)]
    now: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Fit {
    model_id: String,
    on: String,
    context: Option<u64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Set {
    size: String,
    uses: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Query {
    term: String,
}
struct SearchGrant {
    term: String,
    result: std::sync::OnceLock<Result<Value>>,
}
impl SearchGrant {
    fn fetch(&self, context: &Context, identity: &str) -> Result<Value> {
        #[cfg(feature = "https")]
        {
            // Keep the blocking runtime outside the transport executor. Bind
            // each dispatch, including backoff retries, to the original session.
            let names = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, || {
                        rlq_source::hub::Hub::scoped(false)?.search_guarded(&self.term, &|| {
                            context.scope().is_ok_and(|current| current == identity)
                        })
                    })
                    .map_err(|_| Fault::Busy)?
                    .join()
                    .map_err(|_| Fault::Offline)?
                    .map_err(crate::remote::fault)
            })?;
            // A response received after substitution must never populate
            // the session cache, even if the original path later returns.
            if context.scope()? != identity {
                return Err(Fault::Changed);
            }
            Ok(json!({"repositories":names,"recipient":"huggingface.co","untrusted":true}))
        }
        #[cfg(not(feature = "https"))]
        {
            let _ = (context, identity);
            Err(Fault::Offline)
        }
    }
}
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}
impl ToolSpec {
    pub fn open_world(&self) -> bool {
        matches!(
            self.name,
            "search_models" | "plan_save" | "request_approval" | "apply_plan"
        )
    }
    pub fn destructive(&self) -> bool {
        self.name == "apply_plan"
    }
    pub fn read_only(&self) -> bool {
        !matches!(self.name, "apply_plan" | "request_approval" | "cancel_job")
    }
}
pub struct Look {
    helper: Option<HelperBinding>,
    search: Option<SearchGrant>,
    save: Option<online::Save>,
    jobs: approval::Jobs,
    selected_job: Option<String>,
    cached_save: Option<(String, Value)>,
    plans: Option<approval::Plans>,
    context: Context,
    identity: String,
    // Keep the directory alive so an unlinked profile inode cannot be
    // recycled for a replacement during this session.
    profile: Option<Directory>,
    inventory: bool,
    single_tool: Option<&'static str>,
    log: bool,
    source: Option<(String, Directory, String)>,
    destination: Option<(String, String)>,
}
struct HelperBinding {
    generation: rlq_vault::layout::Generation,
    profile: Option<rlq_vault::fsx::Object>,
}

impl Look {
    pub fn new(home: PathBuf, vault: PathBuf, inventory: bool) -> Result<Self> {
        let context = Context::new(home, vault, true)?;
        let profile = context.local(false)?;
        let identity = context.scope_at(profile.as_ref())?;
        Ok(Self {
            helper: None,
            context,
            identity,
            profile,
            plans: None,
            search: None,
            save: None,
            jobs: Default::default(),
            selected_job: None,
            cached_save: None,
            inventory,
            single_tool: None,
            log: false,
            source: None,
            destination: None,
        })
    }
    // Only host configuration may widen this session. No argument from
    // the client is ever interpreted as a path or a delegation decision.
    pub fn with_previews(
        mut self,
        log: bool,
        copy_to: Option<&str>,
        add_from: Option<&str>,
    ) -> Result<Self> {
        if !self.inventory && (log || copy_to.is_some() || add_from.is_some()) {
            return Err(Fault::Restricted);
        }
        if let (Some(to), Some(from)) = (copy_to, add_from) {
            separate(&host_path(to.into())?, &host_path(from.into())?)?;
        }
        self.log = log;
        if let Some(path) = copy_to {
            self.destination = Some((path.to_owned(), self.backup_scope(path)?));
        }
        if let Some(path) = add_from {
            let (handle, inventory, baseline) = self.context.import(path, "folder", None)?;
            let vault = self.context.open()?;
            let generation = vault.generation(&self.context.vault)?;
            let budget = disk::archive_budget(
                &vault,
                self.context.local(false)?.as_ref(),
                &handle,
                &inventory,
                &crate::archive_name(path)?,
            )?;
            generation.verify_vault(&vault, &self.context.vault)?;
            self.source = Some((path.to_owned(), handle, digest(&(baseline, &budget))?));
        }
        Ok(self)
    }
    fn backup_scope(&self, path: &str) -> Result<String> {
        let cx = self.context.other(path)?;
        let dst = cx.open()?;
        let src = self.context.open()?;
        let catalogue = self.context.catalogue()?;
        let known = catalogue
            .drives
            .get(&dst.id.to_string())
            .ok_or(Fault::Restricted)?;
        if src.id == dst.id
            || src.public_key != dst.public_key
            || known.key != dst.public_key
            || Path::new(&known.path) != cx.vault
            || known.descriptor.as_deref() != Some(dst.descriptor_digest())
        {
            return Err(Fault::Restricted);
        }
        let root = dst.root.identity();
        digest(&(dst.id, dst.descriptor_digest(), root.device, root.inode))
    }
    fn add_preview(&self) -> Result<Value> {
        let (path, handle, baseline) = self.source.as_ref().ok_or(Fault::Restricted)?;
        handle.verify()?;
        if physical(path)?.identity() != handle.identity() {
            return Err(Fault::Changed);
        }
        let current = self.context.catalogue()?;
        let plan = self.context.plan(Input::Add {
            name: crate::archive_name(path)?,
            source: path.clone(),
            kind: "folder".into(),
            item: None,
        })?;
        handle.verify()?;
        if plan.baseline != digest(&(baseline, &current))?
            || !plan.offline
            || plan.execution
            || plan.network
            || plan.disclosure
            || plan.trust_change
            || plan.permanent
            || plan.download_bytes != 0
        {
            return Err(Fault::Changed);
        }
        self.retain(&plan)?;
        Ok(
            json!({"action":"add","source":"selected","plan_id":plan.plan_id,"created_at":plan.created_at,
        "expires_at":plan.expires_at,"effect":plan.effect,"copy_bytes":plan.copy_bytes,"peak_bytes":plan.peak_bytes,
        "files":plan.files.len(),"permanent":false,"warnings":["unverified_source"],"requires_approval":true,"preview_only":true}),
        )
    }
    fn recent(&self) -> Result<Value> {
        if !self.log {
            return Err(Fault::Restricted);
        }
        let id = self.context.open()?.id.to_string();
        let history = self.context.catalogue()?.history;
        let actions = history
            .iter()
            .rev()
            .filter(|(_, name, vault)| {
                vault == &id
                    && matches!(
                        name.as_str(),
                        "vault.create"
                            | "vault.register"
                            | "copy"
                            | "add"
                            | "check"
                            | "save"
                            | "remove"
                            | "undo"
                            | "remove.now"
                            | "trash.empty"
                            | "pack.save"
                            | "pack.entry"
                            | "pack.export"
                            | "recovery.export"
                            | "recovery.restore"
                            | "fit.remember"
                            | "check.sources"
                            | "save.later"
                            | "settings.source_alerts"
                            | "settings.default_vault"
                            | "settings.priority"
                            | "settings.copies"
                    )
            })
            .take(50)
            .map(|(_, name, _)| name)
            .collect::<Vec<_>>();
        Ok(json!({"actions":actions}))
    }
    fn full(&self) -> bool {
        self.plans.is_some() && self.context.caller.starts_with("mcp.full.")
    }
    pub(crate) fn require_local_look(&self) -> Result<()> {
        if !self.inventory
            || self.plans.is_some()
            || self.search.is_some()
            || self.save.is_some()
            || !self.context.offline
            || self.context.scope()? != self.identity
        {
            return Err(Fault::Restricted);
        }
        Ok(())
    }
    pub(crate) fn confirmed_selection(&self, id: &str) -> Result<Model> {
        let model = self.context.resolve(id)?.2;
        if model.id != id || !model.confirmed {
            return Err(Fault::Restricted);
        }
        Ok(model)
    }
    pub(crate) fn fixture_destination(&self) -> Result<String> {
        let (path, bound) = self.destination.as_ref().ok_or(Fault::Restricted)?;
        if self.backup_scope(path)? != *bound {
            return Err(Fault::Changed);
        }
        self.context
            .other(path)?
            .open()?
            .label
            .ok_or(Fault::Restricted)
    }
    // A listing grant starts from a fresh scope. It cannot inherit any
    // other preview, search or job authority from an existing session.
    #[cfg(feature = "https")]
    pub(super) fn listing(home: PathBuf, vault: PathBuf, scope: &str) -> Result<Self> {
        let name = match scope {
            "models" => "list_models",
            "drives" => "list_drives",
            _ => return Err(Fault::Restricted),
        };
        let mut look = Self::new(home, vault, true)?;
        look.single_tool = Some(name);
        look.bind_helper()
    }

    // Bind the historical preview from a fresh offline scope. No live save
    // or delegation capability is needed to read the selected estimate.
    #[cfg(feature = "https")]
    pub(super) fn cached_only(home: PathBuf, vault: PathBuf, plan_id: &str) -> Result<Self> {
        let mut look = Self::new(home, vault, true)?
            .bind_helper()?
            .select_save(Some(plan_id))?;
        look.single_tool = Some("plan_save");
        look.verify_scope()?;
        Ok(look)
    }

    pub(crate) fn helper_call(&self, name: &str, args: Value) -> Result<Value> {
        if self.single_tool.is_some() || name != "plan_check" {
            return self.call(name, args);
        }
        // A plain request to check a model must not propose a repair.
        self.require_local_look()?;
        let Selected { model_id } = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
        records::id(&model_id).map_err(|_| Fault::Invalid)?;
        let before = self.confirmed_selection(&model_id)?;
        let scan = self.context.inspect(&model_id)?;
        if !scan.intact {
            return Err(Fault::Damage);
        }
        if scan.model.id != model_id
            || !scan.model.confirmed
            || before.content_id != scan.model.content_id
            || self.context.scope()? != self.identity
        {
            return Err(Fault::Changed);
        }
        Ok(
            json!({"action":"check","model_id":model_id,"repair":false,"effect":"look","intact":true}),
        )
    }
    fn helper_binding(&self) -> Result<HelperBinding> {
        let vault = self.context.open()?;
        Ok(HelperBinding {
            generation: vault.generation(&self.context.vault)?,
            profile: self.context.local(false)?.map(|dir| dir.identity()),
        })
    }
    pub(crate) fn dialogue_guard(&self) -> Result<impl Fn() -> Result<()> + '_> {
        if self.plans.is_some()
            || self.search.is_some()
            || self.save.is_some()
            || !self.context.offline
        {
            return Err(Fault::Restricted);
        }
        let initial = if self.helper.is_none() {
            Some(self.helper_binding()?)
        } else {
            None
        };
        let verify = move || {
            let bound = self
                .helper
                .as_ref()
                .or(initial.as_ref())
                .ok_or(Fault::Restricted)?;
            self.verify_binding(bound).map_err(|_| Fault::Changed)
        };
        verify()?;
        Ok(verify)
    }
    #[cfg(feature = "https")]
    pub(super) fn bind_helper(mut self) -> Result<Self> {
        self.helper = Some(self.helper_binding()?);
        self.verify_scope()?;
        Ok(self)
    }
    #[cfg(feature = "https")]
    pub(super) fn verify_scope(&self) -> Result<()> {
        self.verify_binding(self.helper.as_ref().ok_or(Fault::Restricted)?)
    }
    fn verify_binding(&self, bound: &HelperBinding) -> Result<()> {
        if self.context.scope()? != self.identity {
            return Err(Fault::Changed);
        }
        if let Some((path, handle, _)) = &self.source
            && physical(path)?.identity() != handle.identity()
        {
            return Err(Fault::Changed);
        }
        if let Some((path, expected)) = &self.destination
            && self.backup_scope(path)? != *expected
        {
            return Err(Fault::Changed);
        }
        if let Some((id, preview)) = &self.cached_save
            && self.cached_preview(id)? != *preview
        {
            return Err(Fault::Changed);
        }
        if let Some(id) = &self.selected_job {
            self.job_preview(id)?;
        }
        if self.context.local(false)?.map(|dir| dir.identity()) != bound.profile {
            return Err(Fault::Changed);
        }
        bound.generation.verify().map_err(|_| Fault::Changed)
    }
    pub(crate) fn helper_specs(&self) -> Vec<ToolSpec> {
        self.tools()
            .into_iter()
            .filter(|spec| {
                crate::helper_tool(spec.name)
                    && (spec.name != "plan_save" || self.cached_save.is_some())
                    && (spec.name != "get_job" || self.selected_job.is_some())
            })
            .map(|mut spec| {
                if spec.name == "plan_check" {
                    spec.description = "ask-check"
                }
                if spec.name == "plan_shrink" {
                    spec.description = "agent-shrink";
                    spec.schema = json!(schemars::schema_for!(Selected));
                }
                spec
            })
            .collect()
    }
    pub fn tools(&self) -> Vec<ToolSpec> {
        let mut tools = vec![];
        if self.search.is_some() {
            tools.push(ToolSpec {
                name: "search_models",
                description: "agent-search",
                schema: json!(schemars::schema_for!(Query)),
            });
        }
        if !self.inventory {
            return tools;
        }
        tools.extend([
            ToolSpec {
                name: "list_models",
                description: "agent-models",
                schema: json!(schemars::schema_for!(Empty)),
            },
            ToolSpec {
                name: "list_drives",
                description: "agent-drive",
                schema: json!(schemars::schema_for!(Empty)),
            },
            ToolSpec {
                name: "check_fit",
                description: "agent-fit",
                schema: json!(schemars::schema_for!(Fit)),
            },
            ToolSpec {
                name: "plan_check",
                description: "agent-check",
                schema: json!(schemars::schema_for!(Selected)),
            },
            ToolSpec {
                name: "plan_remove",
                description: if self.full() {
                    "agent-remove-full"
                } else {
                    "agent-remove"
                },
                schema: if self.full() {
                    json!(schemars::schema_for!(RemoveSelection))
                } else {
                    json!(schemars::schema_for!(Selected))
                },
            },
            ToolSpec {
                name: "plan_set",
                description: "agent-plan",
                schema: json!(schemars::schema_for!(Set)),
            },
            ToolSpec {
                name: "plan_shrink",
                description: "agent-shrink-host",
                schema: json!(schemars::schema_for!(ShrinkSelection)),
            },
        ]);
        if let Some((_, preview)) = &self.cached_save {
            tools.push(ToolSpec {
                name: "plan_save",
                description: "ask-cached",
                schema: json!({
                    "type":"object","additionalProperties":false,"required":["repo"],
                    "properties":{"repo":{"type":"string","const":preview.get("repo")},
                    "variant":{"type":"string","const":"original"}}
                }),
            });
        }
        if let Some(allowed) = self.single_tool {
            tools.retain(|spec| spec.name == allowed);
            return tools;
        }
        if self.cached_save.is_none() && self.save.is_some() {
            tools.push(ToolSpec {
                name: "plan_save",
                description: "agent-save",
                schema: json!(schemars::schema_for!(online::Save)),
            });
        }
        if self.log {
            tools.push(ToolSpec {
                name: "get_log",
                description: "agent-log",
                schema: json!(schemars::schema_for!(Empty)),
            });
        }
        if self.source.is_some() {
            tools.push(ToolSpec {
                name: "plan_add",
                description: "agent-add",
                schema: json!(schemars::schema_for!(Empty)),
            });
        }
        if self.destination.is_some() {
            tools.push(ToolSpec {
                name: "plan_copy",
                description: "agent-copy",
                schema: json!(schemars::schema_for!(Selected)),
            });
        }
        if self.selected_job.is_some() {
            tools.push(ToolSpec {
                name: "get_job",
                description: "ask-job",
                schema: json!({
                    "type":"object","additionalProperties":false,"required":["job"],
                    "properties":{"job":{"type":"string","const":"current"}}
                }),
            });
        }
        if self.plans.is_some() {
            tools.push(ToolSpec {
                name: "apply_plan",
                description: "agent-apply",
                schema: json!(schemars::schema_for!(approval::PlanId)),
            });
            for (name, description) in [("get_job", "agent-job"), ("cancel_job", "agent-cancel")] {
                tools.push(ToolSpec {
                    name,
                    description,
                    schema: json!(schemars::schema_for!(approval::JobId)),
                });
            }
            tools.push(ToolSpec {
                name: "request_approval",
                description: "agent-review",
                schema: json!(schemars::schema_for!(approval::PlanId)),
            });
        }
        tools
    }
    // Neither selectors by name nor a serialised CLI plan cross this boundary.
    // The preview ID is ephemeral. No receipt or approval is created.
    fn confirmed_model(&self, id: &str) -> Result<Model> {
        records::id(id).map_err(|_| Fault::Invalid)?;
        let model = self.context.resolve(id)?.2;
        if model.id != id || !model.confirmed {
            return Err(Fault::Restricted);
        }
        Ok(model)
    }
    fn shrink(&self, selection: ShrinkSelection) -> Result<Value> {
        let id = selection.model_id;
        let before = self.confirmed_model(&id)?;
        let check = match selection.on.as_deref() {
            Some(spec) => self.context.shrink_on(&id, Some(spec), selection.context)?,
            None if selection.context.is_none() => self.context.inventory_shrink(&id)?,
            None => return Err(Fault::Invalid),
        };
        if check.model_id != id
            || check.parent_content_id != before.content_id
            || check.original_bytes != before.total_bytes
            || check.execution
            || check
                .target
                .as_ref()
                .is_some_and(|t| !t.hypothetical || selection.on.is_none())
        {
            return Err(Fault::Changed);
        }
        let now = Timestamp::now().as_second();
        let mut preview = json!({"action":"shrink","model_id":id,"model_bytes":before.total_bytes,
            "plan_id":Uuid::now_v7().to_string(),"created_at":now,"expires_at":now+1800,
            "effect":"costly","input_kind":check.input_kind,"eligible_precision":check.eligible_precision,
            "weight_bytes":check.weight_bytes,"output_bytes":check.output_bytes,"workspace_bytes":check.workspace_bytes,
            "permanent":false,"warnings":["tool_unavailable","quality_loss_possible"],"blocked":true,
            "execution":false,"requires_approval":true,"preview_only":true});
        if let Some(target) = check.target {
            preview
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("target".into(), json!(target));
        }
        Ok(preview)
    }
    fn preview(&self, name: &str, selected: Selected, permanent: bool) -> Result<Value> {
        let id = selected.model_id;
        let before = self.confirmed_model(&id)?;
        let input = match name {
            "plan_copy" => {
                let (path, expected) = self.destination.as_ref().ok_or(Fault::Restricted)?;
                if &self.backup_scope(path)? != expected {
                    return Err(Fault::Changed);
                }
                Input::Copy {
                    model: id.clone(),
                    to: path.clone(),
                    from: vec![],
                }
            }
            "plan_check" => Input::Check { model: id.clone() },
            "plan_remove" if permanent && self.full() => Input::Destroy { model: id.clone() },
            "plan_remove" => Input::Remove { model: id.clone() },
            _ => return Err(Fault::Restricted),
        };
        let plan = self.context.plan(input)?;
        if plan.permanent != permanent
            || plan.execution
            || plan.disclosure
            || plan.network
            || plan.trust_change
            || !plan.offline
            || plan.download_bytes != 0
            || plan.deletions.len() != usize::from(permanent)
        {
            return Err(Fault::Restricted);
        }
        let after = self.context.resolve(&id)?.2;
        if !after.confirmed
            || after.id != id
            || after.content_id != before.content_id
            || after.total_bytes != before.total_bytes
        {
            return Err(Fault::Changed);
        }
        let mut warnings = Vec::new();
        if name == "plan_copy" {
            let (path, expected) = self.destination.as_ref().ok_or(Fault::Restricted)?;
            let b = plan.backup.as_ref().ok_or(Fault::Changed)?;
            if &self.backup_scope(path)? != expected
                || b.content_id != before.content_id
                || digest(&(
                    plan.vault_id.as_deref().ok_or(Fault::Changed)?,
                    self.context.other(path)?.open()?.descriptor_digest(),
                    plan.device,
                    plan.directory,
                ))? != *expected
            {
                return Err(Fault::Changed);
            }
            if b.same_volume {
                warnings.push("same_volume")
            } else if b.shared_backing_detected {
                warnings.push("shared_backing")
            }
            warnings.push("independent_copy_unconfirmed");
        } else if permanent {
            let target = plan.deletions.first().ok_or(Fault::Changed)?;
            if target.model.id != id
                || target.model.content_id != before.content_id
                || plan.effect != Effect::Permanent
            {
                return Err(Fault::Changed);
            }
            warnings.extend([
                "irreversible",
                "independent_copy_unconfirmed",
                "remembered_copies_may_be_offline",
            ]);
            if target.status != Health::Recent {
                warnings.push("verification_not_recent")
            }
        } else if name == "plan_remove" {
            let protection = plan.removal.as_ref().ok_or(Fault::Changed)?;
            if protection.content_id != before.content_id {
                return Err(Fault::Changed);
            }
            if protection.independent_backups_confirmed == 0 {
                warnings.push("independent_copy_unconfirmed");
            }
        } else if plan.peak_bytes > 0 {
            warnings.push("repair_space_required");
        }
        self.retain(&plan)?;
        let mut result = json!({
            "action":plan.input.id(),"model_id":id,"model_bytes":before.total_bytes,
            "plan_id":plan.plan_id,"created_at":plan.created_at,"expires_at":plan.expires_at,
            "effect":plan.effect,"peak_bytes":plan.peak_bytes,"permanent":plan.permanent,
            "warnings":warnings,"requires_approval":true,"preview_only":true
        });
        if let Some(target) = plan.deletions.first() {
            result
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("delete_bytes".into(), json!(target.bytes));
        }
        if let Some(b) = plan.backup {
            let map = result.as_object_mut().ok_or(Fault::Invalid)?;
            map.insert("mode".into(), json!(b.mode));
            map.insert("copy_bytes".into(), json!(plan.copy_bytes));
            map.insert("drive".into(), json!("backup"));
        }
        Ok(result)
    }
    pub fn call(&self, name: &str, args: Value) -> Result<Value> {
        if let Some(profile) = &self.profile {
            profile.verify().map_err(|_| Fault::Changed)?;
        }
        if self.single_tool.is_some_and(|allowed| name != allowed)
            || (!self.inventory && name != "search_models")
            || args.to_string().len() > 4096
            || !args.is_object()
            || self.context.scope()? != self.identity
        {
            return Err(Fault::Restricted);
        }
        let result = match name {
            "plan_save" if self.cached_save.is_some() => {
                let (key, preview) = self.cached_save.as_ref().ok_or(Fault::Restricted)?;
                let repo = preview.get("repo").ok_or(Fault::Invalid)?;
                if args != json!({"repo":repo}) && args != json!({"repo":repo,"variant":"original"})
                {
                    return Err(Fault::Restricted);
                }
                if &self.cached_preview(key)? != preview {
                    return Err(Fault::Changed);
                }
                preview.clone()
            }
            "plan_save" if self.single_tool.is_some() => return Err(Fault::Restricted),
            "plan_save" => {
                self.preview_save(serde_json::from_value(args).map_err(|_| Fault::Invalid)?)?
            }
            "search_models" => {
                let Query { term } = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                let grant = self.search.as_ref().ok_or(Fault::Restricted)?;
                if grant.term != term {
                    return Err(Fault::Restricted);
                }
                grant
                    .result
                    .get_or_init(|| grant.fetch(&self.context, &self.identity))
                    .clone()?
            }
            "apply_plan" => {
                self.submit(serde_json::from_value(args).map_err(|_| Fault::Invalid)?)?
            }
            "get_job" if self.selected_job.is_some() => {
                if args != json!({"job":"current"}) {
                    return Err(Fault::Restricted);
                }
                self.job_preview(self.selected_job.as_deref().ok_or(Fault::Restricted)?)?
            }
            "get_job" | "cancel_job" => self.jobs.status(
                &self.context,
                serde_json::from_value(args).map_err(|_| Fault::Invalid)?,
                name == "cancel_job",
            )?,
            "request_approval" => {
                self.request(serde_json::from_value(args).map_err(|_| Fault::Invalid)?)?
            }
            "list_models" => {
                let _: Empty = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                let models = self.context.list()?;
                if models.len() > 512 {
                    return Err(Fault::Unsupported);
                }
                json!({"models":models.into_iter().filter(|m|m.confirmed).map(|m|json!({"model_id":m.id,"bytes":m.total_bytes})).collect::<Vec<_>>()})
            }
            "list_drives" => {
                let _: Empty = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                json!({"drives":[{"scope":"selected","free_bytes":self.context.free_space()?}]})
            }
            "check_fit" => {
                let f: Fit = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                records::id(&f.model_id).map_err(|_| Fault::Invalid)?;
                if !self
                    .context
                    .list()?
                    .iter()
                    .any(|m| m.id == f.model_id && m.confirmed)
                {
                    return Err(Fault::Restricted);
                }
                let fit = self
                    .context
                    .fit(Some(&f.model_id), Some(&f.on), f.context)?;
                json!({"measured":false,"estimates":fit.estimates.into_iter().map(|e|e.estimate).collect::<Vec<_>>()})
            }
            "get_log" | "plan_add" => {
                let _: Empty = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                if name == "get_log" {
                    self.recent()?
                } else {
                    self.add_preview()?
                }
            }
            "plan_remove" if self.full() => {
                let r: RemoveSelection =
                    serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                self.preview(
                    name,
                    Selected {
                        model_id: r.model_id,
                    },
                    r.now,
                )?
            }
            "plan_shrink" => {
                self.shrink(serde_json::from_value(args).map_err(|_| Fault::Invalid)?)?
            }
            "plan_check" | "plan_remove" | "plan_copy" => self.preview(
                name,
                serde_json::from_value(args).map_err(|_| Fault::Invalid)?,
                false,
            )?,
            "plan_set" => {
                let s: Set = serde_json::from_value(args).map_err(|_| Fault::Invalid)?;
                let p = self.context.space_plan(&s.size, &s.uses, false)?;
                let copies = p
                    .copies
                    .iter()
                    .filter(|c| c.proposed)
                    .try_fold(0u64, |sum, c| {
                        sum.checked_add(c.peak_bytes).ok_or(Fault::Invalid)
                    })?;
                let remaining = p
                    .capacity_bytes
                    .saturating_sub(p.reserve_bytes)
                    .checked_sub(copies)
                    .and_then(|n| n.checked_sub(p.new_peak_bytes))
                    .ok_or(Fault::Invalid)?;
                // Only report aggregate costs and canonical guide goals. A copy
                // grant does not select a destination for this hypothetical set.
                json!({
                    "capacity_bytes":p.capacity_bytes, "reserve_bytes":p.reserve_bytes,
                    "reserve_shortfall_bytes":p.reserve_bytes.saturating_sub(p.capacity_bytes),
                    "proposed_copy_bytes":copies, "new_peak_bytes":p.new_peak_bytes,
                    "remaining_bytes":remaining, "extra_device_bytes":p.extra_device_bytes,
                    "uses":p.uses, "uncovered":p.uncovered, "observed_utc":p.observed_utc,
                    "engine_bytes":p.engine_bytes, "refresh_required":p.refresh_required,
                    "destination_verified":p.destination_verified, "preview_only":true,
                    "execution":false, "network":false
                })
            }
            _ => return Err(Fault::Restricted),
        };
        if self.context.scope()? != self.identity || result.to_string().len() > 131072 {
            return Err(Fault::Changed);
        }
        Ok(result)
    }
}
impl Context {
    fn scope(&self) -> Result<String> {
        self.scope_at(self.local(false)?.as_ref())
    }
    fn scope_at(&self, local: Option<&Directory>) -> Result<String> {
        let v = self.open()?;
        let root = v.root.identity();
        let profile = if let Some(dir) = local {
            let object = dir.identity();
            let host = optional(dir.local_id(false))?;
            dir.require_local_write()?;
            Some((object.device, object.inode, host))
        } else {
            None
        };
        v.root.verify()?;
        digest(&(
            "mcp-scope-v2",
            v.id,
            v.descriptor_digest(),
            root.device,
            root.inode,
            profile,
        ))
    }
}

const DAILY: u64 = 50_000_000_000;
#[derive(Default, PartialEq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    day: i64,
    spent: u64,
    outstanding: std::collections::BTreeMap<String, u64>,
}
#[derive(serde::Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Excess {
    day: i64,
    total: u64,
    requested: u64,
    ledger: String,
}
impl Excess {
    pub fn total(&self) -> u64 {
        self.total
    }
    pub fn limit(&self) -> u64 {
        DAILY
    }
    pub fn requested(&self) -> u64 {
        self.requested
    }
}
impl Ledger {
    fn totals(&self) -> Result<(u64, u64)> {
        if self.day < 0 || self.outstanding.len() > 4096 {
            return Err(Fault::Damage);
        }
        let reserved = self.outstanding.values().try_fold(0u64, |sum, &amount| {
            if amount == 0 {
                return Err(Fault::Damage);
            }
            sum.checked_add(amount).ok_or(Fault::Damage)
        })?;
        let total = self.spent.checked_add(reserved).ok_or(Fault::Damage)?;
        Ok((reserved, total))
    }

    fn advance(&mut self, day: i64) -> Result<()> {
        if day < self.day {
            return Err(Fault::Changed);
        }
        if day > self.day {
            self.day = day;
            self.spent = 0
        }
        Ok(())
    }
    fn excess(&self, n: u64) -> Result<Option<Excess>> {
        let total = self
            .outstanding
            .values()
            .try_fold(self.spent, |a, b| a.checked_add(*b))
            .and_then(|a| a.checked_add(n))
            .ok_or(Fault::Restricted)?;
        if total <= DAILY || n == 0 {
            return Ok(None);
        }
        Ok(Some(Excess {
            day: self.day,
            total,
            requested: n,
            ledger: digest(self)?,
        }))
    }
    fn reserve(&mut self, id: &str, n: u64, permit: Option<&Excess>) -> Result<()> {
        if n == 0 || self.outstanding.len() >= 4096 || self.outstanding.contains_key(id) {
            return Err(Fault::Invalid);
        }
        if self.excess(n)?.as_ref() != permit {
            return Err(Fault::Restricted);
        }
        self.outstanding.insert(id.into(), n);
        Ok(())
    }
    fn settle(&mut self, id: &str, actual: u64) -> Result<()> {
        let limit = self.outstanding.get(id).ok_or(Fault::Replay)?;
        if actual > *limit {
            return Err(Fault::Restricted);
        }
        self.spent = self.spent.checked_add(actual).ok_or(Fault::Restricted)?;
        self.outstanding.remove(id);
        Ok(())
    }
}
/// Not serialisable or accessible to a tool. Each attempt, including retries,
/// must reserve before transferring. Dropped receipts keep their full charge.
pub struct Reservation {
    home: PathBuf,
    local: Directory,
    host: Uuid,
    id: String,
}
fn read_ledger(local: &Directory) -> Result<(Ledger, bool, Option<Stamp>)> {
    let mut stamp = None;
    let mut ledger: Ledger = if let Some(file) = optional(local.read("usage.json"))? {
        local.require_private_data("usage.json")?;
        stamp = Some(Stamp::read(&file)?);
        let mut data = Vec::new();
        (&file)
            .take(1_048_577)
            .read_to_end(&mut data)
            .map_err(|_| Fault::Storage)?;
        if data.len() > 1_048_576 || Some(Stamp::read(&file)?) != stamp {
            return Err(Fault::Damage);
        }
        serde_json::from_value(records::parse(&data).map_err(|_| Fault::Damage)?)
            .map_err(|_| Fault::Damage)?
    } else {
        Ledger::default()
    };
    // Reject impossible persisted accounting before a rollover or recovery
    // could hide a zero charge or an overflow.
    ledger.totals()?;
    ledger.advance(Timestamp::now().as_second().div_euclid(86400))?;
    // Only job reservations use the plan ID. A process holding the
    // authenticated claim lease still owns its charge across UTC days.
    let outstanding = ledger.outstanding.len();
    for key in ledger.outstanding.keys().cloned().collect::<Vec<_>>() {
        let id = records::id(&key).map_err(|_| Fault::Damage)?;
        if local.worker_started(id)? && !local.worker_running(id)? {
            let actual = approval::interrupted_charge(
                local,
                id,
                *ledger.outstanding.get(&key).ok_or(Fault::Damage)?,
            )?;
            ledger.settle(&key, actual)?;
        }
    }
    let recovered = ledger.outstanding.len() != outstanding;
    if optional(local.read("usage.json"))?
        .as_ref()
        .map(Stamp::read)
        .transpose()?
        != stamp
    {
        return Err(Fault::Changed);
    }
    Ok((ledger, recovered, stamp))
}
impl Reservation {
    fn accounting(&self, op: impl FnOnce(&mut Ledger) -> Result<()>) -> Result<()> {
        let local = &self.local;
        let verify = || {
            local.require_local_write()?;
            if Directory::absolute(&self.home)?.identity() != local.identity()
                || local.local_id(false)? != self.host
            {
                return Err(Failure::io(std::io::ErrorKind::InvalidData));
            }
            Ok(())
        };
        verify()?;
        let lock = local.lock(self.host)?;
        let (mut ledger, recovered, stamp) = read_ledger(local)?;
        // Keep a conservative recovery even if the new request is refused.
        // A failed operation must never persist its own partial mutations.
        let encode = |value: &Ledger| serde_json::to_vec(value).map_err(|_| Fault::Storage);
        let fallback = recovered.then(|| encode(&ledger)).transpose()?;
        match op(&mut ledger) {
            Ok(()) => lock.save_usage(stamp, &encode(&ledger)?, verify)?,
            Err(error) => {
                if let Some(data) = fallback {
                    lock.save_usage(stamp, &data, verify)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn settle(self, actual: u64) -> Result<()> {
        self.accounting(|ledger| ledger.settle(&self.id, actual))
    }
}
impl Context {
    pub fn reserve_transfer(&self, max_bytes: u64) -> Result<Reservation> {
        self.reserve_with_id(Uuid::now_v7(), max_bytes, None, None)
    }
    fn reserve_with_id(
        &self,
        id: Uuid,
        max_bytes: u64,
        permit: Option<&Excess>,
        expected: Option<(&Directory, Uuid)>,
    ) -> Result<Reservation> {
        let local = Directory::absolute(&self.home)?;
        let host = match expected {
            Some((profile, host)) => {
                if profile.identity() != local.identity() {
                    return Err(Fault::Changed);
                }
                host
            }
            None => local.local_id(true)?,
        };
        let reservation = Reservation {
            home: self.home.clone(),
            local,
            host,
            id: id.to_string(),
        };
        reservation.accounting(|ledger| ledger.reserve(&reservation.id, max_bytes, permit))?;
        Ok(reservation)
    }
}
#[test]
fn quota_midnight_and_replay() -> Result<()> {
    let mut ledger = Ledger::default();
    ledger.advance(1)?;
    ledger.reserve("a", DAILY - 1, None)?;
    assert!(ledger.reserve("b", 2, None).is_err());
    ledger.advance(2)?;
    assert!(ledger.reserve("b", 2, None).is_err());
    ledger.settle("a", 10)?;
    assert!(ledger.settle("a", 0).is_err());
    assert!(ledger.advance(1).is_err());
    ledger.reserve("b", DAILY - 10, None)?;
    assert!(ledger.reserve("c", 1, None).is_err());
    Ok(())
}

#[test]
fn exact_overage_invalidated_by_rollover_and_other_claims() -> Result<()> {
    let mut ledger = Ledger::default();
    ledger.advance(7)?;
    ledger.reserve("a", DAILY, None)?;
    let permit = ledger.excess(4)?.ok_or(Fault::Invalid)?;
    assert!(ledger.reserve("b", 5, Some(&permit)).is_err());
    ledger.advance(8)?;
    assert!(ledger.reserve("b", 4, Some(&permit)).is_err());
    let today = ledger.excess(4)?.ok_or(Fault::Invalid)?;
    ledger.settle("a", DAILY)?;
    assert!(ledger.reserve("b", 4, Some(&today)).is_err());
    let fresh = ledger.excess(4)?.ok_or(Fault::Invalid)?;
    ledger.reserve("b", 4, Some(&fresh))?;
    assert!(ledger.reserve("c", 4, Some(&fresh)).is_err());
    assert!(ledger.excess(u64::MAX).is_err());
    Ok(())
}

#[cfg(all(test, feature = "https"))]
#[test]
fn listing_grant_limits_schema_and_dispatch() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-listing-{}", Uuid::now_v7());
    Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(name);
    let home = path.join("home");
    let vault = path.join("vault");
    let cx = Context::new(home.clone(), vault.clone(), true)?;
    let create = cx.plan(Input::Create {
        name: "demo".into(),
    })?;
    cx.apply(&create.input, &create, Approval::script(&create), |_| {})?;
    let all = Look::new(home.clone(), vault.clone(), true)?.helper_specs();
    for (scope, allowed) in [("models", "list_models"), ("drives", "list_drives")] {
        let look = Look::listing(home.clone(), vault.clone(), scope)?;
        assert_eq!(
            look.helper_specs()
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>(),
            [allowed]
        );
        assert!(look.helper_call(allowed, json!({}))?.get(scope).is_some());
        assert!(look.helper_call(allowed, json!({"other":true})).is_err());
        for spec in &all {
            if spec.name != allowed {
                assert_eq!(
                    look.helper_call(spec.name, json!({})),
                    Err(Fault::Restricted)
                );
                assert_eq!(look.call(spec.name, json!({})), Err(Fault::Restricted));
            }
        }
    }
    assert!(Look::listing(home, vault, "inventory").is_err());
    Ok(())
}
