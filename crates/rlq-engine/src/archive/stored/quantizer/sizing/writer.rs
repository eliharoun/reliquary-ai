//! A bounded writer can run only in a dedicated worker. The staged result
//! stays private until a separate fit, quality and publication decision.
use super::*;
use crate::supervision::Watcher;
use rlq_vault::{disk::CalibratedOutput, records::Pin};

pub struct QuantizedCandidate {
    output: CalibratedOutput,
    parent: Pin,
    build: String,
    executable: String,
    target: u64,
}

impl QuantizedCandidate {
    pub fn output(&self) -> &CalibratedOutput {
        &self.output
    }
    pub fn parent(&self) -> &Pin {
        &self.parent
    }
    pub fn build(&self) -> &str {
        &self.build
    }
    pub fn executable_sha256(&self) -> &str {
        &self.executable
    }
    pub fn target_bytes(&self) -> u64 {
        self.target
    }
    pub fn remove(self) -> Result<(), Failure> {
        Ok(self.output.remove()?)
    }
}

fn consistent(dry: &SizingEstimate, written: &SizingEstimate, payload: u64, bytes: u64) -> bool {
    dry.target_bytes == written.target_bytes
        && dry.minimum_tensor_bytes == written.minimum_tensor_bytes
        && dry.maximum_tensor_bytes == written.maximum_tensor_bytes
        && dry.minimum_tensor_bytes > 0
        && dry.maximum_tensor_bytes <= dry.target_bytes
        && (dry.minimum_tensor_bytes..=dry.maximum_tensor_bytes).contains(&payload)
        && payload < bytes
        && bytes <= dry.target_bytes
}

impl QuantizerPlan<'_> {
    pub fn writer_available(&self) -> bool {
        self.writer_available_for(self.manifest_sha256())
    }
    pub(in crate::archive::stored::quantizer) fn writer_available_for(
        &self,
        manifest: &str,
    ) -> bool {
        let id = &self.selection.identity;
        id.commit == SOURCE
            && manifest == id.manifest
            && approval::permits_write(
                &self.approval,
                approval::compare(id, approval::approved()),
                approval::compare(id, approval::writers()),
            )
    }

    /// Consume only after independent user approval for conversion. The
    /// caller supplies the reviewed profile directory, never a destination.
    /// This irreversibly limits the dedicated watcher process and its child.
    pub fn convert_target(
        self,
        pair: &SizingPair<'_, '_>,
        home: &Path,
        manifest: &str,
        target: u64,
        watcher: &Watcher,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<QuantizedCandidate, Failure> {
        if !self.writer_available_for(manifest) {
            return Err(Authentication);
        }
        let parent = pair.parent;
        parent.target(target)?;
        if parent.local.identity() != self.home.identity()
            || Directory::absolute(home)?.identity() != self.home.identity()
        {
            return Err(Payload);
        }
        let mut stopped = false;
        let mut stop = || {
            stopped |= watcher.check_writer().is_err() || cancelled();
            stopped
        };
        if stop() {
            return Err(Payload);
        }
        pair.verify()?;
        self.current()?;
        // Never trust a caller-supplied estimate. Each launch consumes its
        // own executable lease and destroys the corresponding session tree.
        let review =
            QuantizerPlan::review(self.root, self.home, self.version, self.signer, self.target)?;
        if review.selection != self.selection || review.approval != self.approval {
            return Err(Authentication);
        }
        let dry = review
            .stage(home, &mut stop)?
            .estimate_target(pair, manifest, target, &mut stop)?;
        self.current()?;
        pair.verify()?;
        let mut session = self.stage(home, &mut stop)?;
        let private = pair.stage_private(home, &mut stop)?;
        let mut output = QuantizerOutput::new(parent.local, home, target)?;
        let run = (|| {
            watcher.restrict_writer(target).map_err(|_| Payload)?;
            session.run_private(&private, target, Some(&output), &mut stop)
        })();
        let verified = private.verify();
        let removed = private.remove();
        let verified_tool = session.verify_while(&mut stop);
        let build = session.plan.build().to_owned();
        let executable = session.plan.selection.identity.program.clone();
        let retired = session.remove();
        let written = match retired
            .and(removed)
            .and(verified)
            .and(verified_tool)
            .and(run)
        {
            Ok(bounds) => bounds,
            Err(error) => {
                output.remove()?;
                return Err(error);
            }
        };
        let output = pair.inspect_calibrated_output(output, &mut stop)?;
        if stop() || !consistent(&dry, &written, output.tensor_bytes(), output.bytes()) {
            output.remove()?;
            return Err(Payload);
        }
        Ok(QuantizedCandidate {
            output,
            parent: parent.check.pin.clone(),
            build,
            executable,
            target,
        })
    }
}

#[test]
fn require_measured_payload_and_file_within_approved_target() {
    fn bounds() -> SizingEstimate {
        SizingEstimate {
            target_bytes: 1000,
            minimum_tensor_bytes: 500,
            maximum_tensor_bytes: 600,
        }
    }
    for (payload, bytes, valid) in [
        (500, 700, true),
        (600, 1000, true),
        (499, 700, false),
        (601, 800, false),
        (550, 1001, false),
        (550, 550, false),
    ] {
        assert_eq!(consistent(&bounds(), &bounds(), payload, bytes), valid);
    }
    for changed in [
        SizingEstimate {
            target_bytes: 1001,
            ..bounds()
        },
        SizingEstimate {
            minimum_tensor_bytes: 501,
            ..bounds()
        },
        SizingEstimate {
            maximum_tensor_bytes: 599,
            ..bounds()
        },
    ] {
        assert!(!consistent(&bounds(), &changed, 550, 800));
    }
}
