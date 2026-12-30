//! The owner and watcher independently reconstruct a single, offline selection.
//! No prompt crosses the channel until the matching authenticated worker is ready.
use super::diagnostic::handoff::relay;
use super::*;
use rlq_engine::{
    gateway::{Denied, Gateway},
    release::Qualification,
    supervision::ReviewedChat,
};
use rlq_vault::fsx::DiagnosticSession;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    time::{Duration, Instant},
};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod desktop;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use desktop::DesktopVaultChat;
mod wire;
use wire::Wire;
mod stream;
use stream::Conversation;
#[cfg(test)]
mod tests;

const APPROVAL: Duration = Duration::from_secs(1800);

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Selection {
    vault_id: String,
    model_id: String,
    content: String,
    inputs_sha256: String,
    context: u32,
    version: String,
    manifest: String,
    target: String,
    signer: String,
    workspace_bytes: u64,
    host_signer: String,
    policy: String,
    baseline: String,
    scope: String,
}

impl Selection {
    fn capture(
        cx: &Context,
        model_id: &str,
        context: u32,
        version: &str,
        key: &str,
    ) -> Result<(Self, ReviewedChat, String)> {
        if !cx.offline || cx.kit.is_some() || !matches!(cx.caller.as_str(), "cli" | "desktop") {
            return Err(Fault::Restricted);
        }
        if records::id(model_id).is_err() || context == 0 {
            return Err(Fault::Invalid);
        }
        Context::validate_runtime_key(key, Some(version))?;
        let (vault, dir, model, check) = cx.scan(model_id)?;
        if model.id != model_id
            || check.pin.model.to_string() != model_id
            || check.pin.content != model.content_id
        {
            return Err(Fault::Changed);
        }
        let local = cx.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let generation = vault.generation(&cx.vault)?;
        let policy = diagnostic::policy(cx, &vault, &local, model_id)?;
        let baseline = diagnostic::baseline(&vault, &local, model_id)?;
        let observation = check.observation.clone();
        let (row, selected) =
            cx.assess_selection(&vault, &dir, model.clone(), check, Some(context.into()))?;
        let inputs = row.inputs.ok_or(Fault::Unsupported)?;
        if inputs.context != context {
            return Err(Fault::Changed);
        }
        let review =
            ReviewedChat::review(selected.ok_or(Fault::Unsupported)?, &cx.home, version, key)
                .map_err(|_| Fault::Restricted)?;
        let runtime = review.candidate();
        if runtime.qualification != Qualification::Matched
            || !runtime.capabilities.chat
            || !runtime.pinned
            || !runtime.cache_verified
            || runtime.version != version
            || runtime.launch_authorized
            || runtime.loader_verified
            || !runtime.local_space_sufficient
        {
            return Err(Fault::Restricted);
        }
        let (temp, needed, free) = DiagnosticSession::storage()?;
        let (unit, available) = local.available()?;
        let profile = runtime
            .session_peak_bytes
            .checked_add(unit)
            .ok_or(Fault::Invalid)?;
        diagnostic::combined_space([
            (local.identity().device, profile, available),
            (temp.device, needed, free),
        ])?;
        let scope = digest(&(
            "vault-chat-selection-v1",
            &model,
            observation,
            &inputs,
            runtime,
            generation.handoff_digest()?,
            profile,
            temp,
            needed,
        ))?;
        let pin = Self {
            vault_id: vault.id.to_string(),
            model_id: model.id,
            content: model.content_id,
            inputs_sha256: inputs.inputs_sha256,
            context,
            version: version.into(),
            manifest: runtime.manifest_sha256.clone(),
            target: runtime.target.clone(),
            signer: runtime.signer.clone(),
            workspace_bytes: profile.checked_add(needed).ok_or(Fault::Invalid)?,
            host_signer: vault.public_key.clone(),
            policy,
            baseline,
            scope,
        };
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        pin.verify(cx)?;
        review.verify().map_err(|_| Fault::Changed)?;
        Ok((pin, review, model.name))
    }

