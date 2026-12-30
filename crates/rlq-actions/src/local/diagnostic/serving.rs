//! One-use local client consent. Neither a diagnostic grant nor a serialized
//! routing preview is authority to execute an engine or receive a credential.
use super::*;
use rlq_engine::{
    release::{Candidate, Qualification},
    supervision::ReviewedClient,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod pair;
mod scheduled;
pub use pair::ServingPair;
use pair::SessionRequest;
#[cfg(test)]
pub(super) mod tests;

#[derive(Clone)]
pub struct ServingSelection {
    pub client: Client,
    pub port: Option<u16>,
    pub context: u32,
    pub version: String,
    pub verification_key: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parent: u32,
    home: PathBuf,
    vault: PathBuf,
    vault_id: String,
    model_id: String,
    client: String,
    port: Option<u16>,
    context: u32,
    version: String,
    key: String,
    id: String,
    issued: i64,
    hash: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    hash: String,
    port: u16,
    file: String,
    fingerprint: [u8; 32],
}

struct Scope {
    model: Model,
    policy: String,
    baseline: String,
    generation: String,
    port: u16,
    idle_minutes: u16,
    caller_port: Option<u16>,
    profile_bytes: u64,
    workspace_bytes: u64,
}

impl Scope {
    fn capture(cx: &Context, model: &Model, port: Option<u16>, runtime_bytes: u64) -> Result<Self> {
        let vault = cx.open()?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        let generation = vault.generation(&cx.vault)?;
        let (temporary, workspace_bytes, free) = DiagnosticSession::storage()?;
        // Reserve a separate client session, including the larger pinned executable.
        let workspace_bytes = workspace_bytes
            .checked_mul(2)
            .and_then(|n| {
                n.checked_add(
                    Client::ClaudeCode
                        .protocol()
                        .apple_image()
                        .bytes
                        .max(Client::Codex.protocol().apple_image().bytes),
                )
            })
            .ok_or(Fault::Invalid)?;
        let (unit, available) = local.available()?;
        let profile_bytes = runtime_bytes.checked_add(unit).ok_or(Fault::Invalid)?;
        combined_space([
            (local.identity().device, profile_bytes, available),
            (temporary.device, workspace_bytes, free),
        ])?;
        Ok(Self {
            model: model.clone(),
            policy: policy(cx, &vault, &local, &model.id)?,
            baseline: baseline(&vault, &local, &model.id)?,
            port: cx.gateway_port(port)?,
            idle_minutes: preferences::idle_minutes(&local)?.unwrap_or(DEFAULT_IDLE_MINUTES),
            caller_port: port,
            generation: generation.handoff_digest()?,
            profile_bytes,
            workspace_bytes,
        })
    }

    fn verify(&self, cx: &Context) -> Result<()> {
        let (vault, dir, model) = cx.resolve(&self.model.id)?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if model != self.model
            || !model.confirmed
            || self.port != cx.gateway_port(self.caller_port)?
            || self.idle_minutes
                != preferences::idle_minutes(&local)?.unwrap_or(DEFAULT_IDLE_MINUTES)
            || self.policy != policy(cx, &vault, &local, &model.id)?
            || self.baseline != baseline(&vault, &local, &model.id)?
            || self.generation != vault.generation(&cx.vault)?.handoff_digest()?
        {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        Ok(())
    }
}

struct Approval {
    issued: i64,
    started: Instant,
    hash: String,
    view: Value,
}

impl Approval {
    fn create(
        scope: &Scope,
        observed: &str,
        id: String,
        issued: i64,
        mut view: Value,
    ) -> Result<Self> {
        records::id(&id).map_err(|_| Fault::Invalid)?;
        let fields = view.as_object_mut().ok_or(Fault::Invalid)?;
        fields.insert("plan_id".into(), json!(id));
        fields.insert("created_at".into(), json!(issued));
        fields.insert(
            "expires_at".into(),
            json!(issued.checked_add(LIFETIME).ok_or(Fault::Invalid)?),
        );
        let hash = digest(&(
            "offline-client-session-v1",
            &view,
            observed,
            &scope.policy,
            &scope.baseline,
            &scope.generation,
            scope.caller_port,
            scope.idle_minutes,
        ))?;
        view.as_object_mut()
            .ok_or(Fault::Invalid)?
            .insert("plan_hash".into(), json!(hash));
        Ok(Self {
            issued,
            started: Instant::now(),
            hash,
            view,
        })
    }

    fn confirm(&self, displayed: &str, allow: bool, now: i64) -> Result<()> {
        if !allow {
            return Err(Fault::Cancelled);
        }
        if displayed != self.hash {
            return Err(Fault::Changed);
        }
        if !(self.issued..self.issued.checked_add(LIFETIME).ok_or(Fault::Invalid)?).contains(&now)
            || self.started.elapsed() >= Duration::from_secs(LIFETIME as u64)
        {
            return Err(Fault::Expired);
        }
        Ok(())
    }
}

pub struct ServingReview {
    cx: Context,
    inputs: rlq_engine::inputs::InputSummary,
    review: ReviewedClient,
    scope: Scope,
    approval: Approval,
    signer: String,
    request: Request,
}

impl Context {
    /// A private read-only review, including an exact release and verified model.
    pub fn review_serving(
        self,
        vault_id: &str,
        model_id: &str,
        selection: ServingSelection,
    ) -> Result<ServingReview> {
        let request = Request {
            parent: std::process::id(),
            home: self.home.clone(),
            vault: self.vault.clone(),
            vault_id: vault_id.into(),
            model_id: model_id.into(),
            client: match selection.client {
                Client::Codex => "codex",
                Client::ClaudeCode => "claude-code",
            }
            .into(),
            port: selection.port,
            context: selection.context,
            version: selection.version,
            key: selection.verification_key,
            id: Uuid::now_v7().to_string(),
            issued: Timestamp::now().as_second(),
            hash: String::new(),
        };
        self.prepare_serving(request)
    }

    fn prepare_serving(self, mut request: Request) -> Result<ServingReview> {
        if !self.offline || self.kit.is_some() || !matches!(self.caller.as_str(), "cli" | "desktop")
        {
            return Err(Fault::Restricted);
        }
        if request.context == 0
            || request.port == Some(0)
            || records::id(&request.vault_id).is_err()
            || records::id(&request.model_id).is_err()
            || records::id(&request.id).is_err()
        {
            return Err(Fault::Invalid);
        }
        let client = Client::parse(&request.client)?;
        Self::validate_runtime_key(&request.key, Some(&request.version))?;
        let (v, dir, model) = self.resolve(&request.model_id)?;
        if v.id.to_string() != request.vault_id || model.id != request.model_id || !model.confirmed
        {
            return Err(Fault::Changed);
        }
        let generation = v.generation(&self.vault)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let policy_before = policy(&self, &v, &local, &model.id)?;
        let baseline_before = baseline(&v, &local, &model.id)?;
        let port = self.gateway_port(request.port)?;
        let check = disk::inspect(&v, &local, &dir)?;
        if check.pin.model.to_string() != model.id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        let observed = check.observation.clone();
        let (row, selected) =
            self.assess_selection(&v, &dir, model.clone(), check, Some(request.context.into()))?;
        let inputs = row.inputs.ok_or(Fault::Unsupported)?;
        if inputs.context != request.context {
            return Err(Fault::Changed);
        }
        let protocol = client.protocol();
        let review = ReviewedClient::review(
            selected.ok_or(Fault::Unsupported)?,
            &self.home,
            &request.version,
            &request.key,
            protocol,
            port,
        )
        .map_err(|_| Fault::Restricted)?;
        let runtime = review.candidate();
        if runtime.qualification != Qualification::Matched
            || !match client {
                Client::Codex => runtime.capabilities.codex,
                Client::ClaudeCode => runtime.capabilities.claude_code,
            }
            || !runtime.pinned
            || !runtime.cache_verified
            || runtime.version != request.version
            || runtime.launch_authorized
            || runtime.loader_verified
            || !runtime.local_space_sufficient
        {
            return Err(Fault::Restricted);
        }
        let scope = Scope::capture(&self, &model, request.port, runtime.session_peak_bytes)?;
        if scope.port != port || scope.policy != policy_before || scope.baseline != baseline_before
        {
            return Err(Fault::Changed);
        }
        let view = presentation(&self, &scope, &request.vault_id, client, &inputs, runtime)?;
        let approval =
            Approval::create(&scope, &observed, request.id.clone(), request.issued, view)?;
        if request.hash.is_empty() {
            request.hash.clone_from(&approval.hash);
        }
        approval.confirm(&request.hash, true, Timestamp::now().as_second())?;
        scope.verify(&self)?;
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        Ok(ServingReview {
            cx: self,
            inputs,
            review,
            scope,
            approval,
            signer: v.public_key.clone(),
            request,
        })
    }
}

fn presentation(
    cx: &Context,
    scope: &Scope,
    vault: &str,
    client: Client,
    inputs: &rlq_engine::inputs::InputSummary,
    runtime: &Candidate,
) -> Result<Value> {
    Ok(json!({
        "action":"serve.text-v1", "version":1, "caller":cx.caller, "vault_id":vault,
        "model_id":scope.model.id,"model":scope.model.name,"content_id":scope.model.content_id,
        "inputs":inputs, "runtime":runtime, "port":scope.port,"address":"127.0.0.1",
        "client_image":client.protocol().apple_image(),"turns":1,"timeout_seconds":120,
        "routing":client.routing(&scope.model.name,scope.port,inputs.context.into())?,
        "execution":true, "loopback_only":true, "history":false, "tools":false, "record_measurement":false,
        "profile_budget_bytes":scope.profile_bytes,"workspace_budget_bytes":scope.workspace_bytes,"reserve_bytes":RESERVE
    }))
}

impl Ready {
    // Only a basename travels through the private control socket. Match the
    // listener's actual key even if a different valid file replaced it.
    fn use_client(
        self,
        cx: &Context,
        scope: &Scope,
        hash: &str,
        live: &dyn Fn() -> bool,
        run: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<()>,
    ) -> Result<()> {
        if self.hash != hash || self.port != scope.port {
            return Err(Fault::Changed);
        }
        scope.verify(cx)?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        let id = cx.open()?.id;
        let stamp = local.gateway_stamp(id, &self.file)?;
        let secret = local.read_gateway(id, &self.file, &stamp)?;
        if records::digest_bytes(secret.as_ref()) != self.fingerprint {
            return Err(Fault::Changed);
        }
        let current = || {
            live()
                && local.verify().is_ok()
                && local
                    .read_gateway(id, &self.file, &stamp)
                    .is_ok_and(|key| records::digest_bytes(key.as_ref()) == self.fingerprint)
        };
        if !current() {
            return Err(Fault::Cancelled);
        }
        run(
            std::str::from_utf8(secret.as_ref()).map_err(|_| Fault::Changed)?,
            &current,
        )?;
        if !current() {
            return Err(Fault::Cancelled);
        }
        scope.verify(cx)
    }
}

fn validate_prompt(prompt: &str) -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err(Fault::Unsupported);
    }
    if prompt.trim().is_empty()
        || prompt.len() > 65536
        || prompt
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Fault::Invalid);
    }
    Ok(())
}

