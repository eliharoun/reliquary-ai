use super::*;
use crate::local::diagnostic::{ask_conversion, handoff};
use rlq_engine::{
    archive::stored::{QuantizerBinding, QuantizerPlan, SizingParent},
    supervision::{GalleryOwner, Watcher},
};

const APPROVAL: u64 = 300;
const RUN: u64 = 1800;

impl ConversionReview {
    /// Only the pinned native sheet can authorize this held desktop review.
    pub fn approve_native(self) -> Result<Option<ConversionReceipt>> {
        let ready = self.ready.ok_or(Fault::Restricted)?;
        let plan = &self.plan;
        if !ready.live.cx.offline_desktop()
            || plan.status != "ready"
            || plan.sizing.status != "ready"
            || plan.sizing.target != "macos-arm64-metal"
        {
            return Err(Fault::Restricted);
        }
        validate_identity_digest(&plan.hash)?;
        let owner = GalleryOwner::capture().map_err(|_| Fault::Cancelled)?;
        let stopped = crate::transfer_cancellation();
        let live = || !stopped.load(std::sync::atomic::Ordering::Acquire) && owner.live();
        if !live() {
            return Err(Fault::Cancelled);
        }
        ready.confirm()?;
        if !ask_conversion(plan, ready.created, ready.live.on.as_deref(), &live, || {
            expired(ready.created, ready.started, APPROVAL)
        })? {
            return Ok(None);
        }
        if !live() {
            return Err(Fault::Cancelled);
        }
        ready.dispatch(plan, &live).map(Some)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parent: u32,
    home: PathBuf,
    vault: PathBuf,
    folder: PathBuf,
    on: Option<String>,
    model: String,
    context: u64,
    release: String,
    target: String,
    key: String,
    manifest: String,
    weights: String,
    matrix: String,
    id: String,
    created: i64,
    target_bytes: u64,
    hash: String,
}

pub(super) struct Ready {
    pub(super) live: Live,
    bound: QuantizerBinding,
    signer: String,
    started: Instant,
    created: i64,
}

fn hash_plan(plan: &QuantizePlan, created: i64, observations: &str) -> Result<String> {
    if !plan.hash.is_empty() || plan.status != "ready" || plan.sizing.status != "ready" {
        return Err(Fault::Restricted);
    }
    digest(&("quantize-and-seal-v1", created, plan, observations))
}

impl Request {
    fn from_plan(live: &Live, plan: &QuantizePlan, created: i64) -> Self {
        let p = &plan.sizing;
        let cx = &live.cx;
        Self {
            parent: std::process::id(),
            home: cx.home.clone(),
            vault: cx.vault.clone(),
            folder: live.folder.clone(),
            on: live.on.clone(),
            model: p.model.clone(),
            context: p.context,
            release: p.release.clone(),
            target: p.target.clone(),
            key: live.key.clone(),
            manifest: p.manifest_sha256.clone(),
            weights: p.model_sha256.clone(),
            matrix: p.imatrix_sha256.clone(),
            id: p.id.clone(),
            created,
            target_bytes: p.target_bytes,
            hash: plan.hash.clone(),
        }
    }
}

// Rebuild the exact space, identity and input observations independently
// in both processes. A scope alone cannot construct a tool binding.
fn review_scope(
    live: &Live,
    plan: &mut QuantizePlan,
    original: Option<(&str, i64, u64)>,
    tool_digest: String,
) -> Result<Option<(String, i64, Instant)>> {
    let p = &mut plan.sizing;
    let obs = &live.observed;
    let (target, space) = space::select(obs, p, original.map(|(_, _, target)| target))?;
    p.target_bytes = target;
    plan.temporary_bytes = Some(space.temporary);
    plan.vault_bytes = Some(space.vault);
    plan.shared_volume = Some(space.shared);
    if !space.sufficient || p.target_bytes < seal::MIN_TARGET {
        plan.status = if space.sufficient {
            "no_budget"
        } else {
            "no_space"
        }
        .into();
        return Ok(None);
    }
    obs.v.preflight_writer()?;
    let (reference, _) = disk::metadata(&obs.v, &obs.dir)?;
    if reference.pin() != &obs.check.pin {
        return Err(Fault::Changed);
    }
    let evidence = reference
        .manifest()
        .quantization_evidence()
        .map_err(|_| Fault::Damage)?;
    seal::file_limit(p.target_bytes, p.target_bytes, evidence.sizes())?;
    let signer = obs.local.identity_key(false)?.public_key();
    if signer != obs.v.public_key {
        return Err(Fault::UnknownIdentity);
    }
    obs.local.local_id(false)?;
    let observations = digest(&(
        &live.binding,
        &live.folder,
        &live.on,
        &live.cx.caller,
        &signer,
        obs.generation.handoff_digest()?,
        obs.dir.identity(),
        &obs.location,
        &obs.check.pin,
        &obs.check.observation,
        obs.matrix
            .as_ref()
            .ok_or(Fault::Changed)?
            .handoff_digest()?,
        tool_digest,
        obs.v.staging.identity(),
        obs.local.available()?.0,
        obs.v.staging.available()?.0,
    ))?;
    live.verify()?;
    let started = Instant::now();
    let mut created = Timestamp::now().as_second();
    if let Some((id, time, _)) = original {
        records::id(id).map_err(|_| Fault::Invalid)?;
        p.id = id.to_owned();
        created = time;
    }
    if expired(created, started, APPROVAL) {
        return Err(Fault::Expired);
    }
    plan.hash = hash_plan(plan, created, &observations)?;
    Ok(Some((signer, created, started)))
}

impl Ready {
    pub(super) fn review(
        live: Live,
        mut plan: QuantizePlan,
        original: Option<(&str, i64, u64)>,
    ) -> Result<ConversionReview> {
        let p = &mut plan.sizing;
        let obs = &live.observed;
        let root = obs.generation.runtime_versions()?.child(&p.release)?;
        let tool = QuantizerPlan::review(&root, &obs.local, &p.release, &live.key, &p.target)
            .map_err(engine_cache::fault)?;
        if tool.manifest_sha256() != p.manifest_sha256 {
            return Err(Fault::Changed);
        }
        plan.build = Some(tool.build().into());
        if !tool.writer_available() {
            plan.status = "writer_unqualified".into();
            return Ok(ConversionReview { plan, ready: None });
        }
        let tool_digest = tool.handoff_digest().map_err(engine_cache::fault)?;
        let bound = tool.sizing_binding().map_err(engine_cache::fault)?;
        let Some((signer, created, started)) =
            review_scope(&live, &mut plan, original, tool_digest)?
        else {
            return Ok(ConversionReview { plan, ready: None });
        };
        Ok(ConversionReview {
            plan,
            ready: Some(Self {
                live,
                bound,
                signer,
                created,
                started,
            }),
        })
    }