    fn verify(&self, cx: &Context) -> Result<()> {
        let vault = cx.open()?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if vault.id.to_string() != self.vault_id
            || vault.public_key != self.host_signer
            || diagnostic::policy(cx, &vault, &local, &self.model_id)? != self.policy
            || diagnostic::baseline(&vault, &local, &self.model_id)? != self.baseline
        {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parent: u32,
    home: PathBuf,
    vault: PathBuf,
    caller: String,
    key: String,
    pin: Selection,
    id: String,
    issued: i64,
    history: bool,
    browser: bool,
}
impl Request {
    fn proof(&self) -> Result<String> {
        if self.parent == 0
            || records::id(&self.id).is_err()
            || self.issued <= 0
            || !matches!(self.caller.as_str(), "cli" | "desktop")
            || self.caller == "desktop" && (self.history || self.browser)
        {
            return Err(Fault::Invalid);
        }
        digest(&("interactive-vault-chat-v1", self))
    }
    fn view(&self) -> Result<Value> {
        let p = &self.pin;
        Ok(
            json!({"model_id":p.model_id,"vault_id":p.vault_id,"content":p.content,
            "context":p.context,"version":p.version,"manifest":p.manifest,"target":p.target,
            "signer":p.signer,"workspace_bytes":p.workspace_bytes,"history":self.history,
            "browser":self.browser,"approval":self.proof()?,
            "expires_at":self.issued.checked_add(1800).ok_or(Fault::Invalid)?}),
        )
    }
    fn fresh(&self, elapsed: Duration, now: i64) -> Result<()> {
        if !(0..1800).contains(&now.saturating_sub(self.issued)) || elapsed >= APPROVAL {
            return Err(Fault::Expired);
        }
        Ok(())
    }
    fn verify(&self, cx: &Context) -> Result<()> {
        if cx.caller != self.caller
            || cx.home != self.home
            || cx.vault != self.vault
            || (self.history && !cx.chat_history_enabled(false)?)
        {
            return Err(Fault::Restricted);
        }
        self.pin.verify(cx)
    }
}

struct Review {
    request: Request,
    review: ReviewedChat,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    name: String,
    start: Instant,
}
impl Review {
    fn prepare(
        cx: &Context,
        model: &str,
        context: u32,
        version: &str,
        key: &str,
        history: bool,
        browser: bool,
    ) -> Result<Self> {
        let (pin, review, _name) = Selection::capture(cx, model, context, version, key)?;
        let request = Request {
            parent: std::process::id(),
            home: cx.home.clone(),
            vault: cx.vault.clone(),
            caller: cx.caller.clone(),
            key: key.into(),
            pin,
            id: Uuid::now_v7().to_string(),
            issued: Timestamp::now().as_second(),
            history,
            browser,
        };
        request.verify(cx)?;
        Ok(Self {
            request,
            review,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            name: _name,
            start: Instant::now(),
        })
    }
    fn launch<'a>(
        self,
        context: impl std::borrow::Borrow<Context> + 'a,
        live: impl Fn() -> bool + 'a,
    ) -> Result<Conversation<'a>> {
        let Self {
            request,
            review,
            start,
            ..
        } = self;
        let cx = context.borrow();
        let proof = request.proof()?;
        let confirm = || {
            request.verify(cx)?;
            review.verify().map_err(|_| Fault::Changed)?;
            request.fresh(start.elapsed(), Timestamp::now().as_second())
        };
        confirm()?;
        let (socket, mut worker) = relay::open_chat(
            cx,
            &request.pin.host_signer,
            &proof,
            &request,
            &live,
            confirm,
        )?;
        let wire = Wire::new(socket)?;
        wire.ready(&proof, &mut || live() && worker.live())?;
        request.verify(cx)?;
        let model = request.pin.model_id.clone();
        Ok(Conversation::new(model, wire, worker, move || {
            live() && request.verify(context.borrow()).is_ok()
        }))
    }
}

