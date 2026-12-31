//! Shared descriptive fit arithmetic. No measurement or execution authority.
use super::*;
use rlq_fit::{Hardware, estimate};
use rlq_model::{Candidate, Role};
use std::collections::{BTreeMap, BTreeSet};

// Only compare estimates from the same inventory and hardware snapshot.
// Each confirmed model has at most one declared entry. Keep the two
// smallest per context so an archive row can exclude its own model.
pub(crate) fn suggest_smaller(rows: &mut [FitRow]) {
    let mut choices = BTreeMap::<u64, Vec<SmallerModel>>::new();
    for row in rows.iter() {
        let Some(e) = &row.estimate else { continue };
        if !matches!(row.chat_input, ChatInput::Declared)
            || e.qualified
            || e.rating == rlq_fit::Rating::TooLarge
        {
            continue;
        }
        let list = choices.entry(e.context).or_default();
        list.push(SmallerModel {
            model_id: row.model_id.clone(),
            name: row.name.clone(),
            context: e.context,
            minimum_bytes: e.minimum_bytes,
        });
        list.sort_unstable_by(|a, b| {
            (a.minimum_bytes, &a.model_id).cmp(&(b.minimum_bytes, &b.model_id))
        });
        list.truncate(2);
    }
    for row in rows {
        if let Some(e) = &row.estimate
            && e.rating == rlq_fit::Rating::TooLarge
            && let Some(list) = choices.get(&e.context)
        {
            row.smaller_model = list
                .iter()
                .find(|c| c.model_id != row.model_id && c.minimum_bytes < e.minimum_bytes)
                .cloned();
        }
    }
}

pub(crate) fn listing_host(
    on: Option<&str>,
    device: &str,
    placement: Option<&str>,
    input: impl std::io::Read,
) -> Result<Hardware> {
    let data = rlq_fit::read_listing(input).map_err(|_| Fault::DeviceListing)?;
    let host = match (on, placement) {
        (Some(description), None) => Hardware::from_listing(description, device, &data),
        (None, Some(kind)) => Hardware::detect()
            .map_err(|_| Fault::Unsupported)?
            .with_listing(kind, device, &data),
        _ => return Err(Fault::DeviceListing),
    }
    .map_err(|_| Fault::DeviceListing)?;
    Ok(host)
}
pub(crate) fn host(on: Option<&str>) -> Result<Hardware> {
    let host = match on {
        Some(s) => Hardware::parse(s).map_err(|_| Fault::HardwareDescription)?,
        None => Hardware::detect().map_err(|_| Fault::Unsupported)?,
    };
    Ok(host)
}

pub(crate) fn append_rows(
    estimates: &mut Vec<FitRow>,
    model: Model,
    manifest: &serde_json::Value,
    context: Option<u64>,
    host: &Hardware,
    mut read: impl FnMut(&str, u64) -> Result<(rlq_model::Facts, BTreeSet<String>)>,
) -> Result<()> {
    let files = manifest
        .get("files")
        .and_then(|a| a.as_array())
        .ok_or(Fault::Damage)?;
    // Metadata is descriptive only. A chat declaration cannot
    // stand in for a fresh byte check or a verified runtime.
    let field = |path: &str| manifest.pointer(path).and_then(|x| x.as_str());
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
        if field("/capabilities/chat") == Some("incomplete") || !facts.tokenizer || !facts.template
        {
            return ChatInput::Incomplete;
        }
        ChatInput::Declared
    };
    let mut sizes = BTreeMap::new();
    let mut shards = rlq_model::ShardNames::default();
    let mut auxiliary_files = 0;
    let mut other_files = 0;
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
            let (facts, names) = read(path, len)?;
            if rlq_model::role(relative, Some(&facts)) == Role::Weights {
                shards.observe(relative, names).map_err(|_| Fault::Damage)?;
            }
            Some(facts)
        } else {
            None
        };
        match rlq_model::role(relative, facts.as_ref()) {
            Role::Weights => {
                if let Some(facts) = facts {
                    sizes.insert(
                        relative,
                        (
                            len,
                            candidates.len(),
                            facts.nonstandard_attention,
                            item.get("sha256").and_then(|s| s.as_str()),
                        ),
                    );
                    candidates.push(Candidate {
                        path: relative,
                        facts,
                    });
                } else {
                    other_files += 1;
                    other = other.checked_add(len).ok_or(Fault::Invalid)?;
                }
            }
            Role::Projector | Role::Helper | Role::Adapter | Role::Base => {
                auxiliary_files += 1;
                aux = aux.checked_add(len).ok_or(Fault::Invalid)?
            }
            Role::Ambiguous => return Err(Fault::Invalid),
            _ => (),
        }
    }
    let variants = rlq_model::variants(&candidates).map_err(|_| Fault::Damage)?;
    for variant in variants {
        let (bytes, nonstandard) = variant
            .paths
            .iter()
            .try_fold((0u64, false), |(sum, flag), path| {
                let (len, _, unusual, _) = sizes.get(path)?;
                Some((sum.checked_add(*len)?, flag || *unusual))
            })
            .ok_or(Fault::Invalid)?;
        let primary = variant.paths.first().ok_or(Fault::Invalid)?;
        let &(_, index, _, digest) = sizes.get(primary).ok_or(Fault::Damage)?;
        let facts = &mut candidates.get_mut(index).ok_or(Fault::Damage)?.facts;
        facts.nonstandard_attention |= nonstandard;
        let context_exceeded = context
            .zip(facts.context)
            .filter(|(requested, maximum)| requested > maximum)
            .map(|(requested, maximum)| ContextExceeded { requested, maximum });
        let result = if context_exceeded.is_some() {
            None
        } else {
            let sizing = match digest {
                Some(pin) if model.confirmed && variant.paths.len() == 1 => {
                    rlq_fit::estimate_entry(bytes, aux, facts, context, host, pin)
                }
                _ => estimate(bytes, aux, Some(facts), context, host),
            };
            Some(sizing.map_err(|_| Fault::Invalid)?)
        };
        estimates.push(FitRow {
            smaller_model: None,
            context_exceeded,
            weight_files: variant.paths.len(),
            auxiliary_files,
            chat_input: chat_input(Some((primary, facts))),
            model_id: model.id.clone(),
            name: model.name.clone(),
            variant: Some((*primary).into()),
            estimate: result,
        });
    }
    if other > 0 || candidates.is_empty() {
        let result = if other == 0 {
            None
        } else {
            Some(estimate(other, aux, None, context, host).map_err(|_| Fault::Invalid)?)
        };
        estimates.push(FitRow {
            smaller_model: None,
            weight_files: other_files,
            auxiliary_files,
            context_exceeded: None,
            chat_input: chat_input(None),
            model_id: model.id,
            name: model.name,
            variant: None,
            estimate: result,
        });
    }
    Ok(())
}

