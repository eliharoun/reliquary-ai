use super::*;
use rlq_fit::{Hardware, estimate};
use rlq_model::{Candidate, Role};
use std::collections::BTreeMap;

impl Context {
    pub fn fit(
        &self,
        selector: Option<&str>,
        on: Option<&str>,
        context: Option<u64>,
    ) -> Result<FitReport> {
        let host = match on {
            Some(s) => Hardware::parse(s).map_err(|_| Fault::Invalid)?,
            None => Hardware::detect().map_err(|_| Fault::Unsupported)?,
        };
        if context == Some(0) {
            return Err(Fault::Invalid);
        }
        let models = if let Some(s) = selector {
            vec![self.resolve(s)?.2]
        } else {
            self.list()?
        };
        let v = self.open()?;
        let mut estimates = vec![];
        for model in models {
            let (group, leaf) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(group)?.child(leaf)?;
            let (reference, _) = disk::metadata(&v, &dir)?;
            if reference.pin().model.to_string() != model.id
                || reference.pin().content != model.content_id
            {
                return Err(Fault::Changed);
            }
            let files = reference
                .manifest()
                .data
                .get("files")
                .and_then(|a| a.as_array())
                .ok_or(Fault::Damage)?;
            // Metadata is descriptive only. A chat declaration cannot
            // stand in for a fresh byte check or a verified runtime.
            let field = |path: &str| {
                reference
                    .manifest()
                    .data
                    .pointer(path)
                    .and_then(|x| x.as_str())
            };
            let chat_input = |primary: Option<(&str, &rlq_model::Facts)>| {
                if !model.confirmed {
                    return ChatInput::Unconfirmed;
                }
                let Some((path, facts)) = primary else {
                    return ChatInput::ArchiveOnly;
                };
                if field("/variant/purpose") != Some("ready")
                    || field("/variant/entry").and_then(|v| v.strip_prefix("files/")) != Some(path)
                {
                    return ChatInput::ArchiveOnly;
                }
                if field("/capabilities/chat") == Some("incomplete")
                    || !facts.tokenizer
                    || !facts.template
                {
                    return ChatInput::Incomplete;
                }
                ChatInput::Declared
            };
            let mut sizes = BTreeMap::new();
            let mut aux = 0u64;
            let mut candidates = Vec::new();
            let mut other = 0u64;
            for item in files {
                let path = item
                    .get("path")
                    .and_then(|p| p.as_str())
                    .ok_or(Fault::Damage)?;
                let len = item
                    .get("size")
                    .and_then(|v| v.as_u64())
                    .ok_or(Fault::Damage)?;
                let relative = path.strip_prefix("files/").ok_or(Fault::Damage)?;
                let facts = if relative.to_ascii_lowercase().ends_with(".gguf") {
                    let file = dir.read_path(path)?;
                    let stamp = rlq_vault::fsx::Stamp::read(&file)?;
                    let facts = rlq_model::gguf(&file).map_err(|_| Fault::Unsupported)?;
                    if stamp.len != len || rlq_vault::fsx::Stamp::read(&file)? != stamp {
                        return Err(Fault::Changed);
                    }
                    Some(facts)
                } else {
                    None
                };
                match rlq_model::role(relative, facts.as_ref()) {
                    Role::Weights => {
                        if let Some(facts) = facts {
                            sizes.insert(relative, len);
                            candidates.push(Candidate {
                                path: relative,
                                facts,
                            });
                        } else {
                            other = other.checked_add(len).ok_or(Fault::Invalid)?;
                        }
                    }
                    Role::Projector | Role::Helper | Role::Adapter | Role::Base => {
                        aux = aux.checked_add(len).ok_or(Fault::Invalid)?
                    }
                    Role::Ambiguous => return Err(Fault::Invalid),
                    _ => (),
                }
            }
            let variants = rlq_model::variants(&candidates).map_err(|_| Fault::Damage)?;
            for variant in variants {
                let bytes = variant
                    .paths
                    .iter()
                    .try_fold(0u64, |sum, path| sum.checked_add(*sizes.get(path)?))
                    .ok_or(Fault::Invalid)?;
                let primary = variant.paths.first().ok_or(Fault::Invalid)?;
                let facts = &candidates
                    .iter()
                    .find(|f| f.path == *primary)
                    .ok_or(Fault::Damage)?
                    .facts;
                let result = estimate(bytes, aux, Some(facts), context, &host)
                    .map_err(|_| Fault::Invalid)?;
                estimates.push(FitRow {
                    chat_input: chat_input(Some((primary, facts))),
                    model_id: model.id.clone(),
                    name: model.name.clone(),
                    variant: Some((*primary).into()),
                    estimate: Some(result),
                });
            }
            if other > 0 || candidates.is_empty() {
                let result = if other == 0 {
                    None
                } else {
                    Some(estimate(other, aux, None, context, &host).map_err(|_| Fault::Invalid)?)
                };
                estimates.push(FitRow {
                    chat_input: chat_input(None),
                    model_id: model.id,
                    name: model.name,
                    variant: None,
                    estimate: result,
                });
            }
            dir.verify()?;
        }
        v.unchanged()?;
        Ok(FitReport {
            hardware: host,
            estimates,
            hypothetical: on.is_some(),
            measured: false,
        })
    }
}

