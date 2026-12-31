//! Single-use provider reviews after an exact, still-current local comparison.
//! Nothing returned by a loopback service gives authority to start a model.
use super::*;
use rlq_source::import::WeightObservation;
use rlq_vault::fsx::Stamp;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
mod ask;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod conversation;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod memory;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use conversation::DesktopConversation;

enum Target {
    Lm {
        publisher: String,
        key: String,
        size: u64,
    },
    Ollama {
        tag: String,
        manifest: String,
    },
}

fn import_key(item: &str) -> Result<Uuid> {
    let id = item
        .strip_prefix("manifests/registry.ollama.ai/reliquary/")
        .and_then(|s| s.strip_suffix("/latest"))
        .ok_or(Fault::Invalid)?;
    records::id(id).map_err(|_| Fault::Invalid)
}

impl Target {
    fn selected(
        engine: &str,
        item: Option<&str>,
        path: &Path,
        root: &Directory,
        size: u64,
    ) -> Result<Self> {
        match (engine, item) {
            ("lmstudio", None) => {
                let publisher = lmstudio::component(path.parent().ok_or(Fault::Invalid)?)?;
                let key = format!("{publisher}/{}", lmstudio::component(path)?);
                let entries = root.entries()?;
                let [(name, false)] = entries.as_slice() else {
                    return Err(Fault::Unsupported);
                };
                if !name.to_ascii_lowercase().ends_with(".gguf")
                    || Stamp::read(&root.read(name)?)?.len != size
                {
                    return Err(Fault::Unsupported);
                }
                Ok(Self::Lm {
                    publisher: publisher.into(),
                    key,
                    size,
                })
            }
            ("ollama", Some(item)) => {
                let id = import_key(item).map_err(|_| Fault::Unsupported)?;
                let (doc, manifest) = ollama::inventory::document(root, item)?;
                ollama::inventory::checked_config(root, &doc)?;
                Ok(Self::Ollama {
                    tag: format!("reliquary/{id}:latest"),
                    manifest,
                })
            }
            _ => Err(Fault::Unsupported),
        }
    }

    fn advisory_context(&self, doc: &Value, context: u32) -> Result<u32> {
        match self {
            Self::Lm {
                publisher,
                key,
                size,
            } => lmstudio::observed_context(doc, publisher, key, *size),
            Self::Ollama { tag, manifest } => {
                ollama::inventory::loaded(doc, tag, manifest, context)?;
                Ok(context)
            }
        }
    }
}

// Terminal proofs stay private to the one-shot command. Only the gallery
// constructor can issue a ticket that crosses the actions boundary.
enum ReviewOrigin {
    Gallery,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    GalleryLoadOnly,
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    Terminal(Box<Vault>),
}

pub struct DesktopLoaded {
    origin: ReviewOrigin,
    id: String,
    created: Instant,
    drive: String,
    model: String,
    context: u32,
    profile: Profile,
    binding: String,
    generation: rlq_vault::layout::Generation,
    pin: Stamp,
    input: rlq_engine::inputs::InputReview,
    root: Directory,
    path: PathBuf,
    weights: WeightObservation,
    target: Target,
    inventory_used: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    installation: Option<rlq_engine::provider::OllamaInstallation>,
}

fn disabled() -> bool {
    std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
}