pub(crate) fn report(
    mut estimates: Vec<FitRow>,
    all: bool,
    host: Hardware,
    hypothetical: bool,
) -> Result<FitReport> {
    if estimates.iter().all(|r| r.estimate.is_none())
        && let Some(limit) = estimates
            .iter()
            .filter_map(|r| r.context_exceeded.as_ref())
            .max_by_key(|r| r.maximum)
    {
        return Err(Fault::ContextExceeded(limit.clone()));
    }
    if all {
        suggest_smaller(&mut estimates);
    }
    Ok(FitReport {
        supplied_device: None,
        hardware: host,
        estimates,
        hypothetical,
        measured: false,
    })
}

pub struct SuppliedDevice<'a> {
    pub id: &'a str,
    pub placement: Option<&'a str>,
    pub input: &'a mut dyn std::io::Read,
}

pub fn portable_fit(
    path: &std::path::Path,
    selector: Option<&str>,
    on: Option<&str>,
    context: Option<u64>,
    listing: Option<SuppliedDevice<'_>>,
) -> Result<FitReport> {
    portable_fit_with(path, selector, on, context, listing, None)
}

pub(super) fn portable_fit_with(
    path: &std::path::Path,
    selector: Option<&str>,
    on: Option<&str>,
    context: Option<u64>,
    listing: Option<SuppliedDevice<'_>>,
    engines: Option<&rlq_vault::EngineSnapshot>,
) -> Result<FitReport> {
    if context == Some(0) {
        return Err(Fault::Invalid);
    }
    let hypothetical = on.is_some() || listing.is_some();
    let supplied_device = listing
        .as_ref()
        .filter(|_| on.is_none())
        .map(|d| d.id.to_owned());
    let hardware = match listing {
        Some(device) => listing_host(on, device.id, device.placement, device.input)?,
        None => host(on)?,
    };
    let (drive, models) = connected(path)?;
    let selected = selector.map(|s| select_model(&models, s)).transpose()?;
    if drive.records().iter().any(|r| {
        r.altered
            && selected
                .as_ref()
                .is_none_or(|id| *id == r.pin.model.to_string())
    }) {
        return Err(Fault::Altered);
    }
    let mut estimates = Vec::new();
    let verify = || -> Result<()> {
        if let Some(reader) = engines {
            reader.verify_with_models(&drive).map_err(evidence_error)?;
        }
        Ok(())
    };
    drive.visit_headers_checked::<Fault>(
        selected.as_deref(),
        |entry, manifest, headers| {
            append_rows(
                &mut estimates,
                unconfirmed_model(entry),
                &manifest.data,
                context,
                &hardware,
                |path, size| {
                    headers.gguf(path, size).map_err(|e| {
                        if e.0 == std::io::ErrorKind::Unsupported {
                            Fault::Unsupported
                        } else {
                            evidence_error(e)
                        }
                    })
                },
            )
        },
        verify,
    )?;
    let mut result = report(estimates, selector.is_none(), hardware, hypothetical)?;
    result.supplied_device = supplied_device;
    Ok(result)
}
