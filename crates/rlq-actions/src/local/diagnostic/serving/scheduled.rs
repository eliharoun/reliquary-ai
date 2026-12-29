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
        let estimate = fit
            .estimates
            .iter()
            .find(|f| f.variant.as_deref() == Some(entry))
            .and_then(|f| f.estimate.as_ref())
            .ok_or(Fault::Unsupported)?;
        let capacity = estimate
            .usable_system_bytes
            .max(estimate.usable_graphics_bytes);
        let bytes = estimate.minimum_bytes;
        if bytes == 0
            || estimate.qualified
            || bytes > capacity
            || estimate.context != u64::from(selected.request.context)
        {
            return Err(Fault::Restricted);
        }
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
    owner.ensure_owner().map_err(|_| Fault::Cancelled)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Fault::Restricted)?;
    runtime.block_on(async {
        let mut router = Coordinator::bind(port, client, sources.clone(), capacity, 16, None)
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
