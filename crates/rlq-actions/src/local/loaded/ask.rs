//! A single reviewed question for a verified loaded tag. Do not export
//! tool inputs, preview plans or raw inspection results to the web view.
use super::*;
use crate::brain::{Provider, dialogue};
use crate::{Look, Reply, clean_field};

fn validate(prompt: &str, scope: &str, confirmation: &str) -> Result<bool> {
    if prompt.trim().is_empty() || clean_field(prompt) != prompt {
        return Err(Fault::Invalid);
    }
    match (scope, confirmation) {
        ("question", "ASK 127.0.0.1:11434") => Ok(false),
        ("inventory", "INVENTORY 127.0.0.1:11434") => Ok(true),
        _ => Err(Fault::Restricted),
    }
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "list_models"
            | "list_drives"
            | "check_fit"
            | "plan_check"
            | "plan_remove"
            | "plan_set"
            | "plan_shrink"
    )
}

impl DesktopLoaded {
    pub fn ask(
        mut self,
        cx: &Context,
        selection: (&str, &str, &str),
        prompt: &str,
        scope: &str,
        confirmation: &str,
    ) -> Result<(Self, Value)> {
        let (id, drive, model) = selection;
        if self.id != id || self.drive != drive || self.model != model || ollama::port() != 11434 {
            return Err(Fault::Restricted);
        }
        let Target::Ollama { tag, .. } = &self.target else {
            return Err(Fault::Restricted);
        };
        let inventory = validate(prompt, scope, confirmation)?;
        self.verify(cx)?;
        let look = Look::new(cx.home.clone(), cx.vault.clone(), inventory)?.bind_helper()?;
        if look
            .helper_specs()
            .iter()
            .any(|spec| !inventory || !allowed(spec.name))
        {
            return Err(Fault::Restricted);
        }
        let check = || -> Result<()> {
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
            self.verify_deadline()?;
            self.verified_tag(cx)?;
            self.verify_deadline()?;
            look.verify_scope()?;
            rlq_source::hub::poll().map_err(|_| Fault::Cancelled)
        };
        let mut inspections = vec![];
        let answer = dialogue(
            &look,
            Provider::Ollama,
            tag,
            prompt,
            |mut request| {
                check()?;
                request.ollama_context(self.context)?;
                let raw = rlq_source::local_chat::exchange(request.endpoint, Some(&request.body))
                    .map_err(|_| Fault::Offline)?;
                check()?;
                Ok(raw)
            },
            &mut inspections,
        )?;
        let limited = answer.is_none();
        let (kind, text) = match answer {
            Some(Reply::Answer { answer }) => ("answer", answer),
            Some(Reply::Question { question }) => ("question", question),
            Some(Reply::Action { .. }) => return Err(Fault::Restricted),
            None => ("limit", String::new()),
        };
        let names = inspections
            .iter()
            .map(|entry| {
                entry
                    .get("action")
                    .and_then(Value::as_str)
                    .filter(|name| inventory && allowed(name))
                    .ok_or(Fault::Restricted)
            })
            .collect::<Result<Vec<_>>>()?;
        self.verify(cx)?;
        self.root.require_local_write()?;
        rlq_source::hub::poll().map_err(|_| Fault::Cancelled)?;
        self.id = Uuid::now_v7().to_string();
        self.created = Instant::now();
        let mut report = json!({"id":id,"vault_id":drive,"model_id":model,
            "context":self.context,"history":false,"scope":scope,"kind":kind,
            "text":text,"inspections":names,"inquiry":{"id":self.id,"address":self.address()}});
        if limited {
            let (summary, _) = crate::brain::limit_guidance(&inspections)?;
            report
                .as_object_mut()
                .ok_or(Fault::Invalid)?
                .insert("summary".into(), summary);
        }
        Ok((self, report))
    }
}

#[test]
fn question_and_inventory_are_separate_decisions() {
    let question = "ASK 127.0.0.1:11434";
    let inventory = "INVENTORY 127.0.0.1:11434";
    assert!(matches!(validate("hello", "question", question), Ok(false)));
    assert!(matches!(
        validate(&"💡".repeat(2000), "inventory", inventory),
        Ok(true)
    ));
    assert!(validate("hello", "inventory", question).is_err());
    assert!(validate("hello", "question", inventory).is_err());
    for input in [" ", "a\u{202e}b", "a\nb", &"💡".repeat(2001)] {
        assert!(validate(input, "question", question).is_err());
    }
    for name in [
        "get_job",
        "get_log",
        "plan_add",
        "plan_copy",
        "plan_save",
        "apply_plan",
    ] {
        assert!(!allowed(name));
    }
}
