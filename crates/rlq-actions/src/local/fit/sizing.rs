//! A sizing review belongs to one live CLI or offline desktop invocation.
use super::*;
use rlq_engine::release::Qualification;
use std::time::{Duration, Instant};

pub(super) struct Observation {
    pub(super) v: Vault,
    pub(super) dir: Directory,
    pub(super) local: Directory,
    pub(super) check: Check,
    pub(super) generation: rlq_vault::layout::Generation,
    pub(super) matrix: Option<disk::SizingMatrix>,
    pub(super) location: String,
}

impl Observation {
    fn verify(&self, cx: &Context) -> Result<()> {
        self.generation
            .verify_vault(&self.v, &cx.vault)
            .map_err(|_| Fault::Changed)?;
        if Directory::absolute(&cx.home)?.identity() != self.local.identity()
            || Directory::absolute(&cx.vault.join("models").join(&self.location))?.identity()
                != self.dir.identity()
        {
            return Err(Fault::Changed);
        }
        self.check
            .verify_snapshot(&self.v, &self.local, &self.dir)
            .map_err(|_| Fault::Changed)?;
        self.matrix
            .as_ref()
            .ok_or(Fault::Changed)?
            .verify()
            .map_err(|_| Fault::Changed)
    }
}

type Run = Box<dyn FnOnce(&SizingPlan, &mut dyn FnMut() -> bool) -> Result<SizingReceipt>>;
pub struct SizingReview {
    plan: SizingPlan,
    start: Instant,
    created: i64,
    run: Option<Run>,
}

fn expired(created: i64, started: Instant, seconds: u64) -> bool {
    let elapsed = Timestamp::now().as_second().checked_sub(created);
    started.elapsed() >= Duration::from_secs(seconds)
        || !elapsed.is_some_and(|n| n >= 0 && (n as u64) < seconds)
}

impl SizingReview {
    pub fn plan(&self) -> &SizingPlan {
        &self.plan
    }
    pub fn approve(
        self,
        confirmation: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SizingReceipt> {
        if confirmation != self.plan.id || self.plan.status != "ready" {
            return Err(Fault::Restricted);
        }
        let run = self.run.ok_or(Fault::Restricted)?;
        if expired(self.created, self.start, 300) {
            return Err(Fault::Expired);
        }
        let start = Instant::now();
        let created = Timestamp::now().as_second();
        let mut stopped = false;
        let mut guard = || {
            stopped |= cancelled() || expired(created, start, 1800);
            stopped
        };
        if guard() {
            return Err(Fault::Cancelled);
        }
        let result = run(&self.plan, &mut guard);
        if guard() {
            return Err(Fault::Cancelled);
        }
        result
    }
}

fn temporary(peak: Option<u64>, matrix: u64, unit: u64) -> Result<Option<u64>> {
    if unit == 0 || matrix == 0 {
        return Err(Fault::Invalid);
    }
    peak.map(|n| {
        matrix
            .checked_next_multiple_of(unit)
            .and_then(|m| m.checked_add(unit))
            .and_then(|m| n.checked_add(m))
            .ok_or(Fault::Invalid)
    })
    .transpose()
}

fn status(
    tool: &QuantizerProof,
    budget: &ShrinkBudget,
    temporary: Option<u64>,
    free: u64,
) -> &'static str {
    match tool.qualification {
        Qualification::Unqualified => "unqualified",
        Qualification::Mismatch => "mismatch",
        Qualification::Matched
            if !cfg!(all(
                feature = "https",
                target_os = "macos",
                target_arch = "aarch64"
            )) || tool.target != "macos-arm64-metal"
                || !tool.imports_matched
                || tool.companion_sha256.is_some()
                || tool.build.is_none()
                || temporary.is_none()
                || tool.cache_verified.is_none() =>
        {
            "unsupported"
        }
        _ if tool.cache_verified != Some(true) => "cache_missing",
        _ if budget
            .minimum_layout_bytes
            .is_none_or(|n| n > budget.weight_ceiling_bytes)
            || budget.weight_ceiling_bytes > 1 << 53 =>
        {
            "no_budget"
        }
        _ if temporary
            .and_then(|n| n.checked_add(2 << 30))
            .is_none_or(|n| n > free) =>
        {
            "no_space"
        }
        _ => "ready",
    }
}

