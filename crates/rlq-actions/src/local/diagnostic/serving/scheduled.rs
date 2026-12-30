//! The outer watcher owns the only TCP listener. Every loaded target has
//! its own authenticated process and never receives the listener credential.
use super::*;
use rlq_engine::{
    gateway::{Denied, http::scheduled::Target},
    supervision::coordinator::{Coordinator, Source},
};
use std::{io, os::unix::net::UnixStream, sync::Arc};
use tokio::time::{sleep, timeout};

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;
const DRAIN: Duration = Duration::from_secs(10);

struct ModelSource {
    selected: ServingReview,
    bytes: u64,
}

fn reservation(
    fit: &crate::FitReport,
    model: &str,
    entry: &str,
    inputs: &rlq_engine::inputs::InputSummary,
) -> Result<(u64, u64)> {
    let mut matching = fit
        .estimates
        .iter()
        .filter(|row| row.model_id == model && row.variant.as_deref() == Some(entry));
    let row = matching.next().ok_or(Fault::Unsupported)?;
    let estimate = row.estimate.as_ref().ok_or(Fault::Unsupported)?;
    let capacity = fit.hardware.live_system_budget().ok_or(Fault::Restricted)?;
    if matching.next().is_some()
        || fit.hypothetical
        || fit.supplied_device.is_some()
        || !matches!(row.chat_input, crate::ChatInput::Declared)
        || row.context_exceeded.is_some()
        || row.weight_files == 0
        || row.weight_files != inputs.weight_files
        || estimate.weights_bytes != inputs.weight_bytes
        || estimate.context != u64::from(inputs.context)
        || estimate.qualified
        || estimate.kv_bytes.is_none_or(|bytes| bytes == 0)
        || estimate.usable_system_bytes != capacity
        || estimate.minimum_bytes == 0
        || estimate.minimum_bytes > capacity
    {
        return Err(Fault::Restricted);
    }
    Ok((estimate.minimum_bytes, capacity))
}

impl ModelSource {
    fn prepare(selected: ServingReview) -> Result<(Arc<Self>, u64)> {
        let cx = &selected.cx;
        let model = &selected.scope.model;
        if selected.review.model() != model.name {
            return Err(Fault::Changed);
        }
        let (vault, dir, current) = cx.resolve(&model.id)?;
        if &current != model {
            return Err(Fault::Changed);
        }
        let (reference, _) = disk::metadata(&vault, &dir)?;
        let entry = reference
            .manifest()
            .data
            .pointer("/variant/entry")
            .and_then(Value::as_str)
            .and_then(|p| p.strip_prefix("files/"))
            .ok_or(Fault::Changed)?;
        let fit = cx.fit(Some(&model.id), None, Some(selected.request.context.into()))?;
        let (bytes, capacity) = reservation(&fit, &model.id, entry, &selected.inputs)?;
        dir.verify()?;
        selected.scope.verify(cx)?;
        Ok((Arc::new(Self { selected, bytes }), capacity))
    }

    fn verify(&self) -> Result<()> {
        let review = &self.selected;
        review
            .approval
            .confirm(&review.request.hash, true, Timestamp::now().as_second())?;
        review.scope.verify(&review.cx)?;
        review.review.verify().map_err(|_| Fault::Changed)
    }
}

impl Source for ModelSource {
    fn target(&self) -> Target {
        let s = &self.selected;
        Target {
            content: s.scope.model.name.clone(),
            runtime: s.review.candidate().manifest_sha256.clone(),
            context: s.request.context.into(),
            parallelism: 1,
            bytes: self.bytes,
            routes: vec![s.review.route().into()],
        }
    }
    fn binding(&self) -> &str {
        &self.selected.request.hash
    }
    fn run(
        &self,
        live: &dyn Fn() -> bool,
        ready: impl FnOnce(UnixStream) -> io::Result<()>,
    ) -> io::Result<()> {
        let s = &self.selected;
        let mut request = s.request.clone();
        request.parent = std::process::id();
        // A queued or evicted target can start long after router creation.
        // No child exists here. Dropping ready without calling it refuses
        // launch, and a clean join lets the coordinator confirm the stop.
        if !live()
            || crate::fit::host(None)
                .ok()
                .and_then(|host| host.live_system_budget())
                .is_none_or(|available| available < self.bytes)
        {
            return Ok(());
        }
        let (socket, mut worker) =
            handoff::relay::open(&s.cx, &s.signer, self.binding(), &request, live, || {
                self.verify()
            })
            .map_err(|_| DENY)?;
        let sent = ready(socket);
        while sent.is_ok() && live() && worker.live() {
            std::thread::sleep(Duration::from_millis(20));
        }
        worker.stop().map_err(|_| DENY)?;
        sent
    }
}

