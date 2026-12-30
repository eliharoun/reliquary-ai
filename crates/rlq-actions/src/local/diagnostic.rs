//! A live review is owned by the dedicated watcher. Presentation data,
//! including a copied plan hash, can never recreate its selected inputs.
pub(super) mod handoff;
mod serving;
pub use serving::{ServingPair, ServingReview, ServingSelection, relay_worker, serving_worker};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod native;
use super::*;
pub use handoff::diagnostic_worker;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) use native::{
    ask_comparison, ask_comparison_judge, ask_comparison_save, ask_conversion, ask_vault_chat,
    view_comparison,
};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use native::{validate_gallery_prompt, verify_consent_helper};
use rlq_engine::isolation::{Evidence, Method, Protection as IsolationProtection};
use rlq_engine::supervision::{ReviewedDiagnostic, Watcher};
use rlq_vault::fsx::{DiagnosticSession, Stamp};
use std::time::{Duration, Instant};

const RESERVE: u64 = 2 << 30;
const LIFETIME: i64 = 1800;

fn stamp(dir: &Directory, name: &str) -> Result<Option<Stamp>> {
    optional(dir.read(name))?
        .map(|f| Stamp::read(&f).map_err(Fault::from))
        .transpose()
}

pub(super) fn policy(cx: &Context, v: &Vault, local: &Directory, model: &str) -> Result<String> {
    if !cx.offline || cx.kit.is_some() || !matches!(cx.caller.as_str(), "cli" | "desktop") {
        return Err(Fault::Restricted);
    }
    let profile = Profile::capture(cx)?;
    if local.identity_key(false)?.public_key() != v.public_key {
        return Err(Fault::UnknownIdentity);
    }
    let observed = digest(&(
        "diagnostic-policy-v1",
        &cx.caller,
        profile.binding(cx)?,
        local.identity(),
        local.local_id(false)?,
        v.root.identity(),
        v.descriptor_digest(),
        v.state.identity(),
        v.journal.identity(),
        DiagnosticSession::storage()?.0,
        stamp(local, "identity.key")?,
        stamp(local, "host.id")?,
        stamp(local, "config.toml")?,
        stamp(local, "drives.json")?,
        stamp(local, &format!("{}-{model}.pin", v.id))?,
    ))?;
    local.verify()?;
    v.root.verify()?;
    Ok(observed)
}

pub(super) fn baseline(v: &Vault, local: &Directory, model: &str) -> Result<String> {
    digest(&(
        stamp(&v.state, &format!("{model}.json"))?,
        stamp(local, &format!("{}-{model}.runs", v.id))?,
    ))
}

pub(super) fn combined_space<const N: usize>(volumes: [(u64, u64, u64); N]) -> Result<()> {
    for (device, _, free_bytes) in volumes {
        let needed_bytes = volumes
            .iter()
            .filter(|entry| entry.0 == device)
            .try_fold(RESERVE, |total, (_, n, _)| total.checked_add(*n))
            .ok_or(Fault::Invalid)?;
        if free_bytes < needed_bytes {
            return Err(Fault::SpaceShortfall {
                needed_bytes,
                free_bytes,
            });
        }
    }
    Ok(())
}

fn budgets(v: &Vault, local: &Directory, session: u64) -> Result<(u64, u64, u64)> {
    let (unit, _) = v.state.available()?;
    // One replacement state up to 1 MiB, plus allocation units for the
    // partial block, writer and journal. The profile holds the local witness.
    let state = unit
        .checked_mul(5)
        .and_then(|n| n.checked_add(1 << 20))
        .ok_or(Fault::Invalid)?;
    let profile = session
        .checked_add(local.available()?.0)
        .ok_or(Fault::Invalid)?;
    let (parent, workspace, free) = DiagnosticSession::storage()?;
    combined_space([
        (v.state.identity().device, state, v.state.available()?.1),
        (local.identity().device, profile, local.available()?.1),
        (parent.device, workspace, free),
    ])?;
    Ok((state, profile, workspace))
}