mod convert;
pub use convert::ConversionReview;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use convert::quantize_worker;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
mod seal;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
mod space;

impl Context {
    fn sizing_evidence(
        &self,
        request: &SizingSelection<'_>,
    ) -> Result<(SizingPlan, Observation, Profile, String)> {
        if !self.offline || self.kit.is_some() || !(self.caller == "cli" || self.offline_desktop())
        {
            return Err(Fault::Restricted);
        }
        if (self.offline_desktop() && records::id(request.model).is_err())
            || !rlq_engine::release::STANDARD
                .iter()
                .chain(rlq_engine::release::EXTRA)
                .any(|(id, _)| *id == request.kit.target)
            || request.kit.target.ends_with("-cudart")
        {
            return Err(Fault::Invalid);
        }
        validate_identity_digest(request.manifest)?;
        Self::validate_runtime_key(request.kit.key, Some(request.kit.release))?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let selection = matrix::Selection::new(
            request.folder,
            Some((request.model_sha256, request.imatrix_sha256)),
        )?;
        let (report, observed) = self.inspect_inputs(
            request.model,
            Self::shrink_host(request.on)?,
            request.context,
            None,
            None,
            Some(selection),
        )?;
        if self.offline_desktop() && report.model_id != request.model {
            return Err(Fault::Changed);
        }
        let matrix = report.importance_matrix.ok_or(Fault::Unsupported)?;
        let budget = report.target.ok_or(Fault::Unsupported)?;
        let proof = conversion::quantizer_proof(
            &observed.v.root,
            &observed.local,
            KitSelection {
                release: request.kit.release,
                target: request.kit.target,
                key: request.kit.key,
            },
        )?;
        if !matrix.hashes_matched || proof.manifest_sha256 != request.manifest {
            return Err(Fault::Changed);
        }
        let (unit, free) = observed.local.available()?;
        let temporary_bytes = temporary(proof.session_peak_bytes, matrix.private_bytes, unit)?;
        let state = status(&proof, &budget, temporary_bytes, free);
        let plan = SizingPlan {
            id: Uuid::now_v7().to_string(),
            drive: observed.v.id.to_string(),
            model: report.model_id,
            content_id: report.parent_content_id,
            release: proof.release,
            target: proof.target,
            signer_sha256: proof.signer_sha256,
            manifest_sha256: proof.manifest_sha256,
            executable_sha256: proof.executable_sha256,
            model_sha256: matrix.model_sha256,
            imatrix_sha256: matrix.sha256,
            private_sha256: matrix.private_sha256,
            private_bytes: matrix.private_bytes,
            context: budget.context,
            target_bytes: budget.weight_ceiling_bytes,
            temporary_bytes,
            status: state.into(),
        };
        observed.verify(self)?;
        profile.verify(self, &binding)?;
        Ok((plan, observed, profile, binding))
    }

    pub fn review_sizing(self, request: SizingSelection<'_>) -> Result<SizingReview> {
        let (plan, observed, profile, binding) = self.sizing_evidence(&request)?;
        #[cfg(not(target_os = "macos"))]
        let _ = (observed, profile, binding);
        #[cfg(target_os = "macos")]
        let run = if plan.status == "ready" {
            let live = Live {
                cx: self,
                observed,
                profile,
                binding,
                key: request.kit.key.to_owned(),
                folder: request.folder.to_owned(),
                on: request.on.map(str::to_owned),
            };
            Some(live.prepare(&plan)?)
        } else {
            None
        };
        #[cfg(not(target_os = "macos"))]
        let run = None;
        Ok(SizingReview {
            plan,
            run,
            start: Instant::now(),
            created: Timestamp::now().as_second(),
        })
    }
}

#[cfg(target_os = "macos")]
struct Live {
    cx: Context,
    observed: Observation,
    profile: Profile,
    binding: String,
    key: String,
    folder: PathBuf,
    on: Option<String>,
}

