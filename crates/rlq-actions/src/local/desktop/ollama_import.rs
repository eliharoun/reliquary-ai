use super::*;

#[test]
fn only_one_typed_ollama_import_is_authorized() -> Result<()> {
    let root = desktop_fixture()?;
    let cx = || Context::desktop(root.join("private"), root.join("vault"));
    let mut p = cx()?.plan(Input::Register)?;
    let model = Uuid::now_v7().to_string();
    p.input = Input::ImportOllama {
        model: model.clone(),
        version: "0.35.1".into(),
        store_probe_bytes: Some(32),
        context: None,
        folder_digest: "b".repeat(64),
        port: ollama::port(),
    };
    assert!(DesktopReview::prepare(cx()?, p.input.clone()).is_err());
    assert!(
        DesktopReview::import_ollama(
            Context::new(root.join("private"), root.join("vault"), false)?,
            &model,
            root.clone()
        )
        .is_err()
    );
    assert!(DesktopReview::import_ollama(cx()?, "sample", root.clone()).is_err());
    let address = format!("127.0.0.1:{}", ollama::port());
    p.destination = format!("{address}/reliquary/{}", p.plan_id);
    p.effect = Effect::Costly;
    p.network = true;
    p.execution = true;
    p.disclosure = true;
    p.offline = false;
    p.copy_bytes = 1;
    p.peak_bytes = 2 + (128 << 20);
    p.files = vec![Selection {
        path: "weights.gguf".into(),
        size: 1,
        sha256: "a".repeat(64),
    }];
    assert!(Approval::desktop(&p).is_err());
    for typed in [
        None,
        Some("yes"),
        Some("localhost:11434"),
        Some("127.0.0.1:11434 "),
    ] {
        assert!(Approval::desktop_ollama(&p, typed).is_err());
    }
    Approval::desktop_ollama(&p, Some(&address))?;
    for tokens in [0, 1, 512, u64::from(u32::MAX), u64::from(u32::MAX) + 1] {
        let mut explicit = p.clone();
        let Input::ImportOllama { context, .. } = &mut explicit.input else {
            return Err(Fault::Invalid);
        };
        *context = Some(tokens);
        assert_ne!(explicit.input, p.input);
        assert!(Approval::desktop(&explicit).is_err());
        assert!(Approval::desktop_ollama(&explicit, None).is_err());
        assert_eq!(
            Approval::desktop_ollama(&explicit, Some(&address)).is_ok(),
            (1..=u64::from(u32::MAX)).contains(&tokens)
        );
    }
    for mutate in [
        |p: &mut Plan| p.network = false,
        |p: &mut Plan| p.execution = false,
        |p: &mut Plan| p.disclosure = false,
        |p: &mut Plan| p.trust_change = true,
        |p: &mut Plan| p.offline = true,
        |p: &mut Plan| p.copy_bytes = 2,
        |p: &mut Plan| p.destination.push('x'),
        |p: &mut Plan| p.files.clear(),
        |p: &mut Plan| {
            if let Input::ImportOllama {
                store_probe_bytes, ..
            } = &mut p.input
            {
                *store_probe_bytes = None;
            }
        },
    ] {
        let mut bad = p.clone();
        mutate(&mut bad);
        assert!(Approval::desktop_ollama(&bad, Some(&address)).is_err());
    }
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}

impl DesktopReview {
    /// Prepare a private, unverified selection for the next offline comparison.
    /// The worker may retain it only after successful approval of this plan.
    #[cfg(feature = "https")]
    pub fn ollama_followup(&self) -> Option<LocalCandidate> {
        if !self.plan.is_desktop_ollama() {
            return None;
        }
        let path = self.context.provider_folder.as_ref()?;
        let root = Directory::absolute(path).ok()?;
        let identity = root.identity();
        if (identity.device, identity.inode) != (self.plan.device, self.plan.directory) {
            return None;
        }
        let folder = path.to_str()?.to_owned();
        let item = format!(
            "manifests/registry.ollama.ai/reliquary/{}/latest",
            self.plan.plan_id
        );
        Some(LocalCandidate {
            discovery: candidate_binding("ollama", &folder, Some(&item), &root).ok()?,
            source: "ollama".into(),
            folder,
            item: Some(item),
            verified: false,
        })
    }

    /// Only this owned review can enable desktop execution of a local import.
    /// Resolving the source and planning the copy never contacts the service.
    pub fn import_ollama(context: Context, model: &str, folder: PathBuf) -> Result<Self> {
        Self::import_ollama_at(context, model, folder, None)
    }