impl Context {
    pub fn desktop_provider_preview(
        &self,
        model: &str,
        context: Option<u64>,
        engine: &str,
        connected: bool,
        candidate: Option<&LocalCandidate>,
    ) -> Result<(ProviderReview, Option<DesktopLoaded>)> {
        let Some(choice) = candidate.filter(|_| !disabled()) else {
            return self
                .desktop_provider_check(model, context, engine, connected, candidate)
                .map(|report| (report, None));
        };
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let (report, selection, observed) =
            self.desktop_observed(model, context, engine, connected, Some(choice))?;
        if report.provider.as_ref().and_then(|p| p.weight_match) != Some(true) {
            return Ok((report, None));
        }
        let inputs = report.run.inputs.as_ref().ok_or(Fault::Changed)?;
        let root = choice.checked_folder()?;
        let target = match Target::selected(
            &choice.source,
            choice.item.as_deref(),
            Path::new(&choice.folder),
            &root,
            inputs.weight_bytes,
        ) {
            Ok(target) => target,
            Err(Fault::Unsupported | Fault::Invalid | Fault::Restricted | Fault::Damage) => {
                return Ok((report, None));
            }
            Err(err) => return Err(err),
        };
        let local = self.local(false)?.ok_or(Fault::Changed)?;
        let pin = Stamp::read(&local.read(&format!("{}-{model}.pin", vault.id))?)?;
        // Keep inventory-only inquiries available even without a tested installation.
        // A later installation can only qualify through a fresh comparison.
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let installation = if matches!(target, Target::Ollama { .. })
            && report.provider.as_ref().is_some_and(|p| {
                p.installation_checked && p.tested_cli_version.as_deref() == Some("0.35.1")
            }) {
            rlq_engine::provider::OllamaInstallation::capture()
        } else {
            None
        };
        let token = DesktopLoaded {
            origin: ReviewOrigin::Gallery,
            id: Uuid::now_v7().to_string(),
            created: Instant::now(),
            drive: vault.id.to_string(),
            model: model.into(),
            context: inputs.context,
            profile,
            binding,
            generation,
            pin,
            input: selection.ok_or(Fault::Changed)?,
            root,
            path: choice.folder.clone().into(),
            weights: observed.ok_or(Fault::Changed)?,
            target,
            inventory_used: false,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            installation,
        };
        token.verify(self)?;
        Ok((report, Some(token)))
    }
}