#[cfg(target_os = "macos")]
impl Live {
    fn verify(&self) -> Result<()> {
        self.profile.verify(&self.cx, &self.binding)?;
        outside_remembered(&self.cx.raw_catalogue()?, &self.folder)?;
        self.observed.verify(&self.cx)
    }
    fn prepare(self, plan: &SizingPlan) -> Result<Run> {
        use rlq_engine::archive::stored::{QuantizerPlan, SizingParent};
        let version = self
            .observed
            .generation
            .runtime_versions()?
            .child(&plan.release)?;
        let tool = QuantizerPlan::review(
            &version,
            &self.observed.local,
            &plan.release,
            &self.key,
            &plan.target,
        )
        .map_err(engine_cache::fault)?;
        if tool.manifest_sha256() != plan.manifest_sha256 {
            return Err(Fault::Changed);
        }
        let bound = tool.sizing_binding().map_err(engine_cache::fault)?;
        self.verify()?;
        Ok(Box::new(move |p, cancel| {
            self.verify()?;
            if cancel() {
                return Err(Fault::Cancelled);
            }
            let fresh = self.cx.inspect_shrink(
                &p.model,
                Context::shrink_host(self.on.as_deref())?,
                Some(p.context),
                None,
                None,
                None,
            )?;
            let t = fresh.target.ok_or(Fault::Changed)?;
            if fresh.parent_content_id != p.content_id
                || fresh.model_id != p.model
                || t.context != p.context
                || t.minimum_layout_bytes.is_none_or(|n| n > p.target_bytes)
                || t.weight_ceiling_bytes < p.target_bytes
            {
                return Err(Fault::Changed);
            }
            let obs = &self.observed;
            let parent = SizingParent::review(
                &obs.v,
                &obs.local,
                &obs.dir,
                &obs.check,
                &self.cx.vault,
                &self.cx.vault.join("models").join(&obs.location),
            )
            .map_err(|_| Fault::Changed)?;
            let pair = parent
                .bind_matrix(&self.folder, &p.model_sha256, &p.imatrix_sha256)
                .map_err(|_| Fault::Changed)?;
            let root = obs.generation.runtime_versions()?.child(&p.release)?;
            if root.identity() != version.identity() {
                return Err(Fault::Changed);
            }
            let tool = QuantizerPlan::review(&root, &obs.local, &p.release, &self.key, &p.target)
                .map_err(|_| Fault::Changed)?;
            tool.confirm_binding(&bound).map_err(|_| Fault::Changed)?;
            let (unit, free) = obs.local.available()?;
            if temporary(Some(tool.peak_bytes()), p.private_bytes, unit)? != p.temporary_bytes
                || p.temporary_bytes
                    .and_then(|n| n.checked_add(2 << 30))
                    .is_none_or(|n| n > free)
            {
                return Err(Fault::Changed);
            }
            self.verify()?;
            let mut tick = None::<Instant>;
            let mut changed = false;
            let mut stop = || {
                if cancel() {
                    return true;
                }
                if tick.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                    changed |= self.profile.verify(&self.cx, &self.binding).is_err()
                        || obs.generation.verify().is_err()
                        || obs.matrix.as_ref().is_none_or(|m| m.verify_held().is_err());
                    tick = Some(Instant::now());
                }
                changed
            };
            let result = tool.stage(&self.cx.home, &mut stop).and_then(|session| {
                session.estimate_target(&pair, &p.manifest_sha256, p.target_bytes, &mut stop)
            });
            if changed {
                return Err(Fault::Changed);
            }
            self.verify()?;
            let estimate = result.map_err(engine_cache::fault)?;
            Ok(SizingReceipt {
                id: p.id.clone(),
                target_bytes: estimate.target_bytes,
                minimum_tensor_bytes: estimate.minimum_tensor_bytes,
                maximum_tensor_bytes: estimate.maximum_tensor_bytes,
            })
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn review() -> SizingReview {
        SizingReview {
            plan: SizingPlan {
                id: "ticket".into(),
                drive: String::new(),
                model: String::new(),
                content_id: String::new(),
                release: String::new(),
                target: String::new(),
                signer_sha256: String::new(),
                manifest_sha256: String::new(),
                executable_sha256: String::new(),
                model_sha256: String::new(),
                imatrix_sha256: String::new(),
                private_sha256: String::new(),
                private_bytes: 100,
                context: 512,
                target_bytes: 200,
                temporary_bytes: Some(8192),
                status: "ready".into(),
            },
            start: Instant::now(),
            created: Timestamp::now().as_second(),
            run: Some(Box::new(|p, stop| {
                let _ = stop();
                Ok(SizingReceipt {
                    id: p.id.clone(),
                    target_bytes: p.target_bytes,
                    minimum_tensor_bytes: 140,
                    maximum_tensor_bytes: 150,
                })
            })),
        }
    }

    #[test]
    fn approval_requires_exact_live_ready_ticket() {
        assert!(matches!(
            review().approve("ticket ", || false),
            Err(Fault::Restricted)
        ));
        let mut blocked = review();
        blocked.plan.status = "unqualified".into();
        assert!(matches!(
            blocked.approve("ticket", || false),
            Err(Fault::Restricted)
        ));
        for offset in [-300, 60] {
            let mut stale = review();
            stale.created += offset;
            assert!(matches!(
                stale.approve("ticket", || false),
                Err(Fault::Expired)
            ));
        }
        assert!(matches!(review().approve("ticket", || false), Ok(r) if r.id == "ticket"));
    }

    #[test]
    fn cancellation_is_sticky_even_if_the_operation_returns_success() {
        for at in 1..=3 {
            let mut calls = 0;
            assert!(matches!(
                review().approve("ticket", || {
                    calls += 1;
                    calls == at
                }),
                Err(Fault::Cancelled)
            ));
            if at == 1 {
                assert_eq!(calls, 1);
            }
        }
    }

    #[test]
    fn staging_rounds_and_refuses_overflow() {
        assert!(matches!(temporary(Some(512), 4097, 4096), Ok(Some(12800))));
        assert!(matches!(temporary(None, 1, 1), Ok(None)));
        assert!(temporary(Some(u64::MAX), 1, 1).is_err());
        assert!(temporary(Some(1), u64::MAX, 4096).is_err());
        assert!(temporary(Some(1), 1, 0).is_err());
    }

    #[test]
    fn trust_before_cache_budget_and_reserve() {
        let mut tool = QuantizerProof {
            qualification: Qualification::Unqualified,
            build: Some("fixture".into()),
            release: String::new(),
            target: "macos-arm64-metal".into(),
            signer_sha256: String::new(),
            manifest_sha256: String::new(),
            executable_sha256: String::new(),
            source_sha256: String::new(),
            imports_matched: true,
            startup_code_bytes: None,
            startup_library_count: None,
            session_peak_bytes: Some(100),
            cache_verified: Some(false),
            cache_peak_bytes: None,
            companion_sha256: None,
        };
        let mut budget = ShrinkBudget {
            hypothetical: true,
            context: 512,
            kv_bytes: 0,
            memory_ceiling_bytes: 100,
            weight_ceiling_bytes: 100,
            minimum_layout_bytes: None,
            retained_bytes: 0,
            repair_at_ceiling_bytes: 0,
            peak_with_reserve_bytes: 0,
        };
        assert_eq!(status(&tool, &budget, None, 0), "unqualified");
        tool.qualification = Qualification::Mismatch;
        assert_eq!(status(&tool, &budget, None, 0), "mismatch");
        tool.qualification = Qualification::Matched;
        assert_eq!(status(&tool, &budget, None, 0), "unsupported");
        if !cfg!(all(
            feature = "https",
            target_os = "macos",
            target_arch = "aarch64"
        )) {
            assert_eq!(status(&tool, &budget, Some(100), 0), "unsupported");
            return;
        }
        assert_eq!(status(&tool, &budget, Some(100), 0), "cache_missing");
        tool.cache_verified = Some(true);
        assert_eq!(status(&tool, &budget, Some(100), 0), "no_budget");
        budget.minimum_layout_bytes = Some(100);
        assert_eq!(status(&tool, &budget, Some(u64::MAX), u64::MAX), "no_space");
        assert_eq!(
            status(&tool, &budget, Some(100), (2 << 30) + 99),
            "no_space"
        );
        assert_eq!(status(&tool, &budget, Some(100), (2 << 30) + 100), "ready");
    }
}