    fn confirm(&self) -> Result<()> {
        if expired(self.created, self.started, APPROVAL) {
            return Err(Fault::Expired);
        }
        self.live.verify()?;
        if self.live.observed.local.identity_key(false)?.public_key() != self.signer {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(super) fn dispatch(
        self,
        plan: &QuantizePlan,
        live: &(dyn Fn() -> bool + Sync),
    ) -> Result<ConversionReceipt> {
        self.confirm()?;
        let cx = &self.live.cx;
        let request = Request::from_plan(&self.live, plan, self.created);
        let receipt: ConversionReceipt =
            handoff::convert(cx, &self.signer, &request, &plan.hash, live, || {
                self.confirm()
            })?;
        validate_receipt(plan, &receipt)?;
        Ok(receipt)
    }

    fn execute(&self, plan: &QuantizePlan, watcher: &Watcher) -> Result<ConversionReceipt> {
        self.confirm()?;
        let started = Instant::now();
        let created = Timestamp::now().as_second();
        let stopped = std::cell::Cell::new(false);
        let active = || {
            if stopped.get() || expired(created, started, RUN) || watcher.ensure_owner().is_err() {
                stopped.set(true);
                return Err(Fault::Cancelled);
            }
            Ok(())
        };
        active()?;
        let live = &self.live;
        let obs = &live.observed;
        let p = &plan.sizing;
        let parent = SizingParent::review(
            &obs.v,
            &obs.local,
            &obs.dir,
            &obs.check,
            &live.cx.vault,
            &live.cx.vault.join("models").join(&obs.location),
        )
        .map_err(engine_cache::fault)?;
        let pair = parent
            .bind_matrix(&live.folder, &p.model_sha256, &p.imatrix_sha256)
            .map_err(engine_cache::fault)?;
        let root = obs.generation.runtime_versions()?.child(&p.release)?;
        let tool = QuantizerPlan::review(&root, &obs.local, &p.release, &live.key, &p.target)
            .map_err(engine_cache::fault)?;
        tool.confirm_binding(&self.bound)
            .map_err(|_| Fault::Changed)?;
        let space = space::review(obs, p)?;
        if !space.sufficient
            || Some(space.shared) != plan.shared_volume
            || Some(space.temporary) != plan.temporary_bytes
            || Some(space.vault) != plan.vault_bytes
        {
            return Err(Fault::Changed);
        }
        live.verify()?;
        active()?;
        let mut tick = None::<Instant>;
        let mut changed = false;
        let candidate = tool
            .convert_target(
                &pair,
                &live.cx.home,
                &p.manifest_sha256,
                p.target_bytes,
                watcher,
                || {
                    if active().is_err() {
                        return true;
                    }
                    if tick.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                        changed |= live.profile.verify(&live.cx, &live.binding).is_err()
                            || obs.generation.verify().is_err()
                            || obs.matrix.as_ref().is_none_or(|m| m.verify_held().is_err());
                        tick = Some(Instant::now());
                    }
                    changed
                },
            )
            .map_err(engine_cache::fault)?;
        let result = (|| {
            active()?;
            if changed {
                return Err(Fault::Changed);
            }
            live.verify()?;
            pair.verify().map_err(|_| Fault::Changed)?;
            seal::publish(
                live,
                p,
                plan.build.as_deref().ok_or(Fault::Changed)?,
                &candidate,
                &active,
            )
        })();
        candidate.remove().map_err(engine_cache::fault)?;
        active()?;
        result
    }
}

fn validate_receipt(plan: &QuantizePlan, r: &ConversionReceipt) -> Result<()> {
    let p = &plan.sizing;
    if r.id != p.id
        || r.drive != p.drive
        || r.parent != p.model
        || r.model == r.parent
        || records::id(&r.model).is_err()
        || r.content_id == p.content_id
        || r.sha256 == p.model_sha256
        || !(1..=p.target_bytes).contains(&r.bytes)
    {
        return Err(Fault::Changed);
    }
    validate_identity_digest(&r.content_id)?;
    validate_identity_digest(&r.sha256)
}

pub fn quantize_worker(desktop: bool) -> u8 {
    let run = handoff::conversion_worker(|q: Request, authenticate| {
        let cx = if desktop {
            Context::desktop(q.home, q.vault)?
        } else {
            Context::new(q.home, q.vault, true)?
        };
        records::id(&q.model).map_err(|_| Fault::Invalid)?;
        let review = cx.quantization_review(
            SizingSelection {
                model: &q.model,
                folder: &q.folder,
                on: q.on.as_deref(),
                context: Some(q.context),
                kit: KitSelection {
                    release: &q.release,
                    target: &q.target,
                    key: &q.key,
                },
                manifest: &q.manifest,
                model_sha256: &q.weights,
                imatrix_sha256: &q.matrix,
            },
            Some((&q.id, q.created, q.target_bytes)),
        )?;
        let ready = review.ready.ok_or(Fault::Restricted)?;
        if review.plan.hash != q.hash {
            return Err(Fault::Changed);
        }
        let watcher = authenticate(&ready.live.cx, &ready.signer, q.parent, &q.hash)?;
        ready.execute(&review.plan, &watcher)
    });
    match run {
        Ok(()) => 0,
        Err(e) => e.status().0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> QuantizePlan {
        let mut sizing = super::super::super::tests::review().plan;
        sizing.model = Uuid::now_v7().to_string();
        sizing.drive = Uuid::now_v7().to_string();
        sizing.content_id = "1".repeat(64);
        sizing.model_sha256 = "2".repeat(64);
        QuantizePlan {
            sizing,
            status: "ready".into(),
            hash: String::new(),
            original_bytes: 500,
            requantize: false,
            build: Some("b123".into()),
            temporary_bytes: Some(16384),
            vault_bytes: Some(3 << 30),
            shared_volume: Some(false),
        }
    }
    #[test]
    fn conversion_native_cannot_approve_a_copied_plan() -> Result<()> {
        let mut p = plan();
        p.hash = hash_plan(&p, 5, "held")?;
        let review = ConversionReview {
            plan: p,
            ready: None,
        };
        assert!(matches!(review.approve_native(), Err(Fault::Restricted)));
        Ok(())
    }
    #[test]
    fn approval_covers_presentation_and_live_observations() -> Result<()> {
        let mut p = plan();
        let proof = hash_plan(&p, 5, "held")?;
        assert_ne!(proof, hash_plan(&p, 6, "held")?);
        assert_ne!(proof, hash_plan(&p, 5, "replaced")?);
        p.sizing.target_bytes += 1;
        assert_ne!(proof, hash_plan(&p, 5, "held")?);
        p.sizing.target_bytes -= 1;
        p.shared_volume = Some(true);
        assert_ne!(proof, hash_plan(&p, 5, "held")?);
        p.shared_volume = Some(false);
        assert_eq!(proof, hash_plan(&p, 5, "held")?);
        p.status = "writer_unqualified".into();
        assert_eq!(hash_plan(&p, 5, "held"), Err(Fault::Restricted));
        p.hash = proof.clone();
        let review = ConversionReview {
            plan: p,
            ready: None,
        };
        assert!(matches!(
            review.approve(&proof, &|| panic!("blocked plan reached owner")),
            Err(Fault::Restricted)
        ));
        Ok(())
    }
    #[test]
    fn receipt_requires_new_identity_and_matching_approved_scope() -> Result<()> {
        let p = plan();
        let mut r = ConversionReceipt {
            id: p.sizing.id.clone(),
            drive: p.sizing.drive.clone(),
            parent: p.sizing.model.clone(),
            model: Uuid::now_v7().to_string(),
            content_id: "3".repeat(64),
            sha256: "4".repeat(64),
            bytes: 200,
            created: true,
        };
        validate_receipt(&p, &r)?;
        r.created = false;
        validate_receipt(&p, &r)?;
        r.bytes = 201;
        assert_eq!(validate_receipt(&p, &r), Err(Fault::Changed));
        r.bytes = 199;
        r.model = r.parent.clone();
        assert_eq!(validate_receipt(&p, &r), Err(Fault::Changed));
        r.model = Uuid::now_v7().to_string();
        r.parent = Uuid::now_v7().to_string();
        assert_eq!(validate_receipt(&p, &r), Err(Fault::Changed));
        Ok(())
    }
}

#[cfg(test)]
mod fixture;
