//! Retain only a fingerprint of a complete visible conversation. The host
//! owns approval and persistence. Neither capability is available by default.
use super::*;
use std::sync::Arc;
pub type Save = Box<dyn FnMut(&[[String; 2]]) -> Result<(), Denied> + Send>;

#[derive(Default)]
struct Latest {
    digest: Option<String>,
    saved: bool,
}
pub(super) struct History {
    latest: Arc<Mutex<Latest>>,
    save: Arc<Mutex<Save>>,
}
pub(super) struct Recording {
    latest: Arc<Mutex<Latest>>,
    input: Prompt,
    text: String,
}
fn digest(turns: &[[String; 2]]) -> Result<String, Denied> {
    let bytes = serde_json::to_vec(turns).map_err(|_| Denied::BadRequest)?;
    Ok(rlq_vault::records::digest(&bytes))
}
impl History {
    pub(super) fn new(save: Save) -> Self {
        Self {
            latest: Default::default(),
            save: Arc::new(Mutex::new(save)),
        }
    }
    pub(super) fn begin(&self, input: Prompt) -> Result<Recording, Denied> {
        let mut last = self.latest.lock().map_err(|_| Denied::Unavailable)?;
        if !input.turns.is_empty() && last.digest.as_ref() != Some(&digest(&input.turns)?) {
            return Err(Denied::Forbidden);
        }
        *last = Latest::default();
        Ok(Recording {
            latest: self.latest.clone(),
            input,
            text: String::new(),
        })
    }
    pub(super) async fn submit(&self, turns: Vec<[String; 2]>) -> Result<(), Denied> {
        {
            let mut last = self.latest.lock().map_err(|_| Denied::Unavailable)?;
            if turns.is_empty()
                || turns.len() > 16
                || last.saved
                || last.digest.as_ref() != Some(&digest(&turns)?)
            {
                return Err(Denied::Forbidden);
            }
            // Consume before approval. An ambiguous storage failure must not replay.
            last.saved = true;
        }
        let save = self.save.clone();
        tokio::task::spawn_blocking(move || {
            let mut approve = save.lock().map_err(|_| Denied::Unavailable)?;
            approve(&turns)
        })
        .await
        .map_err(|_| Denied::Unavailable)?
    }
}
impl Recording {
    pub(super) fn append(&mut self, text: &str) {
        self.text.push_str(text)
    }
    pub(super) fn finish(self) -> Result<(), Denied> {
        let mut turns = self.input.turns;
        turns.push([self.input.prompt, self.text]);
        self.latest.lock().map_err(|_| Denied::Unavailable)?.digest = Some(digest(&turns)?);
        Ok(())
    }
}