    pub fn import_ollama_at(
        mut context: Context,
        model: &str,
        folder: PathBuf,
        tokens: Option<u64>,
    ) -> Result<Self> {
        if !context.offline_desktop()
            || context.provider_folder.is_some()
            || context.desktop_engine_action.is_some()
        {
            return Err(Fault::Restricted);
        }
        if std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
            return Err(Fault::Offline);
        }
        records::id(model).map_err(|_| Fault::Invalid)?;
        let profile = Profile::capture(&context)?;
        let binding = profile.binding(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let input = context.ollama_selection(model, folder, tokens)?;
        if !matches!(&input,Input::ImportOllama{model: id, context: requested, ..} if id == model && *requested == tokens)
        {
            return Err(Fault::Changed);
        }
        context.desktop_engine_action = Some(Box::new(input.clone()));
        context.offline = false;
        let plan = context.plan(input)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        if !plan.is_desktop_ollama() {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
}

impl Plan {
    pub(crate) fn is_desktop_ollama(&self) -> bool {
        let Input::ImportOllama {
            model,
            context,
            folder_digest,
            port,
            version,
            store_probe_bytes: Some(32),
        } = &self.input
        else {
            return false;
        };
        self.caller == "desktop"
            && !self.offline
            && self.network
            && self.execution
            && self.disclosure
            && !self.permanent
            && !self.trust_change
            && self.effect == Effect::Costly
            && *port != 0
            && *port == ollama::port()
            && version == "0.35.1"
            && ollama::valid_context(*context)
            && records::id(model).is_ok()
            && self
                .vault_id
                .as_deref()
                .is_some_and(|v| records::id(v).is_ok())
            && records::id(&self.plan_id).is_ok()
            && self.destination == format!("127.0.0.1:{port}/reliquary/{}", self.plan_id)
            && crate::catalogue::hex(folder_digest, 64)
            && self.download_bytes == 0
            && self.copy_bytes > 0
            && self
                .copy_bytes
                .checked_mul(2)
                .and_then(|n| n.checked_add(128 << 20))
                .is_some_and(|peak| peak <= self.peak_bytes)
            && matches!(self.files.as_slice(), [file] if file.path=="weights.gguf" && file.size==self.copy_bytes && crate::catalogue::hex(&file.sha256,64))
            && self.remote.is_none()
            && self.kit.is_none()
            && self.deletions.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.inverse.is_none()
            && self.adoption.is_none()
            && self.removal.is_none()
            && self.backup.is_none()
            && self.engine_damage.is_empty()
            && self.vault_contents.is_empty()
            && self.removal_history.is_empty()
            && self.evidence_storage.is_none()
            && self.web_retry_bytes.is_none()
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub use recovery::OllamaAttempt;

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
mod recovery {
    use super::*;
    use rlq_engine::supervision::GalleryOwner;
    use rlq_vault::fsx::Stamp;

    /// One offline comparison, with no authority to retry the import or contact a provider.
    pub struct OllamaAttempt {
        drive: String,
        model: String,
        attempt: String,
        context: u64,
        candidate: LocalCandidate,
        weight: Selection,
        binding: String,
        owner: GalleryOwner,
    }

    impl DesktopReview {
        pub fn ollama_attempt(&self, hash: &str, typed: Option<&str>) -> Option<OllamaAttempt> {
            let p = self.plan();
            let Input::ImportOllama {
                model,
                context: Some(context),
                ..
            } = &p.input
            else {
                return None;
            };
            if p.plan_hash != hash || Approval::desktop_ollama(p, typed).is_err() {
                return None;
            }
            let drive = p.vault_id.as_ref()?;
            let candidate = self.ollama_followup()?;
            Some(OllamaAttempt {
                drive: drive.clone(),
                model: model.clone(),
                attempt: p.plan_id.clone(),
                context: *context,
                binding: binding(&self.context, drive, model, &candidate).ok()?,
                candidate,
                weight: p.files.first()?.clone(),
                owner: GalleryOwner::capture().ok()?,
            })
        }
    }

    fn binding(
        cx: &Context,
        drive: &str,
        model: &str,
        candidate: &LocalCandidate,
    ) -> Result<String> {
        let vault = cx.open()?;
        if vault.id.to_string() != drive {
            return Err(Fault::Changed);
        }
        let root = vault.root.identity();
        let store = candidate.checked_folder()?.ollama_store()?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        let pin = Stamp::read(&local.read(&format!("{drive}-{model}.pin"))?)?;
        digest(&(
            Profile::capture(cx)?.binding(cx)?,
            vault.descriptor_digest(),
            root.device,
            root.inode,
            store.device,
            store.inode,
            pin,
        ))
    }

    impl OllamaAttempt {
        pub fn live(&self) -> bool {
            self.owner.live()
        }

        pub fn compare(
            self,
            cx: &Context,
            drive: &str,
            model: &str,
            attempt: &str,
            folder: &str,
        ) -> Result<bool> {
            let check = || -> Result<()> {
                if !self.live()
                    || !cx.offline_desktop()
                    || drive != self.drive
                    || model != self.model
                    || attempt != self.attempt
                    || folder != self.candidate.folder
                    || binding(cx, drive, model, &self.candidate)? != self.binding
                {
                    return Err(Fault::Changed);
                }
                let (vault, dir, saved) = cx.resolve(model)?;
                let (record, _) = disk::metadata(&vault, &dir)?;
                let (_, bytes, sha256) = fit::provider_weight(&record.manifest().data)?;
                if saved.id != model
                    || !saved.confirmed
                    || record.pin().model.to_string() != model
                    || record.pin().content != saved.content_id
                    || self.weight.size != bytes
                    || self.weight.sha256 != sha256
                {
                    return Err(Fault::Changed);
                }
                Ok(())
            };
            check()?;
            let report = cx.desktop_provider_check(
                model,
                Some(self.context),
                "ollama",
                false,
                Some(&self.candidate),
            )?;
            check()?;
            report
                .provider
                .and_then(|p| p.weight_match)
                .ok_or(Fault::Changed)
        }
    }
}
