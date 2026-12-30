//! Run the complete pinned CPU matrix for an independent qualification host.
//! No vault keys, installation, publication or execution grants live here.
use super::{collector::collect_with, provider::CpuOllama, *};
use crate::local::helper_evidence::{score_observed, validate_unsigned};
mod journal;
use journal::Journal;
use rlq_vault::{fsx::Directory, records};
use std::time::Instant;

/// A catalog pin supplied to the host, never to a candidate.
pub struct CpuTrial {
    pub content_sha256: String,
    pub revision: String,
    pub quantisation: String,
    pub weight_bytes: u64,
}

/// Independently measured by the host. The provider manifest identifies a
/// loaded tag, not its GGUF or the runtime executable.
#[derive(PartialEq, Eq)]
pub struct CpuTarget {
    pub model: String,
    pub provider_manifest: String,
    pub content_sha256: String,
    pub runtime_sha256: String,
    pub hardware_class: String,
    pub installed_bytes: u64,
    pub context: u32,
}

/// Trusted, isolated qualification host. Never implement this with verdicts
/// returned by a candidate. Successful select/reserve calls require cleanup
/// and a durable outcome respectively, including on a failed collection.
pub trait CpuHost: Observer {
    /// Select a fresh, separately authorised and isolated CPU runner for
    /// one attempt. Keep a process handle until confirmed termination.
    fn select(&mut self, pin: &CpuTrial) -> Result<CpuTarget>;
    /// Verify the original process, CPU isolation, model mapping, runtime
    /// and observation health. Fail on any change or owner cancellation.
    fn verify(&self, target: &CpuTarget) -> Result<()>;
    /// Fingerprint the actual runner lifetime (process creation identity,
    /// executable and PID). Never generate a new nonce for a reused runner.
    fn runner_identity(&self) -> Result<[u8; 32]>;
    /// Durably reserve the next attempt before any prompt. Reject gaps,
    /// prior unaccounted attempts or an incomplete previous campaign.
    fn reserve(&mut self, target: &CpuTarget, sequence: u64, run_id: &str) -> Result<()>;
    /// Read the lifetime peak resident bytes of this dedicated runner
    /// through the final case, including preload. Never subtract peaks.
    fn peak_bytes(&mut self) -> Result<u64>;
    /// Persist every complete attempt, including a failing score.
    fn commit(&mut self, run: &Value, passed: bool) -> Result<()>;
    /// Mark an interrupted attempt permanently incomplete. Never splice it.
    fn interrupt(&mut self, run_id: &str) -> Result<()>;
    /// Stop and confirm exit of this runner before another selection.
    fn release(&mut self) -> Result<()>;
}

/// Private draft only. Independent review and signature are still required.
pub struct UnsignedEvaluation(Vec<u8>);
impl UnsignedEvaluation {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn sha256(&self) -> String {
        records::digest(&self.0)
    }
}

/// Six complete attempts in catalog order. An interrupted session has no
/// submit-ready draft. Supply the same exclusive, private, host-controlled
/// parent on restart. The journal never resumes or overwrites an attempt.
/// The independent observer remains responsible for retention and signing.
pub fn collect_cpu_trials(
    scope: &Look,
    selected: Option<&str>,
    host: &mut impl CpuHost,
    parent: &Directory,
) -> Result<UnsignedEvaluation> {
    collect_matrix(scope, selected, host, parent, CpuOllama::exchange_guarded)
}

fn pins() -> Result<Vec<CpuTrial>> {
    let catalogue = records::parse(include_bytes!("../../../../../data/helpers.json"))
        .map_err(|_| Fault::Invalid)?;
    let entries = catalogue
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or(Fault::Invalid)?;
    if entries.len() != 2 || catalogue.get("version") != Some(&json!(1)) {
        return Err(Fault::Invalid);
    }
    let mut seen = std::collections::BTreeSet::new();
    entries
        .iter()
        .map(|item| {
            let field = |key: &str| item.get(key).and_then(Value::as_str).ok_or(Fault::Invalid);
            let hash = field("sha256")?;
            if !seen.insert(hash) {
                return Err(Fault::Invalid);
            }
            let (_, quantisation) = field("path")?
                .strip_suffix(".gguf")
                .and_then(|s| s.rsplit_once('-'))
                .ok_or(Fault::Invalid)?;
            Ok(CpuTrial {
                content_sha256: hash.into(),
                revision: field("revision")?.into(),
                quantisation: quantisation.into(),
                weight_bytes: item
                    .get("weight_bytes")
                    .and_then(Value::as_u64)
                    .ok_or(Fault::Invalid)?,
            })
        })
        .collect()
}

