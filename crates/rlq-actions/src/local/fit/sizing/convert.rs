//! A sizing review grants no write authority. Conversion has its own
//! short-lived owner, signed challenge and independent worker inspection.
use super::*;

pub struct ConversionReview {
    plan: QuantizePlan,
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    ready: Option<native::Ready>,
}

impl ConversionReview {
    pub fn plan(&self) -> &QuantizePlan {
        &self.plan
    }
    /// The CLI must have presented the complete plan and read a new typed
    /// confirmation. A desktop renderer cannot invoke the CLI approval.
    pub fn approve(
        self,
        displayed: &str,
        live: &(dyn Fn() -> bool + Sync),
    ) -> Result<ConversionReceipt> {
        if self.plan.status != "ready" || displayed.is_empty() || displayed != self.plan.hash {
            return Err(Fault::Restricted);
        }
        if !live() {
            return Err(Fault::Cancelled);
        }
        #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
        {
            let ready = self.ready.ok_or(Fault::Restricted)?;
            if ready.live.cx.caller != "cli" {
                return Err(Fault::Restricted);
            }
            ready.dispatch(&self.plan, live)
        }
        #[cfg(not(all(feature = "https", target_os = "macos", target_arch = "aarch64")))]
        Err(Fault::Unsupported)
    }
}

impl Context {
    pub fn review_conversion(self, request: SizingSelection<'_>) -> Result<ConversionReview> {
        self.quantization_review(request, None)
    }

    fn quantization_review(
        self,
        request: SizingSelection<'_>,
        // Restore the review ID, issue time and approved ceiling in the worker.
        original: Option<(&str, i64, u64)>,
    ) -> Result<ConversionReview> {
        let (sizing, observed, profile, binding) = self.sizing_evidence(&request)?;
        let input = observed
            .check
            .sizing_input(&observed.v, &observed.local, &observed.dir)?;
        let status = sizing.status.clone();
        let plan = QuantizePlan {
            sizing,
            status,
            hash: String::new(),
            original_bytes: input.size,
            requantize: input.requantize,
            build: None,
            temporary_bytes: None,
            vault_bytes: None,
            shared_volume: None,
        };
        observed.verify(&self)?;
        profile.verify(&self, &binding)?;
        #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
        if plan.status == "ready" {
            let live = Live {
                cx: self,
                observed,
                profile,
                binding,
                key: request.kit.key.to_owned(),
                folder: request.folder.to_owned(),
                on: request.on.map(str::to_owned),
            };
            return native::Ready::review(live, plan, original);
        }
        if original.is_some() || plan.status == "ready" {
            return Err(Fault::Restricted);
        }
        Ok(ConversionReview {
            plan,
            #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
            ready: None,
        })
    }
}

#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
mod native;
#[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
pub use native::quantize_worker;