pub(super) fn execute(review: ServingReview, owner: Watcher) -> Result<()> {
    let hash = review.approval.hash.clone();
    run(vec![review], hash, None, owner)
}

pub(super) fn execute_pair(
    pair: ServingPair,
    fingerprints: pair::Fingerprints,
    owner: Watcher,
) -> Result<()> {
    let [a, b] = &pair.targets;
    let [first, second] = fingerprints;
    let grants = [
        (a.scope.model.name.clone(), first),
        (b.scope.model.name.clone(), second),
    ];
    run(pair.targets.into(), pair.hash, Some(grants), owner)
}

fn run(
    reviews: Vec<ServingReview>,
    hash: String,
    grants: Option<[(String, [u8; 32]); 2]>,
    owner: Watcher,
) -> Result<()> {
    let mut capacity = u64::MAX;
    let mut sources = Vec::new();
    for review in reviews {
        owner.ensure_owner().map_err(|_| Fault::Cancelled)?;
        let (source, available) = ModelSource::prepare(review)?;
        source.verify()?;
        capacity = capacity.min(available);
        sources.push(source);
    }
    let selected = &sources.first().ok_or(Fault::Invalid)?.selected;
    let client = Client::parse(&selected.request.client)?.protocol();
    let port = selected.scope.port;
    let idle = Duration::from_secs(u64::from(selected.scope.idle_minutes) * 60);
    owner.ensure_owner().map_err(|_| Fault::Cancelled)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Restricted)?;
    runtime.block_on(async {
        let mut router = Coordinator::bind(port, client, sources.clone(), capacity, 16, Some(idle))
            .await
            .map_err(|_| Fault::Restricted)?;
        if let Some(grants) = grants {
            router.limit_pair(grants).map_err(|_| Fault::Restricted)?;
        }
        let startup = async {
            router
                .warm(&selected.scope.model.name)
                .await
                .map_err(|_| Fault::Restricted)?;
            let vault = selected.cx.open()?;
            let file = router
                .issue_checked(
                    &selected.cx.home,
                    &selected.cx.vault,
                    vault,
                    |vault, dir| {
                        for source in &sources {
                            source.verify().map_err(|_| Denied::Forbidden)?;
                            source
                                .selected
                                .review
                                .verify_delivery(vault, &selected.cx.vault, dir)
                                .map_err(|_| Denied::Forbidden)?;
                        }
                        Ok(())
                    },
                )
                .map_err(|_| Fault::Restricted)?;
            let address = router.address();
            if !address.ip().is_loopback()
                || address.port() != port
                || file.parent() != Some(selected.cx.home.as_path())
            {
                return Err(Fault::Changed);
            }
            let ready = Ready {
                hash,
                port,
                file: file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or(Fault::Invalid)?
                    .to_owned(),
                fingerprint: records::digest_bytes(
                    router.private_key().ok_or(Fault::Changed)?.as_bytes(),
                ),
            };
            owner.ensure_owner().map_err(|_| Fault::Cancelled)?;
            handoff::serving_ready(&ready)
        };
        let result = while_owned(&owner, startup).await;
        if let Err(error) = result {
            router
                .shutdown(DRAIN)
                .await
                .map_err(|_| Fault::Restricted)?;
            return Err(error);
        }
        let cancel = async {
            while owner.ensure_owner().is_ok() {
                sleep(Duration::from_millis(25)).await;
            }
        };
        router
            .run_until(cancel, DRAIN)
            .await
            .map_err(|_| Fault::Restricted)?;
        if !owner.owner_closed().map_err(|_| Fault::Restricted)? {
            return Err(Fault::Cancelled);
        }
        Ok(())
    })
}

