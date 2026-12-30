use super::*;
use rlq_source::import::{ollama_receipt_path, ollama_weight_hint};

const MAX_HINTS: usize = 256;

impl Context {
    /// Advisory indices only. No blob reads, provider contacts or approvals.
    /// The selected row still goes through the full provider comparison.
    pub fn desktop_ollama_hints(
        &self,
        model: &str,
        candidates: &[LocalCandidate],
    ) -> Result<(Vec<usize>, bool)> {
        if !self.offline_desktop() || records::id(model).is_err() {
            return Err(Fault::Restricted);
        }
        if candidates.is_empty() {
            return Err(Fault::Changed);
        }
        self.ollama_hints(model, candidates)
    }

    /// Filter the same unverified local candidates for an explicit CLI query.
    pub fn possible_ollama_copies(
        &self,
        selector: &str,
        folder: Option<&str>,
    ) -> Result<serde_json::Value> {
        if self.caller != "cli" || !self.offline || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let id = select_model(&self.list()?, selector)?;
        let found = discover_providers(&self.home, Some(&self.vault), Some("ollama"), folder)?;
        let (indices, partial) = self.ollama_hints(&id, &found.candidates)?;
        let candidates = indices
            .into_iter()
            .map(|i| found.candidates.get(i).ok_or(Fault::Changed))
            .collect::<Result<Vec<_>>>()?;
        Ok(serde_json::json!({
            "possible_copies_for":id, "partial":partial || !found.unavailable.is_empty(),
            "candidates":candidates, "unavailable":found.unavailable
        }))
    }

    /// Resolve exactly one receipt for the CLI. This is advisory, equivalent
    /// to typing its relative path. Every consumer still compares the bytes
    /// and must obtain fresh consent before contacting the service.
    pub fn unique_ollama_receipt(&self, model: &str, folder: &Path) -> Result<Option<String>> {
        if self.caller != "cli" || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        records::id(model).map_err(|_| Fault::Invalid)?;
        let found = discover_providers(
            &self.home,
            Some(&self.vault),
            Some("ollama"),
            Some(folder.to_str().ok_or(Fault::Invalid)?),
        )?;
        let (indices, partial) = self.ollama_hints(model, &found.candidates)?;
        let [index] = indices.as_slice() else {
            return Ok(None);
        };
        if partial || !found.unavailable.is_empty() {
            return Ok(None);
        }
        let choice = found.candidates.get(*index).ok_or(Fault::Changed)?;
        choice.checked_folder()?;
        Ok(Some(choice.item.clone().ok_or(Fault::Changed)?))
    }

    fn ollama_hints(
        &self,
        model: &str,
        candidates: &[LocalCandidate],
    ) -> Result<(Vec<usize>, bool)> {
        let Some(first) = candidates.first() else {
            return Ok((Vec::new(), false));
        };
        if first.source != "ollama" {
            return Err(Fault::Changed);
        }
        let root = first.checked_folder()?;
        let path = Path::new(&first.folder);
        separate(path, &self.vault)?;
        separate(path, &self.home)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let (vault, dir, saved) = self.resolve(model)?;
        if saved.id != model || !saved.confirmed {
            return Err(Fault::Changed);
        }
        let generation = vault.generation(&self.vault)?;
        let (record, _) = disk::metadata(&vault, &dir)?;
        if record.pin().model.to_string() != saved.id || record.pin().content != saved.content_id {
            return Err(Fault::Changed);
        }
        let (entry, size, sha256) = provider_weight(&record.manifest().data)?;
        if !entry.to_ascii_lowercase().ends_with(".gguf") {
            return Err(Fault::Unsupported);
        }
        let mut indices = Vec::new();
        let mut partial = false;
        let mut attempts = 0;
        for (index, choice) in candidates.iter().enumerate() {
            if choice.verified || choice.source != first.source || choice.folder != first.folder {
                return Err(Fault::Changed);
            }
            let item = choice.item.as_deref().ok_or(Fault::Changed)?;
            if !ollama_receipt_path(item) {
                continue;
            }
            if attempts == MAX_HINTS {
                partial = true;
                break;
            }
            if candidate_binding("ollama", &choice.folder, Some(item), &root)? != choice.discovery {
                return Err(Fault::Changed);
            }
            attempts += 1;
            match ollama_weight_hint(&root, item, sha256, size) {
                Ok(true) => indices.push(index),
                Ok(false) => {}
                Err(_) => partial = true,
            }
        }
        root.verify()?;
        if first.checked_folder()?.identity() != root.identity()
            || info(
                &dir,
                &vault,
                self.local(false)?.as_ref(),
                saved.location.clone(),
            )? != saved
        {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        profile.verify(self, &binding)?;
        Ok((indices, partial))
    }
}