impl Context {
    #[allow(clippy::too_many_arguments)]
    pub fn vault_chat(
        &self,
        model: &str,
        context: u32,
        version: &str,
        key: &str,
        approve: impl FnOnce(&Value) -> Result<()>,
        mut save: Option<Box<crate::SaveTranscript<'static>>>,
        browser: Option<fn(&str) -> Result<()>>,
    ) -> Result<()> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        let review = Review::prepare(
            self,
            model,
            context,
            version,
            key,
            save.is_some(),
            browser.is_some(),
        )?;
        let gateway =
            Gateway::new(self.gateway_port(None)?, model).map_err(|_| Fault::Restricted)?;
        approve(&review.request.view()?)?;
        let flag = crate::transfer_cancellation();
        let cancelled = || flag.load(std::sync::atomic::Ordering::Acquire);
        let session = review.launch(self, || !cancelled())?;
        let interrupt = |closed: Box<dyn Fn() -> bool>| -> Box<dyn Fn() -> bool> {
            let signal = flag.clone();
            Box::new(move || signal.load(std::sync::atomic::Ordering::Acquire) || closed())
        };
        let result = if let Some(display) = browser {
            use rlq_engine::chat::http::{Save, run_local_owned};
            let saver = save.map(|mut handler| {
                let callback: Save =
                    Box::new(move |turns| handler(turns).map_err(|_| Denied::Forbidden));
                callback
            });
            run_local_owned(
                model,
                crate::chat_asset,
                saver,
                move |link| display(link).map_err(|_| std::io::ErrorKind::BrokenPipe.into()),
                |body, closed| {
                    session
                        .begin(body, interrupt(closed))
                        .map_err(|_| Denied::Unavailable)
                },
            )
            .map_err(|_| Fault::Restricted)
        } else {
            crate::terminal_chat(
                &gateway,
                std::io::BufReader::with_capacity(1, std::io::stdin()),
                std::io::stdout(),
                |request| {
                    if request.route != "/v1/chat/completions" {
                        return Err(Fault::Restricted);
                    }
                    session.begin(
                        request.body.ok_or(Fault::Invalid)?,
                        interrupt(Box::new(|| false)),
                    )
                },
                save.as_deref_mut(),
                cancelled,
            )
        };
        session.finish()?;
        result
    }
}

pub fn vault_chat_worker() -> u8 {
    worker(false).err().map_or(0, |e| e.status().0)
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub fn desktop_vault_chat_worker() -> u8 {
    worker(true).err().map_or(0, |e| e.status().0)
}

fn worker(desktop: bool) -> Result<()> {
    let start = Instant::now();
    let (socket, r) = relay::channel::<Request>()?;
    let cx = if desktop {
        Context::desktop(r.home.clone(), r.vault.clone())?
    } else {
        Context::new(r.home.clone(), r.vault.clone(), true)?
    };
    if cx.caller != r.caller {
        return Err(Fault::Restricted);
    }
    let proof = r.proof()?;
    let watcher = relay::authenticate_chat(socket, &cx, &r.pin.host_signer, r.parent, &proof)?;
    let fresh = || r.fresh(start.elapsed(), Timestamp::now().as_second());
    fresh()?;
    r.verify(&cx)?;
    let p = &r.pin;
    let (observed, review, _) =
        Selection::capture(&cx, &p.model_id, p.context, &p.version, &r.key)?;
    if observed != *p {
        return Err(Fault::Changed);
    }
    watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
    let mut session = DiagnosticSession::create()?;
    let result = (|| {
        let launch = review.bind(session.path()).map_err(|_| Fault::Changed)?;
        session.verify()?;
        r.verify(&cx)?;
        watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
        fresh()?;
        let mut job = launch
            .start(watcher, &p.content)
            .map_err(|_| Fault::Restricted)?;
        let result = (|| {
            let socket = UnixStream::from(
                std::io::stdout()
                    .as_fd()
                    .try_clone_to_owned()
                    .map_err(|_| Fault::Restricted)?,
            );
            wire::serve(
                Wire::new(socket)?,
                &proof,
                &mut job,
                &|| r.verify(&cx).is_ok(),
                &p.model_id,
            )
        })();
        job.stop().map_err(|_| Fault::Storage)?;
        result
    })();
    session.remove()?;
    result
}