impl ServingReview {
    pub fn plan(&self) -> &Value {
        &self.approval.view
    }

    /// One text turn. A response is returned only after revocation and cleanup.
    pub fn approve_prompt(
        self,
        displayed: &str,
        allow: bool,
        live: &(dyn Fn() -> bool + Sync),
        prompt: &str,
    ) -> Result<String> {
        if self.cx.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.run_approved(displayed, allow, live, prompt)
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn is_desktop_review(&self) -> bool {
        self.cx.caller == "desktop"
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn expired(&self) -> bool {
        self.approval
            .confirm(&self.approval.hash, true, Timestamp::now().as_second())
            .is_err()
    }

    pub(super) fn run_approved(
        self,
        displayed: &str,
        allow: bool,
        live: &(dyn Fn() -> bool + Sync),
        prompt: &str,
    ) -> Result<String> {
        self.approval
            .confirm(displayed, allow, Timestamp::now().as_second())?;
        validate_prompt(prompt)?;
        let client = Client::parse(&self.request.client)?;
        let mut answer = None;
        let run = |key: &str, current: &dyn Fn() -> bool| {
            answer = Some(launch(
                client,
                &self.scope.model.name,
                self.scope.port,
                self.request.context,
                prompt,
                key,
                current,
            )?);
            Ok(())
        };
        let confirm = || {
            self.approval
                .confirm(displayed, allow, Timestamp::now().as_second())?;
            self.scope.verify(&self.cx)?;
            self.review.verify().map_err(|_| Fault::Changed)
        };
        confirm()?;
        handoff::serve(
            &self.cx,
            &self.signer,
            displayed,
            &SessionRequest::Single(Box::new(self.request.clone())),
            live,
            confirm,
            |ready: Ready, current| {
                self.approval
                    .confirm(displayed, allow, Timestamp::now().as_second())?;
                ready.use_client(&self.cx, &self.scope, displayed, current, run)
            },
        )?;
        answer.ok_or(Fault::Changed)
    }

    fn execute_relay(self, watcher: Watcher) -> Result<()> {
        let Self {
            cx,
            approval,
            scope,
            review,
            request,
            ..
        } = self;
        let confirm = |watcher: &Watcher| {
            scope.verify(&cx)?;
            approval.confirm(&request.hash, true, Timestamp::now().as_second())?;
            watcher.ensure_owner().map_err(|_| Fault::Cancelled)
        };
        confirm(&watcher)?;
        let mut session = DiagnosticSession::create()?;
        let attempt = (|| {
            let launch = review.bind(session.path()).map_err(|_| Fault::Changed)?;
            session.verify()?;
            confirm(&watcher)?;
            launch
                .run_relay(watcher, &cx.vault, &request.hash)
                .map_err(|_| Fault::Restricted)
        })();
        session.remove()?;
        attempt
    }
}

fn review_context(request: &Request, desktop: bool) -> Result<Context> {
    if desktop {
        Context::desktop(request.home.clone(), request.vault.clone())
    } else {
        Context::new(request.home.clone(), request.vault.clone(), true)
    }
}

fn worker(desktop: bool, relay: bool) -> Result<()> {
    let (socket, request) = if relay {
        handoff::relay::channel::<Request>()?
    } else {
        let (socket, session) = handoff::serving_channel::<SessionRequest>()?;
        match session {
            SessionRequest::Single(request) => (socket, *request),
            SessionRequest::Pair {
                targets,
                fingerprints,
            } => return pair::worker(socket, *targets, fingerprints, desktop),
        }
    };
    if request.hash.is_empty() {
        return Err(Fault::Invalid);
    }
    let cx = review_context(&request, desktop)?;
    let owner = request.parent;
    let review = cx.prepare_serving(request)?;
    if relay {
        let watcher = handoff::relay::authenticate(
            socket,
            &review.cx,
            &review.signer,
            owner,
            &review.approval.hash,
        )?;
        return review.execute_relay(watcher);
    }
    let watcher = handoff::serving_authenticate(
        socket,
        &review.cx,
        &review.signer,
        owner,
        &review.approval.hash,
    )?;
    scheduled::execute(review, watcher)
}

pub fn serving_worker(desktop: bool) -> u8 {
    match worker(desktop, false) {
        Ok(()) => 0,
        Err(f) => f.status().0,
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn launch(
    client: Client,
    model: &str,
    port: u16,
    context: u32,
    prompt: &str,
    key: &str,
    current: &dyn Fn() -> bool,
) -> Result<String> {
    let source = match client {
        Client::Codex => PathBuf::from("/opt/homebrew/bin/codex"),
        Client::ClaudeCode => directories::BaseDirs::new()
            .ok_or(Fault::Missing)?
            .home_dir()
            .join(".local/bin/claude"),
    };
    let turn = rlq_engine::supervision::ClientTurn {
        model,
        port,
        context,
        prompt,
    };
    client
        .protocol()
        .ask_local(&source, turn, key, current)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::Interrupted => Fault::Cancelled,
            std::io::ErrorKind::NotFound => Fault::Missing,
            _ => Fault::Restricted,
        })
}
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn launch(
    _: Client,
    _: &str,
    _: u16,
    _: u32,
    _: &str,
    _: &str,
    _: &dyn Fn() -> bool,
) -> Result<String> {
    Err(Fault::Unsupported)
}

pub fn relay_worker(desktop: bool) -> u8 {
    match worker(desktop, true) {
        Ok(()) => 0,
        Err(f) => f.status().0,
    }
}
