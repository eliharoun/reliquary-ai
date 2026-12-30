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
    models: BTreeSet<String>,
    fixture: bool,
}

impl Eligibility {
    pub(super) fn new(original: &str, prompt: &str, state: Option<&Value>) -> Self {
        let mut result = Self {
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