impl Context {
    /// This inspection cannot authorise a subsequent launch.
    pub fn run_check(&self, selector: &str, context: Option<u64>) -> Result<RunCheck> {
        if context == Some(0) {
            return Err(Fault::Invalid);
        }
        let (vault, dir, model, check) = self.scan(selector)?;
        self.assess(&vault, &dir, model, check, context)
    }
    fn assess(
        &self,
        vault: &Vault,
        dir: &Directory,
        model: Model,
        check: Check,
        context: Option<u64>,
    ) -> Result<RunCheck> {
        if !model.confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if !check.intact() {
            return Err(Fault::Damage);
        }
        let (reference, _) = disk::metadata(vault, dir)?;
        if *reference.pin() != check.pin {
            return Err(Fault::Changed);
        }
        let field = |key: &str| {
            reference
                .manifest()
                .data
                .pointer(key)
                .and_then(|x| x.as_str())
        };
        let status = if field("/variant/purpose") != Some("ready") {
            RunStatus::ArchiveOnly
        } else if field("/capabilities/chat") == Some("incomplete") {
            RunStatus::Incomplete
        } else {
            let entry = field("/variant/entry")
                .and_then(|p| p.strip_prefix("files/"))
                .ok_or(Fault::Damage)?;
            let facts =
                rlq_model::gguf(&dir.read_path(field("/variant/entry").ok_or(Fault::Damage)?)?)
                    .map_err(|_| Fault::Unsupported)?;
            if !facts.tokenizer || !facts.template {
                RunStatus::Incomplete
            } else {
                let fit = self.fit(Some(&model.id), None, context)?;
                let row = fit
                    .estimates
                    .iter()
                    .find(|row| row.variant.as_deref() == Some(entry))
                    .and_then(|r| r.estimate.as_ref())
                    .ok_or(Fault::Unsupported)?;
                match row.rating {
                    rlq_fit::Rating::TooLarge => RunStatus::TooLarge,
                    _ if row.qualified => RunStatus::Unsupported,
                    _ => RunStatus::MissingRuntime,
                }
            }
        };
        Ok(RunCheck {
            model_id: model.id,
            status,
            execution: false,
            history: false,
        })
    }
}

impl Context {
    pub fn drill(&self) -> Result<Drill> {
        if !self.offline {
            return Err(Fault::Invalid);
        }
        let v = self.open()?;
        let local = self.local(false)?;
        let mut outcomes = vec![];
        let failed = |id: String| RunCheck {
            model_id: id,
            status: RunStatus::FailedVerification,
            execution: false,
            history: false,
        };
        for (name, is_dir) in v.models.entries()? {
            if !is_dir {
                outcomes.push(failed(String::new()));
                continue;
            }
            let group = v.models.child(&name)?;
            for (leaf, is_dir) in group.entries()? {
                let mut id = String::new();
                let inspect = || -> Result<RunCheck> {
                    if !is_dir {
                        return Err(Fault::Damage);
                    }
                    let dir = group.child(&leaf)?;
                    let model = info(&dir, &v, local.as_ref(), format!("{name}/{leaf}"))?;
                    id.clone_from(&model.id);
                    let check =
                        disk::inspect(&v, local.as_ref().ok_or(Fault::UnknownIdentity)?, &dir)?;
                    if check.pin.model.to_string() != model.id
                        || check.pin.content != model.content_id
                    {
                        return Err(Fault::Changed);
                    }
                    self.assess(&v, &dir, model, check, None)
                };
                let mut inspect = inspect;
                let result = match inspect() {
                    Ok(ok) => ok,
                    Err(Fault::Unsupported) => RunCheck {
                        status: RunStatus::Unsupported,
                        ..failed(id)
                    },
                    Err(_) => failed(id),
                };
                outcomes.push(result)
            }
        }
        v.unchanged()?;
        outcomes.sort_by(|a, b| a.model_id.cmp(&b.model_id));
        let isolation = rlq_engine::isolation::Evidence::untested(self.offline);
        let protection = isolation.protection();
        Ok(Drill {
            offline: isolation.application_offline,
            isolation_verified: protection == rlq_engine::isolation::Protection::Enforced,
            isolation,
            protection,
            capability_passes: 0,
            outcomes,
        })
    }
}
impl Context {
    pub fn shrink_check(&self, selector: &str) -> Result<ShrinkCheck> {
        let (v, dir, m, c) = self.scan(selector)?;
        if !m.confirmed {
            return Err(Fault::UnknownIdentity);
        }
        if !c.intact() {
            return Err(Fault::Damage);
        }
        let (r, _) = disk::metadata(&v, &dir)?;
        if *r.pin() != c.pin {
            return Err(Fault::Changed);
        }
        let mut candidates = vec![];
        let mut precision = true;
        for item in r
            .manifest()
            .data
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or(Fault::Damage)?
        {
            let path = item
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or(Fault::Damage)?;
            if !path.to_ascii_lowercase().ends_with(".gguf") {
                continue;
            }
            let rel = path.strip_prefix("files/").ok_or(Fault::Damage)?;
            let facts = rlq_model::gguf(dir.read_path(path)?).map_err(|_| Fault::Unsupported)?;
            if rlq_model::role(rel, Some(&facts)) != Role::Weights {
                return Err(Fault::Unsupported);
            }
            precision &= facts.shrinkable();
            candidates.push(Candidate { path: rel, facts });
        }
        let eligible_precision =
            precision && rlq_model::variants(&candidates).is_ok_and(|v| v.len() == 1);
        Ok(ShrinkCheck {
            model_id: m.id,
            original_bytes: m.total_bytes,
            eligible_precision,
            quantizer_verified: false,
            output_bytes: None,
            workspace_bytes: None,
            execution: false,
        })
    }
}