impl DesktopLoaded {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn load_only(&self) -> bool {
        matches!(self.origin, ReviewOrigin::GalleryLoadOnly)
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn verify_installation(&self) -> Result<()> {
        if !self.installation.ok_or(Fault::Unsupported)?.unchanged() {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn address(&self) -> &str {
        match self.target {
            Target::Lm { .. } => "127.0.0.1:1234",
            Target::Ollama { .. } => "127.0.0.1:11434",
        }
    }
    fn verify_deadline(&self) -> Result<()> {
        if self.created.elapsed() >= Duration::from_secs(300) {
            return Err(Fault::Expired);
        }
        Ok(())
    }
    fn verify(&self, cx: &Context) -> Result<()> {
        self.verify_deadline()?;
        self.verify_current(cx)
    }
    fn verify_current(&self, cx: &Context) -> Result<()> {
        let authorized = match &self.origin {
            ReviewOrigin::Gallery => cx.offline_desktop(),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            ReviewOrigin::GalleryLoadOnly => return Err(Fault::Restricted),
            #[cfg(any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(
                    target_os = "linux",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                )
            ))]
            ReviewOrigin::Terminal(_) => cx.caller == "cli" && !cx.offline && cx.kit.is_none(),
        };
        if disabled() || !authorized {
            return Err(Fault::Offline);
        }
        self.profile.verify(cx, &self.binding)?;
        let vault = cx.open()?;
        self.generation
            .verify_vault(&vault, &cx.vault)
            .map_err(|_| Fault::Changed)?;
        cx.verify_input(&vault, &self.input)?;
        #[cfg(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        ))]
        if let ReviewOrigin::Terminal(original) = &self.origin {
            cx.verify_input(original, &self.input)?;
            self.root.require_local_write()?;
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if matches!(self.target, Target::Ollama { .. }) {
                self.verify_installation()?;
            }
        }
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        if Stamp::read(&local.read(&format!("{}-{}.pin", self.drive, self.model))?)? != self.pin
            || Directory::absolute(&self.path)?.identity() != self.root.identity()
            || !self
                .weights
                .checked_match(&self.root)
                .map_err(|_| Fault::Changed)?
        {
            return Err(Fault::Changed);
        }
        self.generation.verify().map_err(|_| Fault::Changed)?;
        self.profile.verify(cx, &self.binding)
    }
    pub fn check(
        self,
        cx: &Context,
        id: &str,
        drive: &str,
        model: &str,
        engine: &str,
        confirmation: &str,
    ) -> Result<Value> {
        let doc = self.inventory(cx, id, drive, model, engine, confirmation)?;
        let observed = self.target.advisory_context(&doc, self.context)?;
        self.verify(cx)?;
        self.inventory_report(engine, observed)
    }

    fn inventory_report(&self, engine: &str, observed: u32) -> Result<Value> {
        let mut report = json!({"id":self.id,"vault_id":self.drive,"model_id":self.model,"engine":engine,"context":self.context,
            "inventory_match":observed == self.context,"execution":false,"history":false});
        if observed != self.context {
            report
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("observed_context".into(), json!(observed));
        }
        Ok(report)
    }

    /// Carry forward only the original local comparison. The inventory
    /// decision is spent and the new ID inherits its original deadline.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn check_ollama_for_review(
        mut self,
        cx: &Context,
        id: &str,
        drive: &str,
        model: &str,
        confirmation: &str,
    ) -> Result<(Option<Self>, Value)> {
        use rlq_engine::provider::{Mode, tested_cli};
        if self.installation.is_none()
            || !matches!(self.target, Target::Ollama { .. })
            || ollama::port() != 11434
            || tested_cli(Mode::Ollama) != Some("0.35.1")
        {
            return Err(Fault::Restricted);
        }
        self.verify_installation()?;
        let doc = self.inventory(cx, id, drive, model, "ollama", confirmation)?;
        let Target::Ollama { tag, manifest } = &self.target else {
            return Err(Fault::Restricted);
        };
        // Even a diagnostic must prove exact identity and exclude aliases.
        let observed = memory::observed_context(&doc, tag, manifest)?;
        self.verify(cx)?;
        self.verify_installation()?;
        let Some(observed) = observed else {
            // The original deadline still applies. This ticket cannot be used
            // as a general inquiry, even if another client loads the model.
            self.inventory_used = true;
            self.origin = ReviewOrigin::GalleryLoadOnly;
            self.id = Uuid::now_v7().to_string();
            let report = json!({"id":id,"vault_id":drive,"model_id":model,"engine":"ollama",
                "context":self.context,"inventory_match":false,"loaded":false,
                "execution":false,"history":false,
                "load_review":{"id":self.id,"address":self.address()}});
            return Ok((Some(self), report));
        };
        let mut report = self.inventory_report("ollama", observed)?;
        if observed != self.context {
            return Ok((None, report));
        }
        self.inventory_used = true;
        self.id = Uuid::now_v7().to_string();
        report.as_object_mut().ok_or(Fault::Invalid)?.insert(
            "inquiry".into(),
            json!({"id":self.id,"address":self.address()}),
        );
        Ok((Some(self), report))
    }

    fn inventory(
        &self,
        cx: &Context,
        id: &str,
        drive: &str,
        model: &str,
        engine: &str,
        confirmation: &str,
    ) -> Result<Value> {
        if self.inventory_used {
            return Err(Fault::Replay);
        }
        let (expected, endpoint) = match self.target {
            Target::Lm { .. } => ("lmstudio", "http://127.0.0.1:1234/api/v1/models"),
            Target::Ollama { .. } => ("ollama", "http://127.0.0.1:11434/api/ps"),
        };
        if id != self.id
            || drive != self.drive
            || model != self.model
            || engine != expected
            || confirmation != self.address()
        {
            return Err(Fault::Changed);
        }
        self.verify(cx)?;
        let bytes = rlq_source::local_chat::exchange(endpoint, None).map_err(|_| Fault::Offline)?;
        let doc = records::parse(&bytes).map_err(|_| Fault::Invalid)?;
        Ok(doc)
    }
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
enum TerminalProvider<'a> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Ollama(&'a Path, &'a str),
    LmStudio(&'a Path),
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
impl Context {
    /// Compare a local import and consume one terminal decision for GET /api/ps.
    /// Return only the observed token count or confirmed absence. Neither
    /// outcome gives the caller a ticket to change residency or start a chat.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn ollama_inventory(
        &self,
        model: &str,
        context: u64,
        (folder, item): (&Path, &str),
        approve: impl FnOnce(&str, &str, &str) -> Result<()>,
    ) -> Result<Option<u32>> {
        let review =
            self.terminal_provider_review(model, context, TerminalProvider::Ollama(folder, item))?;
        let Target::Ollama { tag, manifest } = &review.target else {
            return Err(Fault::Restricted);
        };
        review.verify(self)?;
        approve(tag, manifest, review.address())?;
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let response = review.inventory(
            self,
            review.id(),
            &review.drive,
            model,
            "ollama",
            review.address(),
        );
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        let observed = memory::observed_context(&response?, tag, manifest)?;
        review.verify(self)?;
        Ok(observed)
    }

    fn terminal_provider_review(
        &self,
        model: &str,
        context: u64,
        choice: TerminalProvider<'_>,
    ) -> Result<DesktopLoaded> {
        if self.offline || disabled() {
            return Err(Fault::Offline);
        }
        if self.caller != "cli" || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        records::id(model).map_err(|_| Fault::Invalid)?;
        let (engine, folder, item) = match choice {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            TerminalProvider::Ollama(folder, item) => {
                if ollama::port() != 11434 {
                    return Err(Fault::Restricted);
                }
                import_key(item)?;
                ("ollama", folder, Some(item))
            }
            TerminalProvider::LmStudio(folder) => ("lmstudio", folder, None),
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let installation = if engine == "ollama" {
            Some(rlq_engine::provider::OllamaInstallation::capture().ok_or(Fault::Unsupported)?)
        } else {
            None
        };
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let vault = self.open()?;
        let generation = vault.generation(&self.vault)?;
        let pin_path = format!("{}-{model}.pin", vault.id);
        let read_pin = || -> Result<Stamp> {
            Ok(Stamp::read(
                &self.local(false)?.ok_or(Fault::Changed)?.read(&pin_path)?,
            )?)
        };
        let pin = read_pin()?;
        let folder = host_path(folder.to_owned())?;
        let root = Directory::absolute(&folder)?;
        let (report, input, weights) = self.observe_provider(
            model,
            Some(context),
            engine,
            false,
            Some((&folder, Some(root.identity()))),
            item,
        )?;
        let provider = report.provider.ok_or(Fault::Unsupported)?;
        if report.run.model_id != model
            || provider.weight_match != Some(true)
            || provider.engine != engine
            || (engine == "ollama" && provider.tested_cli_version.as_deref() != Some("0.35.1"))
        {
            return Err(Fault::Unsupported);
        }
        let inputs = report.run.inputs.ok_or(Fault::Unsupported)?;
        let ctx = inputs.context;
        if u64::from(ctx) != context {
            return Err(Fault::Changed);
        }
        let input = input.ok_or(Fault::Changed)?;
        let weights = weights.ok_or(Fault::Changed)?;
        let target = Target::selected(engine, item, &folder, &root, inputs.weight_bytes)?;
        let review = DesktopLoaded {
            id: Uuid::now_v7().to_string(),
            created: Instant::now(),
            drive: vault.id.to_string(),
            model: model.into(),
            context: ctx,
            profile,
            binding,
            generation,
            pin,
            input,
            root,
            path: folder,
            weights,
            target,
            inventory_used: false,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            installation,
            origin: ReviewOrigin::Terminal(Box::new(vault)),
        };
        Ok(review)
    }
}
