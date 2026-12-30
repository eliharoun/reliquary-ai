//! Shared imports and CLI chat. Inventory validation is shared with the gallery.
//! A provider response alone cannot prove which weights were stored.
use super::*;
#[cfg(feature = "https")]
pub(super) mod inventory;
use engine_cache::Review;
use rlq_vault::fsx::Writer;
type Apply<'a> = (&'a Plan, &'a Catalogue, &'a Directory, &'a Writer<'a>);

pub(super) fn valid_context(context: Option<u64>) -> bool {
    context.is_none_or(|tokens| tokens > 0 && u32::try_from(tokens).is_ok())
}

impl Context {
    pub fn select_ollama(&mut self, selector: &str, folder: PathBuf) -> Result<Input> {
        self.select_ollama_at(selector, folder, None)
    }
    pub fn select_ollama_at(
        &mut self,
        selector: &str,
        folder: PathBuf,
        context: Option<u64>,
    ) -> Result<Input> {
        if self.offline {
            return Err(Fault::Offline);
        }
        if self.caller != "cli" || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        self.ollama_selection(selector, folder, context)
    }
    pub(super) fn ollama_selection(
        &mut self,
        selector: &str,
        folder: PathBuf,
        context: Option<u64>,
    ) -> Result<Input> {
        if !valid_context(context) {
            return Err(Fault::Invalid);
        }
        let folder = host_path(folder)?;
        separate(&folder, &self.vault)?;
        separate(&folder, &self.home)?;
        let folder_digest = digest(&folder)?;
        let (_, _, model) = self.resolve(selector)?;
        self.provider_folder = Some(folder);
        Ok(Input::ImportOllama {
            store_probe_bytes: Some(32),
            context,
            model: model.id,
            folder_digest,
            port: port(),
            version: "0.35.1".into(),
        })
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64", feature = "https")))]
    pub(in crate::local) fn ollama_review(
        &self,
        _: &Input,
        _: Uuid,
        _: Option<Apply<'_>>,
    ) -> Result<Review> {
        Err(Fault::Unsupported)
    }
}
pub(super) fn port() -> u16 {
    #[cfg(feature = "https")]
    {
        rlq_source::local_chat::ollama_port()
    }
    #[cfg(not(feature = "https"))]
    {
        11434
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub(super) mod native {
    use super::*;
    use rlq_vault::fsx::{SessionTree, Stamp};
    pub(in crate::local) fn service(id: Uuid, imported: bool) -> Result<Option<String>> {
        let get = |tags| {
            let data =
                rlq_source::local_chat::ollama_import_check(tags).map_err(|_| Fault::Offline)?;
            let doc = records::parse(&data).map_err(|_| Fault::Damage)?;
            if doc.get("error").is_some() || (!tags && helper::remote(&doc)) {
                return Err(Fault::Damage);
            }
            Ok::<_, Fault>(doc)
        };
        if get(false)?.get("version").and_then(|x| x.as_str()) != Some("0.35.1") {
            return Err(Fault::Unsupported);
        }
        let tag = id.to_string();
        let name = format!("reliquary/{tag}:latest");
        let mut matched = None;
        let doc = get(true)?;
        for item in doc
            .get("models")
            .and_then(|x| x.as_array())
            .ok_or(Fault::Damage)?
        {
            let current = item
                .get("name")
                .and_then(|x| x.as_str())
                .ok_or(Fault::Damage)?;
            if !current.to_ascii_lowercase().contains(&tag)
                && !item
                    .get("model")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&tag))
            {
                continue;
            }
            if !imported
                || current != name
                || matched.is_some()
                || item.get("error").is_some()
                || helper::remote(item)
                || item.get("model").is_some_and(|other| other != &name)
            {
                return Err(Fault::Changed);
            }
            matched = Some(
                item.get("digest")
                    .and_then(|x| x.as_str())
                    .ok_or(Fault::Damage)?
                    .to_owned(),
            );
        }
        Ok(matched)
    }
    impl Context {
        pub(in crate::local) fn ollama_review(
            &self,
            input: &Input,
            id: Uuid,
            apply: Option<Apply<'_>>,
        ) -> Result<Review> {
            let Input::ImportOllama {
                store_probe_bytes: Some(32),
                context,
                model,
                folder_digest,
                port: approved,
                version,
            } = input
            else {
                return Err(Fault::Invalid);
            };
            if !valid_context(*context) {
                return Err(Fault::Invalid);
            }
            let folder = self.provider_folder.as_ref().ok_or(Fault::Restricted)?;
            let desktop = self.caller == "desktop"
                && self.desktop_engine_action.as_deref() == Some(input)
                && self.kit.is_none()
                && std::env::var_os("RELIQUARY_OFFLINE").is_none_or(|v| v != "1");
            if (self.caller != "cli" && !desktop)
                || self.offline
                || *approved != port()
                || *approved == 0
                || version != "0.35.1"
                || *folder_digest != digest(folder)?
            {
                return Err(Fault::Restricted);
            }
            let home = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
            home.require_local_write()?;
            let root = Directory::absolute(folder)?;
            root.require_local_write()?;
            let blobs = root.ollama_store().map_err(|_| Fault::Changed)?;
            let item = format!("manifests/registry.ollama.ai/reliquary/{id}/latest");
            let absent = || -> Result<()> {
                if Directory::absolute(folder)?.identity() != root.identity()
                    || optional(root.read_path(&item))?.is_some()
                {
                    return Err(Fault::Changed);
                }
                root.require_local_write()?;
                Ok(())
            };
            absent()?;
            let generation = self.open()?.generation(&self.vault)?;
            let (report, selection) =
                self.provider_selection(model, *context, "ollama", false, None, None)?;
            let selection = selection.ok_or(Fault::Unsupported)?;
            let tokens = report.run.inputs.ok_or(Fault::Unsupported)?.context;
            if context.is_some_and(|expected| expected != u64::from(tokens)) {
                return Err(Fault::Changed);
            }
            let cost = report.provider.ok_or(Fault::Unsupported)?;
            if cost.tested_cli_version.as_ref() != Some(version) || report.run.model_id != *model {
                return Err(Fault::Unsupported);
            }
            let (v, dir, m, check) = self.scan(model)?;
            generation
                .verify_vault(&v, &self.vault)
                .map_err(|_| Fault::Changed)?;
            if m.id != *model || !check.intact() || !m.confirmed {
                return Err(Fault::Damage);
            }
            let (record, _) = disk::metadata(&v, &dir)?;
            let data = &record.manifest().data;
            let entry = data
                .pointer("/variant/entry")
                .and_then(|x| x.as_str())
                .ok_or(Fault::Damage)?;
            let file = data
                .get("files")
                .and_then(|x| x.as_array())
                .and_then(|a| {
                    a.iter()
                        .find(|f| f.get("path").and_then(|x| x.as_str()) == Some(entry))
                })
                .ok_or(Fault::Damage)?;
            let sum = file
                .get("sha256")
                .and_then(|x| x.as_str())
                .ok_or(Fault::Damage)?;
            let source = dir.read_path(entry)?;
            let stamp = Stamp::read(&source)?;
            let bytes = stamp.len;
            if bytes != cost.weight_copy_bytes
                || record.pin() != &check.pin
                || file.get("size").and_then(|x| x.as_u64()) != Some(bytes)
            {
                return Err(Fault::Changed);
            }
            let files = vec![Selection {
                path: "weights.gguf".into(),
                size: bytes,
                sha256: sum.into(),
            }];
            let destination = format!("127.0.0.1:{approved}/reliquary/{id}");
            let obj = home.identity();
            let pin_name = format!("{}-{model}.pin", v.id);
            let pin_stamp = Stamp::read(&home.read(&pin_name)?)?;
            let baseline = digest(&(
                v.descriptor_digest(),
                &check.observation,
                &check.pin,
                pin_stamp,
                stamp,
                obj.device,
                obj.inode,
                &item,
                blobs.device,
                blobs.inode,
            ))?;
            let bound = |unit: u64| {
                bytes
                    .div_ceil(unit)
                    .checked_mul(unit)
                    .and_then(|n| n.checked_add(64 << 20))
                    .ok_or(Fault::Invalid)
            };
            let (home_unit, free) = home.available()?;
            let stage = bound(home_unit)?;
            if free < stage.saturating_add(2 << 30) {
                return Err(Fault::InsufficientSpace);
            }
            let peak = bound(root.available()?.0)?
                .checked_add(stage)
                .ok_or(Fault::Invalid)?;
            self.verify_input(&v, &selection)?;
            if let Some((p, catalogue, local, lock)) = apply {
                if p.input != *input
                    || !p.execution
                    || !p.network
                    || !p.disclosure
                    || p.offline
                    || p.effect != Effect::Costly
                    || obj != local.identity()
                    || p.device != root.identity().device
                    || p.directory != root.identity().inode
                    || p.vault_id != Some(v.id.to_string())
                    || p.baseline != digest(&(&baseline, catalogue))?
                    || p.destination != destination
                    || p.files != files
                    || p.copy_bytes != bytes
                    || p.peak_bytes != peak
                {
                    return Err(Fault::Changed);
                }
                let cancel = crate::transfer_cancellation();
                let valid = || -> Result<()> {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(Fault::Cancelled);
                    }
                    lock.verify()?;
                    if Profile::capture(self)?.binding(self)? != p.private_context
                        || Stamp::read(&home.read(&pin_name)?)? != pin_stamp
                        || root.ollama_store()? != blobs
                        || self
                            .local(false)?
                            .is_none_or(|current| current.identity() != obj)
                        || local.pin(v.id, check.pin.model)?.as_ref() != Some(&check.pin)
                    {
                        return Err(Fault::Changed);
                    }
                    generation.verify().map_err(|_| Fault::Changed)?;
                    if Directory::absolute(folder)?.identity() != root.identity()
                        || Stamp::read(&dir.read_path(entry)?)? != stamp
                    {
                        return Err(Fault::Changed);
                    }
                    Ok(())
                };
                let probe = || -> Result<()> {
                    valid()?;
                    service(id, false)?;
                    valid()?;
                    root.probe_ollama(blobs, |digest| {
                        valid().ok()?;
                        rlq_source::local_chat::ollama_blob_visible(digest).ok()
                    })
                    .map_err(|_| Fault::Changed)?;
                    valid()
                };
                probe()?;
                absent()?;
                if Timestamp::now().as_second() >= p.expires_at {
                    return Err(Fault::Expired);
                }
                let mut tree = SessionTree::new(local)?;
                let work = self.home.join(tree.name());
                tree.copy("weights.gguf", source, stamp, sum, || {
                    cancel.load(std::sync::atomic::Ordering::Relaxed)
                })?;
                tree.ollama_recipe()?;
                let attempt = (|| -> Result<()> {
                    valid()?;
                    absent()?;
                    probe()?;
                    absent()?;
                    if root.available()?.1 < bound(root.available()?.0)?.saturating_add(2 << 30) {
                        return Err(Fault::InsufficientSpace);
                    }
                    self.verify_input(&v, &selection)?;
                    if Timestamp::now().as_second() >= p.expires_at {
                        return Err(Fault::Expired);
                    }
                    rlq_engine::supervision::import(
                        &tree,
                        &work,
                        &id.to_string(),
                        *approved,
                        || valid().map_err(|_| std::io::ErrorKind::Interrupted.into()),
                    )
                    .map_err(|_| Fault::Unsupported)?;
                    valid()?;
                    let manifest = service(id, true)?.ok_or(Fault::Damage)?;
                    rlq_source::import::verified_ollama_import(&root, &item, sum, &manifest)?;
                    valid()?;
                    if service(id, true)?.as_deref() != Some(&manifest) {
                        return Err(Fault::Changed);
                    }
                    Ok(())
                })();
                let cleaned = tree.remove();
                let after = disk::inspect(&v, local, &dir)?;
                if !after.intact()
                    || after.observation != check.observation
                    || after.pin != check.pin
                {
                    return Err(Fault::Damage);
                }
                valid()?;
                self.verify_input(&v, &selection)?;
                cleaned?;
                attempt?;
            }
            generation.verify().map_err(|_| Fault::Changed)?;
            Ok(Review {
                root,
                vault: v.id,
                destination,
                files,
                bytes,
                peak,
                baseline,
            })
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
pub(super) mod chat;
