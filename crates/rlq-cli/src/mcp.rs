//! Protocol binding only. All tool selection and callbacks belong to actions.
use super::*;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
struct Session(Look);
impl ServerHandler for Session {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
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
        for spec in self.0.tools() {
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
                        .open_world(self.0.external(&spec)),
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
        // Hub metadata uses a private blocking runtime. Keep it off the
        // transport executor and bound each call to one joined thread.
        let args = Value::Object(request.arguments.unwrap_or_default());
        let call = || self.0.call(&request.name, args);
        let reply = if matches!(request.name.as_ref(), "plan_save" | "request_approval") {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, call)
                    .map_err(|_| Fault::Busy)?
                    .join()
                    .map_err(|_| Fault::Storage)?
            })
        } else {
            call()
        }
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
    let server = Session(if level != "look" {
        session.delegated(level == "full")?
    } else {
        session
    });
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
