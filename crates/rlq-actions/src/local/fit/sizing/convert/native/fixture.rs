//! A test-only worker with a precomputed GGUF instead of an executable.
//! It never accepts an installed tool for launch. The shipping inventory
//! must explicitly classify the signed fixture as unqualified.
use super::*;
use rlq_vault::fsx::QuantizerOutput;
use std::io::{Read, Write};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Inputs {
    root: PathBuf,
    model: String,
    key: String,
    manifest: String,
    weights: String,
    matrix: String,
    output: String,
}

impl Inputs {
    fn review(
        &self,
        desktop: bool,
        original: Option<&Request>,
    ) -> Result<(Live, QuantizePlan, String, i64)> {
        let root = &self.root;
        if !root.ends_with("conversion-fixture")
            || !root.is_absolute()
            || root.canonicalize().map_err(|_| Fault::Invalid)? != *root
        {
            return Err(Fault::Invalid);
        }
        let home = root.join("local");
        let vault = root.join("vault");
        let cx = if desktop {
            Context::desktop(home, vault)?
        } else {
            Context::new(home, vault, true)?
        };
        let folder = root.join("matrix");
        let (mut sizing, observed, profile, binding) = cx.sizing_evidence(&SizingSelection {
            model: &self.model,
            folder: &folder,
            on: Some("4GB"),
            context: Some(512),
            kit: KitSelection {
                release: "v1.9.0",
                target: "macos-arm64-metal",
                key: &self.key,
            },
            manifest: &self.manifest,
            model_sha256: &self.weights,
            imatrix_sha256: &self.matrix,
        })?;
        assert_eq!(sizing.status, "unqualified");
        let input = observed
            .check
            .sizing_input(&observed.v, &observed.local, &observed.dir)?;
        assert!(sizing.target_bytes >= seal::MIN_TARGET);
        let live = Live {
            cx,
            observed,
            profile,
            binding,
            key: self.key.clone(),
            folder,
            on: Some("4GB".into()),
        };
        // This synthetic projection has neither Ready nor QuantizerBinding.
        // Only a structural candidate can reach the shared publication checks.
        sizing.status = "ready".into();
        let mut plan = QuantizePlan {
            sizing,
            status: "ready".into(),
            hash: String::new(),
            original_bytes: input.size,
            requantize: input.requantize,
            build: Some("b1234".into()),
            temporary_bytes: None,
            vault_bytes: None,
            shared_volume: None,
        };
        let scope = original.map(|q| (q.id.as_str(), q.created, q.target_bytes));
        let (signer, created, _) =
            review_scope(&live, &mut plan, scope, digest(&("inert-fixture", self))?)?
                .ok_or(Fault::Restricted)?;
        Ok((live, plan, signer, created))
    }

    fn stage(
        &self,
        live: &Live,
        plan: &SizingPlan,
        watcher: &Watcher,
    ) -> Result<disk::CalibratedOutput> {
        let obs = &live.observed;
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
            .bind_matrix(&live.folder, &self.weights, &self.matrix)
            .map_err(engine_cache::fault)?;
        let mut input = Directory::absolute(&self.root)?.read("expected.gguf")?;
        let output = QuantizerOutput::new(&obs.local, &live.cx.home, plan.target_bytes)?;
        // Simulate the producer's write only to the precreated disposable file.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(output.path())
            .map_err(|_| Fault::Invalid)?;
        if rlq_vault::fsx::Stamp::read(&file)? != output.empty_stamp()? {
            return Err(Fault::Changed);
        }
        let mut remaining = plan.target_bytes;
        let mut block = [0; 65536];
        loop {
            watcher.ensure_owner().map_err(|_| Fault::Cancelled)?;
            let n = input.read(&mut block).map_err(|_| Fault::Invalid)?;
            if n == 0 {
                break;
            }
            remaining = remaining.checked_sub(n as u64).ok_or(Fault::Invalid)?;
            file.write_all(block.get(..n).ok_or(Fault::Invalid)?)
                .map_err(|_| Fault::Invalid)?;
        }
        drop(file);
        let candidate = pair
            .inspect_calibrated_output(output, || watcher.ensure_owner().is_err())
            .map_err(engine_cache::fault)?;
        assert_eq!(candidate.sha256(), self.output);
        Ok(candidate)
    }
}

