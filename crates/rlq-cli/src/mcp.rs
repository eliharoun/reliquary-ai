//! Protocol binding only. All tool selection and callbacks belong to actions.
use super::*;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
use std::sync::Arc;
use tokio::sync::Semaphore;

struct Session {
    actions: Arc<Look>,
    work: Arc<Semaphore>,
    control: Arc<Semaphore>,
}
impl ServerHandler for Session {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        config.server_info.title = Some("Reliquary AI".into());
        config.server_info.version = env!("CARGO_PKG_VERSION").into();
        config
    }
    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        if request.and_then(|r| r.cursor).is_some() {
            return Err(ErrorData::invalid_params(t("agent-invalid"), None));
        }
        let mut tools = vec![];
        for spec in self.actions.tools() {
            let schema = spec
                .schema
                .as_object()
                .ok_or_else(|| ErrorData::internal_error(t("agent-invalid"), None))?;
            tools.push(
                Tool::new(spec.name, t(spec.description), schema.clone()).with_annotations(
                    ToolAnnotations::new()
                        .read_only(spec.read_only())
                        .destructive(spec.destructive())
                        .idempotent(spec.read_only())
                        .open_world(self.actions.external(&spec)),
                ),
            );
        }
        Ok(ListToolsResult::with_all_items(tools))
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        // Preserve serial planning and submission. Reserve another worker
        // for control requests so a slow Hub or vault cannot stall stdio.
        let capacity = match request.name.as_ref() {
            "list_drives" | "get_job" | "cancel_job" => &self.control,
            _ => &self.work,
        };
        let permit = capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| ErrorData::internal_error(t("agent-busy"), None))?;
        let actions = self.actions.clone();
        let args = Value::Object(request.arguments.unwrap_or_default());
        let reply = tokio::task::spawn_blocking(move || {
            // A cancelled transport future must not release the permit while
            // its blocking operation is still using the session.
            let _permit = permit;
            actions.call(&request.name, args)
        })
        .await
        .map_err(|_| ErrorData::internal_error(t("agent-invalid"), None))?
        .map_err(|_| ErrorData::invalid_params(t("agent-invalid"), None))?;
        Ok(CallToolResult::structured(reply).into())
    }
}
pub(super) fn run(o: &Options) -> Result<()> {
    let Some(Cmd::Mcp {
        level,
        allow_inventory,
        allow_search,
        allow_save,
        disclose_to,
        allow_log,
        copy_to,
        add_from,
        install: None,
    }) = &o.command
    else {
        return Err(Fault::Invalid);
    };
    if !matches!(level.as_str(), "look" | "save" | "full")
        || o.json
        || o.yes
        || o.dry_run
        || o.permanently
        || o.kit.is_some()
        || o.apply_plan.is_some()
        || o.details
    {
        return Err(Fault::Restricted);
    }
    let scope = o.vault.clone().ok_or(Fault::Invalid)?;
    let session = Look::new(local::home_path()?, scope, *allow_inventory)?
        .with_previews(*allow_log, copy_to.as_deref(), add_from.as_deref())?
        .with_network(
            allow_search.as_deref(),
            allow_save.as_deref(),
            disclose_to.as_deref(),
            o.offline,
        )?;
    let actions = if level != "look" {
        session.delegated(level == "full")?
    } else {
        session
    };
    let server = Session {
        actions: Arc::new(actions),
        work: Arc::new(Semaphore::new(1)),
        control: Arc::new(Semaphore::new(1)),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Storage)?;
    runtime.block_on(async {
        let service = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|_| Fault::Invalid)?;
        service.waiting().await.map_err(|_| Fault::Storage)?;
        Ok(())
    })
}