fn collect_matrix(
    scope: &Look,
    selected: Option<&str>,
    host: &mut impl CpuHost,
    parent: &Directory,
    mut exchange: impl FnMut(&mut CpuOllama, Request, &dyn Fn() -> Result<()>) -> Result<Vec<u8>>,
) -> Result<UnsignedEvaluation> {
    scope.require_local_look()?;
    let guard = scope.dialogue_guard()?;
    let mut journal = Journal::create(parent)?;
    let mut candidates = Vec::new();
    let mut lifetimes = std::collections::BTreeSet::new();
    for pin in pins()? {
        let mut history = Vec::new();
        let mut baseline: Option<(CpuTarget, CpuOllama)> = None;
        for sequence in 1..=3u64 {
            guard()?;
            let selected_target = host.select(&pin)?;
            let collect = (|| {
                guard()?;
                host.verify(&selected_target)?;
                let lifetime = host.runner_identity()?;
                if lifetime == [0; 32] || !lifetimes.insert(lifetime) {
                    return Err(Fault::Changed);
                }
                let target = &selected_target;
                if target.content_sha256 != pin.content_sha256
                    || target.installed_bytes < pin.weight_bytes
                    || target.hardware_class.trim().is_empty()
                    || target.hardware_class.len() > 256
                    || clean_field(&target.hardware_class) != target.hardware_class
                    || target.runtime_sha256.len() != 64
                    || !target
                        .runtime_sha256
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                {
                    return Err(Fault::Changed);
                }
                // Retain the adapter across runner lifetimes: its inventory
                // comparison must still detect changes between attempts.
                let (target, provider) = match &mut baseline {
                    Some(pair) if pair.0 != selected_target => return Err(Fault::Changed),
                    Some(pair) => pair,
                    None => {
                        let provider = CpuOllama::new(
                            &target.model,
                            &target.provider_manifest,
                            target.context,
                        )?;
                        baseline.insert((selected_target, provider))
                    }
                };
                let verify_runner = |host: &_| {
                    CpuHost::verify(host, target)?;
                    if CpuHost::runner_identity(host)? != lifetime {
                        return Err(Fault::Changed);
                    }
                    Ok(())
                };
                let environment = json!({
                    "suite_digest":records::digest(SUITE),"runtime_digest":target.runtime_sha256,
                    "hardware_class":target.hardware_class,"model_version":pin.revision,
                    "quantisation":pin.quantisation,"settings":{"temperature":0,"num_gpu":0,
                        "think":false,"use_mmap":true,"peak_method":"dedicated_runner_lifetime_rss",
                        "num_ctx":provider.context(),"provider":"ollama","manifest_sha256":provider.manifest_digest()}
                });
                guard()?;
                verify_runner(host)?;
                let run_id = uuid::Uuid::now_v7().to_string();
                let slot = candidates.len() * 3 + history.len() + 1;
                let reservation = journal.reserve(
                    slot,
                    &json!({
                        "run_id":run_id,"sequence":sequence,"content_sha256":pin.content_sha256,
                        "installed_bytes":target.installed_bytes,"environment":environment,
                        "runner_digest":records::digest(&lifetime),
                    }),
                )?;
                host.reserve(target, sequence, &run_id)?;
                let attempt = (|| {
                    let start = Instant::now();
                    let model = provider.model().to_owned();
                    let trace = collect_with(
                        scope,
                        selected,
                        Provider::Ollama,
                        &model,
                        host,
                        |row| journal.observe(slot, row),
                        |mut request, host, scope_check| {
                            provider.prepare(&mut request)?;
                            host.request(&request)?;
                            let verify = || {
                                guard()?;
                                scope_check()?;
                                reservation.verify()?;
                                verify_runner(host)
                            };
                            verify()?;
                            let response = exchange(provider, request, &verify);
                            host.response(&response)?;
                            guard()?;
                            verify_runner(host)?;
                            Ok(response)
                        },
                    )?;
                    let latency_ms =
                        u64::try_from(start.elapsed().as_millis()).map_err(|_| Fault::Invalid)?;
                    let peak_bytes = host.peak_bytes()?;
                    if latency_ms == 0 || peak_bytes == 0 {
                        return Err(Fault::Restricted);
                    }
                    let run = json!({"run_id":run_id,"sequence":sequence,"content_sha256":pin.content_sha256,
                        "backend":"cpu","environment":environment,"latency_ms":latency_ms,"peak_bytes":peak_bytes,"trace":trace});
                    let passed = score_observed(&run)?;
                    guard()?;
                    verify_runner(host)?;
                    journal.verify()?;
                    guard()?;
                    verify_runner(host)?;
                    host.commit(&run, passed)?;
                    Ok(run)
                })();
                match attempt {
                    Ok(run) => {
                        journal.commit(slot, &run)?;
                        history.push(run);
                    }
                    Err(error) => {
                        let interrupted = host.interrupt(&run_id);
                        journal.interrupt(slot, &run_id)?;
                        interrupted?;
                        return Err(error);
                    }
                }
                guard()?;
                verify_runner(host)
            })();
            host.release()?;
            collect?;
        }
        let (target, _) = baseline.ok_or(Fault::Invalid)?;
        candidates.push(json!({"content_sha256":pin.content_sha256,"installed_bytes":target.installed_bytes,"history":history}));
    }
    guard()?;
    let bytes = serde_json::to_vec(&json!({"version":1,"candidates":candidates}))
        .map_err(|_| Fault::Invalid)?;
    validate_unsigned(&bytes)?;
    guard()?;
    journal.finish(&bytes)?;
    guard()?;
    Ok(UnsignedEvaluation(bytes))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;