#[test]
#[ignore = "Private subprocess of the disposable publication trial"]
fn worker() -> Result<()> {
    handoff::fixture_marker()?;
    let result = handoff::conversion_worker(
        |(input, q, desktop): (Inputs, Request, bool), authenticate| {
            let (live, plan, signer, created) = input.review(desktop, Some(&q))?;
            let mut rebuilt = Request::from_plan(&live, &plan, created);
            rebuilt.parent = q.parent;
            if digest(&q)? != digest(&rebuilt)? {
                return Err(Fault::Changed);
            }
            let owner = authenticate(&live.cx, &signer, q.parent, &plan.hash)?;
            let p = &plan.sizing;
            let space = space::review(&live.observed, p)?;
            assert_eq!(plan.vault_bytes, Some(space.vault));
            assert_eq!(plan.temporary_bytes, Some(space.temporary));
            let candidate = input.stage(&live, p, &owner)?;
            let before = live.cx.catalogue()?;
            assert!(matches!(
                seal::publish_fixture(&live, p, &candidate, &|| Err(Fault::Cancelled)),
                Err(Fault::Cancelled)
            ));
            assert_eq!(digest(&before)?, digest(&live.cx.catalogue()?)?);
            let result = seal::publish_fixture(&live, p, &candidate, &|| {
                owner.ensure_owner().map_err(|_| Fault::Cancelled)
            });
            candidate.remove()?;
            result
        },
    );
    // libtest must not send any output beyond the framed receipt.
    std::process::exit(result.err().map_or(0, |e| i32::from(e.status().0)));
}

#[test]
#[ignore = "tests/conversion_worker.py creates the disposable vault and inert inputs"]
fn publish() -> Result<()> {
    let input: Inputs =
        serde_json::from_str(&std::env::var("RLQ_CONVERSION_FIXTURE").map_err(|_| Fault::Invalid)?)
            .map_err(|_| Fault::Invalid)?;
    let mut saved = None;
    for desktop in [false, true] {
        let (live, plan, signer, created) = input.review(desktop, None)?;
        let q = Request::from_plan(&live, &plan, created);
        let run = |request: Request, owner_hash: &str| -> Result<ConversionReceipt> {
            handoff::fixture_convert(
                &live.cx,
                &signer,
                &(&input, request, desktop),
                owner_hash,
                &|| true,
                || live.verify(),
            )
        };
        if !desktop {
            let mut changed = Request::from_plan(&live, &plan, created);
            changed.target_bytes -= 1;
            assert!(run(changed, &plan.hash).is_err());
            // The worker independently rebuilds a valid request, but receives
            // an owner proof bound to a different plan.
            let exact = Request::from_plan(&live, &plan, created);
            assert!(run(exact, &"0".repeat(64)).is_err());
            live.verify()?;
        }
        let receipt = run(q, &plan.hash)?;
        validate_receipt(&plan, &receipt)?;
        assert_eq!(receipt.sha256, input.output);
        assert_eq!(receipt.created, !desktop);
        let catalogue = live.cx.catalogue()?;
        let inverse = catalogue
            .inverse
            .get(&receipt.drive)
            .ok_or(Fault::Changed)?;
        assert!(matches!(inverse,Inverse::Added{model,..} if model==&receipt.model));
        assert!(
            catalogue
                .history
                .iter()
                .any(|(id, action, drive)| id == &receipt.id
                    && action == "shrink.convert"
                    && drive == &receipt.drive)
        );
        let current = (receipt.model, receipt.content_id, digest(inverse)?);
        if let Some(first) = saved.replace(current.clone()) {
            assert_eq!(first, current);
        }
    }
    Ok(())
}
