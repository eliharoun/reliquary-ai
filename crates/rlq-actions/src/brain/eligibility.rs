//! Per-turn prerequisites only. Scope and consent remain the authority.
use super::*;
use std::collections::BTreeSet;

pub(super) fn targeted(name: &str) -> bool {
    matches!(
        name,
        "plan_check" | "plan_remove" | "plan_copy" | "plan_shrink" | "check_fit"
    )
}

pub(super) struct Eligibility {
    budget: bool,
    listing: bool,
    drive_only: bool,
    models: BTreeSet<String>,
    fixture: bool,
}

// English cues can only withhold a listing. They never select a tool,
// confer consent, or construct arguments from user text.
fn listing_request(prompt: &str) -> bool {
    let text = prompt.to_ascii_lowercase();
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    words.clone().any(|word| {
        matches!(
            word,
            "list"
                | "show"
                | "display"
                | "which"
                | "what"
                | "how"
                | "available"
                | "free"
                | "remaining"
                | "saved"
                | "confirmed"
                | "archived"
                | "inventory"
        )
    }) && words.any(|word| {
        matches!(
            word,
            "model"
                | "models"
                | "vault"
                | "vaults"
                | "drive"
                | "drives"
                | "disk"
                | "disks"
                | "space"
                | "storage"
                | "bytes"
                | "archived"
                | "inventory"
        )
    })
}

// A request about storage alone should not expose the model inventory.
// Leave mixed requests to the normal per-turn grant check.
fn drive_only(prompt: &str) -> bool {
    let text = prompt.to_ascii_lowercase();
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    words.clone().any(|word| {
        matches!(
            word,
            "drive" | "drives" | "disk" | "disks" | "space" | "storage" | "bytes" | "capacity"
        )
    }) && !words.any(|word| {
        matches!(
            word,
            "model"
                | "models"
                | "archived"
                | "archive"
                | "archives"
                | "saved"
                | "confirmed"
                | "inventory"
                | "files"
                | "filesets"
        )
    })
}

impl Eligibility {
    // A broad inventory grant can collapse to two lookups after checking
    // prerequisites. Do not treat either as a default for a vague request.
    // Single-listing scopes are an explicit user choice.
    pub(super) fn limit_listings(&self, offered: &mut Vec<&Value>) {
        if offered.len() == 2
            && ["list_models", "list_drives"]
                .iter()
                .all(|name| offered.iter().any(|t| t["action"] == *name))
        {
            if !self.listing {
                offered.clear();
            } else if self.drive_only {
                offered.retain(|tool| tool["action"] == "list_drives");
            }
        }
    }

    pub(super) fn new(original: &str, prompt: &str, state: Option<&Value>) -> Self {
        let mut result = Self {
            drive_only: drive_only(prompt),
            listing: original == prompt && listing_request(prompt),
            budget: original == prompt && arguments::has_capacity(prompt),
            models: BTreeSet::new(),
            fixture: state.is_some(),
        };
        if let Some(state) = state {
            if let Some(alias) = state.get("model_id").and_then(Value::as_str) {
                result.include(alias);
            }
        } else if original == prompt {
            for word in prompt.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-')) {
                result.include(word);
            }
        }
        result
    }

    fn include(&mut self, id: &str) {
        if id.len() == 36 && rlq_vault::records::id(id).is_ok() {
            self.models.insert(id.to_owned());
        }
    }

    pub(super) fn observe(&mut self, action: &str, value: &Value, shown: &str) {
        if self.fixture || action != "list_models" {
            return;
        }
        // Only confirmed rows from this host call qualify. A clipped
        // observation must include both quotes around the complete ID.
        if let Some(rows) = value.get("models").and_then(Value::as_array) {
            for id in rows.iter().filter_map(|r| r.get("model_id")?.as_str()) {
                if shown.contains(&format!(r#""model_id":"{id}""#)) {
                    self.include(id);
                }
            }
        }
    }

    pub(super) fn offers(&self, action: &str) -> bool {
        if targeted(action) {
            !self.models.is_empty()
        } else {
            action != "plan_set" || self.budget
        }
    }

    pub(super) fn known(&self, id: &str) -> bool {
        self.models.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "01930fff-aaa0-7000-8000-000000000001";
    const B: &str = "01930fff-aaa0-7000-8000-000000000002";

    #[test]
    fn inventory_fallback_requires_a_listing_request() {
        let models = json!({"action":"list_models"});
        let drives = json!({"action":"list_drives"});
        for prompt in [
            "",
            "Can you help?",
            "Buy a drive",
            "What is the time?",
            "Show the modeless window",
        ] {
            let policy = Eligibility::new(prompt, prompt, None);
            let mut both = vec![&drives, &models];
            policy.limit_listings(&mut both);
            assert!(both.is_empty());
            let mut one = vec![&models];
            policy.limit_listings(&mut one);
            assert_eq!(one, [&models]);
        }
        for prompt in [
            "List my models",
            "Which models are on this drive?",
            "Show my disk and archives",
            "Show my INVENTORY",
            "Use list_models",
        ] {
            let mut both = vec![&models, &drives];
            Eligibility::new(prompt, prompt, None).limit_listings(&mut both);
            assert_eq!(both, [&models, &drives]);
        }
        for prompt in [
            "Available storage?",
            "What is on the disk?",
            "How much free space?",
            "List DRIVES",
        ] {
            let policy = Eligibility::new(prompt, prompt, None);
            let mut both = vec![&models, &drives];
            policy.limit_listings(&mut both);
            assert_eq!(both, [&drives]);
            let mut narrow = vec![&models];
            policy.limit_listings(&mut narrow);
            assert_eq!(narrow, [&models]);
        }
    }

    #[test]
    fn only_whole_explicit_arguments_qualify() {
        for question in [
            format!("x{A}"),
            format!("{A}_"),
            A.to_uppercase(),
            format!("-{A}"),
        ] {
            assert!(!Eligibility::new(&question, &question, None).known(A));
        }
        let text = format!("Check ({A}) for 20 GB.");
        let clean = Eligibility::new(&text, &text, None);
        assert!(clean.known(A) && clean.offers("plan_set"));
        assert!(!clean.known(B));
        let changed = Eligibility::new(&format!("\n{text}"), &text, None);
        assert!(!changed.known(A) && !changed.offers("plan_set"));
        assert!(changed.offers("list_models"));
    }

    #[test]
    fn listing_must_expose_complete_confirmed_id() -> Result<()> {
        let value = json!({"models":[{"model_id":A},{"model_id":B}]});
        let full = value.to_string();
        let clipped = &full[..full.find(B).ok_or(Fault::Invalid)? + B.len()];
        let mut live = Eligibility::new("?", "?", None);
        live.observe("plan_check", &value, &full);
        assert!(!live.offers("check_fit"));
        live.observe("list_models", &value, clipped);
        assert!(live.known(A) && live.offers("check_fit"));
        assert!(!live.known(B));
        let mut fixture = Eligibility::new(A, A, Some(&json!({"model_id":B,"hint":A})));
        fixture.observe("list_models", &value, &full);
        assert!(!fixture.known(A) && fixture.known(B));
        Ok(())
    }
}