async fn while_owned(owner: &Watcher, future: impl Future<Output = Result<()>>) -> Result<()> {
    let mut future = std::pin::pin!(future);
    loop {
        owner.ensure_owner().map_err(|_| Fault::Cancelled)?;
        if let Ok(result) = timeout(Duration::from_millis(25), &mut future).await {
            return result;
        }
    }
}

#[cfg(test)]
#[test]
fn live_reservation_matches_approved_shards_context_and_current_host() -> Result<()> {
    let mut hardware = rlq_fit::Hardware::parse("16GB Mac").map_err(|_| Fault::Invalid)?;
    let required = (2 << 30) + 512;
    hardware.available_bytes = Some(required);
    let inputs = rlq_engine::inputs::InputSummary {
        context: 512,
        weight_files: 2,
        weight_bytes: 1 << 30,
        inputs_sha256: "11".repeat(32),
        template_sha256: "22".repeat(32),
    };
    let row = crate::FitRow {
        model_id: "selected".into(),
        name: "sample".into(),
        variant: Some("entry".into()),
        smaller_model: None,
        context_exceeded: None,
        weight_files: 2,
        auxiliary_files: 0,
        chat_input: crate::ChatInput::Declared,
        estimate: Some(rlq_fit::Estimate {
            context: 512,
            weights_bytes: 1 << 30,
            auxiliary_bytes: 0,
            kv_bytes: Some(512),
            minimum_bytes: required,
            usable_system_bytes: required,
            usable_graphics_bytes: required,
            qualified: false,
            rating: rlq_fit::Rating::Graphics,
            shortfall_bytes: 0,
            shorter_context: None,
        }),
    };
    let mut fit = crate::FitReport {
        supplied_device: None,
        hardware,
        estimates: vec![row.clone()],
        hypothetical: false,
        measured: false,
    };
    let check = |fit: &crate::FitReport| reservation(fit, "selected", "entry", &inputs);
    assert_eq!(check(&fit)?, (required, required));
    assert!(reservation(&fit, "wrong", "entry", &inputs).is_err());
    assert!(reservation(&fit, "selected", "wrong", &inputs).is_err());
    fit.hypothetical = true;
    assert!(check(&fit).is_err());
    fit.hypothetical = false;
    fit.estimates.push(row.clone());
    assert!(check(&fit).is_err());
    fit.estimates = vec![row.clone()];
    for edit in [
        (|r: &mut crate::FitRow| r.weight_files = 1) as fn(&mut crate::FitRow),
        |r| r.chat_input = crate::ChatInput::ArchiveOnly,
        |r| r.estimate = None,
    ] {
        let mut changed = row.clone();
        edit(&mut changed);
        fit.estimates = vec![changed];
        assert!(check(&fit).is_err());
    }
    for edit in [
        (|e: &mut rlq_fit::Estimate| e.kv_bytes = None) as fn(&mut rlq_fit::Estimate),
        |e| e.kv_bytes = Some(0),
        |e| e.qualified = true,
        |e| e.weights_bytes -= 1,
        |e| e.context *= 2,
    ] {
        let mut changed = row.clone();
        edit(changed.estimate.as_mut().ok_or(Fault::Invalid)?);
        fit.estimates = vec![changed];
        assert!(check(&fit).is_err());
    }
    let mut short = row;
    short
        .estimate
        .as_mut()
        .ok_or(Fault::Invalid)?
        .usable_system_bytes = required - 1;
    fit.estimates = vec![short];
    fit.hardware.available_bytes = Some(required - 1);
    assert!(check(&fit).is_err());
    fit.hardware.available_bytes = None;
    assert!(check(&fit).is_err());
    Ok(())
}