struct Consent {
    plan: DiagnosticPlan,
    policy: String,
    baseline: String,
    observed: String,
    started: Instant,
}

impl Consent {
    fn hash(&self) -> Result<String> {
        let mut value = serde_json::to_value(&self.plan).map_err(|_| Fault::Invalid)?;
        value
            .as_object_mut()
            .ok_or(Fault::Invalid)?
            .remove("plan_hash");
        digest(&(
            "offline-diagnostic-v1",
            value,
            &self.policy,
            &self.baseline,
            &self.observed,
        ))
    }

    fn confirm(&self, displayed: &str, record: bool, now: i64) -> Result<()> {
        if !record {
            return Err(Fault::Cancelled);
        }
        if self.plan.plan_hash != displayed || self.hash()? != displayed {
            return Err(Fault::Changed);
        }
        if !(self.plan.created_at..self.plan.expires_at).contains(&now)
            || self.started.elapsed() >= Duration::from_secs(LIFETIME as u64)
        {
            return Err(Fault::Expired);
        }
        Ok(())
    }

    fn verify(&self, cx: &Context) -> Result<()> {
        let v = cx.open()?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        let plan = &self.plan;
        if policy(cx, &v, &local, &plan.model_id)? != self.policy
            || baseline(&v, &local, &plan.model_id)? != self.baseline
            || budgets(&v, &local, plan.runtime.session_peak_bytes)?
                != (
                    plan.state_budget_bytes,
                    plan.profile_budget_bytes,
                    plan.workspace_budget_bytes,
                )
        {
            return Err(Fault::Changed);
        }
        let (selected, dir, model) = cx.resolve(&plan.model_id)?;
        if selected.id != v.id
            || model.id != plan.model_id
            || model.content_id != plan.content_id
            || !model.confirmed
        {
            return Err(Fault::Changed);
        }
        let (reference, _) = disk::metadata(&selected, &dir)?;
        let entry = reference
            .manifest()
            .data
            .pointer("/variant/entry")
            .and_then(|v| v.as_str())
            .and_then(|s| s.strip_prefix("files/"))
            .ok_or(Fault::Changed)?;
        let report = cx.fit(
            Some(&plan.model_id),
            None,
            Some(u64::from(plan.inputs.context)),
        )?;
        if !report.estimates.iter().any(|row| {
            row.model_id == plan.model_id
                && row.variant.as_deref() == Some(entry)
                && row.estimate.as_ref().is_some_and(|est| {
                    !est.qualified
                        && !matches!(est.rating, rlq_fit::Rating::TooLarge)
                        && est.context == u64::from(plan.inputs.context)
                })
                && row.context_exceeded.is_none()
        }) {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

pub struct DiagnosticReview {
    cx: Context,
    consent: Consent,
    reviewed: ReviewedDiagnostic,
    verification_key: String,
    signer: String,
}

impl Context {
    fn diagnostic_consent(
        &self,
        v: &Vault,
        local: &Directory,
        model: &Model,
        observed: String,
        inputs: rlq_engine::inputs::InputSummary,
        runtime: rlq_engine::release::Candidate,
    ) -> Result<Consent> {
        let (state_budget_bytes, profile_budget_bytes, workspace_budget_bytes) =
            budgets(v, local, runtime.session_peak_bytes)?;
        let created_at = Timestamp::now().as_second();
        let plan = DiagnosticPlan {
            version: 1,
            plan_id: Uuid::now_v7().to_string(),
            plan_hash: String::new(),
            created_at,
            expires_at: created_at.checked_add(LIFETIME).ok_or(Fault::Invalid)?,
            caller: self.caller.clone(),
            action: "diagnostic.chat-v1".into(),
            effect: Effect::Costly,
            vault_id: v.id.to_string(),
            model_id: model.id.clone(),
            content_id: model.content_id.clone(),
            inputs,
            runtime,
            isolation: if cfg!(target_os = "macos") {
                "mac_sandbox"
            } else {
                "namespace"
            }
            .into(),
            offline: true,
            network: false,
            execution: true,
            record_measurement: true,
            history: false,
            max_tokens: 64,
            reserve_bytes: RESERVE,
            state_budget_bytes,
            profile_budget_bytes,
            workspace_budget_bytes,
        };
        let mut consent = Consent {
            plan,
            policy: policy(self, v, local, &model.id)?,
            baseline: baseline(v, local, &model.id)?,
            observed,
            started: Instant::now(),
        };
        consent.plan.plan_hash = consent.hash()?;
        consent.verify(self)?;
        Ok(consent)
    }

    /// Only the exact, confirmed local copy is eligible. Review is read-only.
    pub fn review_diagnostic(
        self,
        vault_id: &str,
        model_id: &str,
        context: u32,
        version: &str,
        key: &str,
    ) -> Result<DiagnosticReview> {
        if !self.offline || self.kit.is_some() || !matches!(self.caller.as_str(), "cli" | "desktop")
        {
            return Err(Fault::Restricted);
        }
        if context == 0 || records::id(vault_id).is_err() || records::id(model_id).is_err() {
            return Err(Fault::Invalid);
        }
        Self::validate_runtime_key(key, Some(version))?;
        let (v, dir, model) = self.resolve(model_id)?;
        if v.id.to_string() != vault_id || model.id != model_id {
            return Err(Fault::Changed);
        }
        let generation = v.generation(&self.vault)?;
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let policy = policy(&self, &v, &local, model_id)?;
        let baseline = baseline(&v, &local, model_id)?;
        let check = disk::inspect(&v, &local, &dir)?;
        if check.pin.model.to_string() != model_id || check.pin.content != model.content_id {
            return Err(Fault::Changed);
        }
        let observed = check.observation.clone();
        let (row, selected) =
            self.assess_selection(&v, &dir, model.clone(), check, Some(u64::from(context)))?;
        let inputs = row.inputs.ok_or(Fault::Unsupported)?;
        if inputs.context != context {
            return Err(Fault::Changed);
        }
        let reviewed = ReviewedDiagnostic::review(
            selected.ok_or(Fault::Unsupported)?,
            &self.home,
            version,
            key,
        )
        .map_err(|_| Fault::Restricted)?;
        let runtime = reviewed.candidate().clone();
        if runtime.qualification != rlq_engine::release::Qualification::Matched
            || !runtime.pinned
            || !runtime.cache_verified
            || runtime.version != version
            || runtime.launch_authorized
            || runtime.loader_verified
            || !runtime.local_space_sufficient
        {
            return Err(Fault::Restricted);
        }
        let consent = self.diagnostic_consent(&v, &local, &model, observed, inputs, runtime)?;
        if consent.policy != policy || consent.baseline != baseline {
            return Err(Fault::Changed);
        }
        dir.verify()?;
        generation.verify().map_err(|_| Fault::Changed)?;
        Ok(DiagnosticReview {
            cx: self,
            consent,
            reviewed,
            verification_key: key.into(),
            signer: v.public_key.clone(),
        })
    }
}

fn check_isolation(expected: &str, evidence: &Evidence) -> Result<()> {
    let method = if cfg!(target_os = "macos") {
        ("mac_sandbox", Method::MacSandbox)
    } else {
        ("namespace", Method::Namespace)
    };
    if !evidence.application_offline
        || evidence.protection() != IsolationProtection::Enforced
        || expected != method.0
        || evidence.method != method.1
    {
        return Err(Fault::Restricted);
    }
    Ok(())
}

impl DiagnosticReview {
    pub fn plan(&self) -> &DiagnosticPlan {
        &self.consent.plan
    }

    /// Called only inside a dedicated watcher after the trusted caller has
    /// obtained separate consent for executing and saving the measurement.
    fn execute(
        self,
        displayed: &str,
        record: bool,
        watcher: Watcher,
    ) -> Result<(DiagnosticReceipt, Evidence)> {
        let Self {
            cx,
            consent,
            reviewed,
            ..
        } = self;
        let confirm = || consent.confirm(displayed, record, Timestamp::now().as_second());
        confirm()?;

        consent.verify(&cx)?;
        reviewed.verify().map_err(|_| Fault::Changed)?;
        confirm()?;
        watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
        let mut session = DiagnosticSession::create()?;
        let attempt = (|| {
            let bound = reviewed.bind(session.path()).map_err(|_| Fault::Changed)?;
            session.verify()?;
            consent.verify(&cx)?;
            confirm()?;
            bound.run(watcher).map_err(|_| Fault::Restricted)
        })();
        session.remove()?;
        let pending = attempt?;
        let plan = &consent.plan;
        let evidence = pending.isolation().clone();
        check_isolation(&plan.isolation, &evidence)?;
        let local = cx.local(false)?.ok_or(Fault::Changed)?;
        let v = cx.open()?;
        let memory = rlq_fit::Hardware::detect()
            .map_err(|_| Fault::Unsupported)?
            .total_bytes;
        let require = |current: Result<String>, expected: &str| {
            if current.as_deref() == Ok(expected) {
                Ok(())
            } else {
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
        };
        let result = pending
            .save_guarded(
                &v,
                &cx.vault,
                &local,
                memory,
                || require(policy(&cx, &v, &local, &plan.model_id), &consent.policy),
                || require(baseline(&v, &local, &plan.model_id), &consent.baseline),
            )
            .map_err(|_| Fault::Changed)?;
        Ok((
            DiagnosticReceipt {
                plan_id: plan.plan_id.clone(),
                plan_hash: plan.plan_hash.clone(),
                vault_id: plan.vault_id.clone(),
                model_id: plan.model_id.clone(),
                visible_tokens: result.visible_tokens(),
                measured_millitokens_per_second: result.millitokens_per_second(),
                chat_passed: result.passed(),
            },
            evidence,
        ))
    }
}

#[test]
fn diagnostic_requires_a_human_offline_selection() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?
        .join(Uuid::now_v7().to_string());
    let cx = |offline| Context::new(root.join("home"), root.join("vault"), offline);
    let attempt = |context: Context| context.review_diagnostic("bad", "bad", 0, "latest", "bad");
    assert!(matches!(attempt(cx(false)?), Err(Fault::Restricted)));
    for caller in ["agent", "mcp", "script", ""] {
        let mut c = cx(true)?;
        c.caller = caller.into();
        assert!(matches!(attempt(c), Err(Fault::Restricted)));
    }
    assert!(matches!(attempt(cx(true)?), Err(Fault::Invalid)));
    assert!(!root.exists());
    Ok(())
}

#[cfg(all(
    test,
    any(
        target_arch = "aarch64",
        all(target_os = "linux", target_arch = "x86_64")
    )
))]
#[test]
#[ignore = "requires fixture CLI, disposable signed runtime and private loopback TLS"]
fn diagnostic_consent_binding() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{fs, process::Command};
    let base = std::env::temp_dir().canonicalize()?;
    let root = base.join(Uuid::now_v7().to_string());
    fs::create_dir(&root)?;
    let output = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([
            "-B",
            "-c",
            r#"
import sys
from pathlib import Path
sys.path.insert(0,"tests")
from provider_review import trial
print(trial(Path(sys.argv[1]),generation=True)[0])
"#,
        ])
        .arg(&root)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout)?;
    let key = text.trim();
    let exercise = || -> Result<()> {
        let home = root.join("state");
        let path = root.join("vault");
        let cli = || Context::new(home.clone(), path.clone(), true);
        let gallery = || Context::desktop(home.clone(), path.clone());
        let cx = cli()?;
        let (v, dir, model) = cx.resolve("sample")?;
        let local = cx.local(false)?.ok_or(Fault::Missing)?;
        let before = policy(&cx, &v, &local, &model.id)?;
        let state = baseline(&v, &local, &model.id)?;
        let generation = v.generation(&path)?;
        let version = "v1.10.0";
        for c in [cli()?, gallery()?] {
            let review = c.review_diagnostic(&v.id.to_string(), &model.id, 512, version, key);
            assert!(matches!(review, Err(Fault::Restricted)));
        }
        // Inspect the same presentation data without creating any executable authority.
        let prepare = || -> Result<Consent> {
            let scan = disk::inspect(&v, &local, &dir)?;
            let observed = scan.observation.clone();
            let row = cx.review_stored_run(&model.id, Some(512), key, Some(version))?;
            cx.diagnostic_consent(
                &v,
                &local,
                &model,
                observed,
                row.inputs.ok_or(Fault::Missing)?,
                row.runtime.ok_or(Fault::Missing)?,
            )
        };
        serving::tests::signed_scope(&cx, &model, key, &prepare()?)?;
        let mut consent = prepare()?;
        handoff::exercise(&local, &consent, prepare()?)?;
        let expected = if cfg!(target_os = "linux") {
            "namespace"
        } else {
            "mac_sandbox"
        };
        assert_eq!(consent.plan.isolation, expected);
        let hash = consent.plan.plan_hash.clone();
        let time = consent.plan.created_at;
        let presentation = serde_json::to_string(&consent.plan).map_err(|_| Fault::Invalid)?;
        assert!(
            !presentation.contains(key)
                && !presentation.contains(root.to_str().ok_or(Fault::Invalid)?)
        );
        consent.confirm(&hash, true, time)?;
        assert_eq!(consent.confirm(&hash, false, time), Err(Fault::Cancelled));
        assert_eq!(consent.confirm(&hash, true, time - 1), Err(Fault::Expired));
        assert_eq!(
            consent.confirm(&hash, true, time + LIFETIME),
            Err(Fault::Expired)
        );
        assert_eq!(prepare()?.confirm(&hash, true, time), Err(Fault::Changed));
        assert_eq!(consent.verify(&gallery()?), Err(Fault::Changed));
        consent.plan.inputs.context += 1;
        assert_eq!(consent.confirm(&hash, true, time), Err(Fault::Changed));
        consent.plan.inputs.context -= 1;
        consent.plan.runtime.server_sha256 = "f".repeat(64);
        assert_eq!(consent.confirm(&hash, true, time), Err(Fault::Changed));
        generation.verify()?;
        assert_eq!(policy(&cx, &v, &local, &model.id)?, before);
        assert_eq!(baseline(&v, &local, &model.id)?, state);
        let consent = prepare()?;
        let host = home.join("host.id");
        fs::rename(&host, root.join("old-host")).map_err(|_| Fault::Storage)?;
        local.put_new(
            "host.id",
            &fs::read(root.join("old-host")).map_err(|_| Fault::Storage)?,
        )?;
        assert_eq!(consent.verify(&cx), Err(Fault::Changed));
        Ok(())
    };
    let result = exercise();
    fs::remove_dir_all(root)?;
    result.map_err(|e| format!("diagnostic fixture {e:?}").into())
}

#[test]
fn diagnostic_volume_reserve_includes_the_private_workspace() {
    let on_one = [
        (1, 5, RESERVE + 10),
        (1, 4, RESERVE + 10),
        (1, 2, RESERVE + 10),
    ];
    assert_eq!(
        combined_space(on_one),
        Err(Fault::SpaceShortfall {
            needed_bytes: RESERVE + 11,
            free_bytes: RESERVE + 10
        })
    );
    assert!(
        combined_space([
            (1, 5, RESERVE + 9),
            (1, 4, RESERVE + 9),
            (2, 2, RESERVE + 2)
        ])
        .is_ok()
    );
    assert_eq!(
        combined_space([(1, u64::MAX, u64::MAX); 3]),
        Err(Fault::Invalid)
    );
}
