//! An inspection cannot authorize a launch. Review each exact model in its
//! own watcher and reconcile the results against a fresh, complete scan.
use super::*;
use rlq_engine::{
    isolation::{Evidence, Protection},
    release::{Candidate as Runtime, Qualification},
};

struct Measured {
    selection: String,
    passed: bool,
    isolation: Evidence,
}

fn selection(inputs: &rlq_engine::inputs::InputSummary, runtime: &Runtime) -> Result<String> {
    // A diagnostic always pins the exact version. A completed measurement
    // changes the generation history used by the next lookup.
    let mut exact = runtime.clone();
    exact.previous_generation = None;
    exact.generated_text = false;
    exact.pinned = true;
    digest(&(inputs, exact))
}

fn eligible(row: &RunCheck) -> Option<(&rlq_engine::inputs::InputSummary, &Runtime)> {
    let runtime = row.runtime.as_ref()?;
    (matches!(row.status, RunStatus::RuntimeChecksPending)
        && !row.execution
        && !row.history
        && runtime.qualification == Qualification::Matched
        && runtime.cache_verified
        && runtime.local_space_sufficient)
        .then_some((row.inputs.as_ref()?, runtime))
}

fn reconcile(mut report: Drill, mut measured: BTreeMap<String, Measured>) -> Result<Drill> {
    for row in &mut report.outcomes {
        let Some(hit) = measured.remove(&row.model_id) else {
            continue;
        };
        let (inputs, runtime) = eligible(row).ok_or(Fault::Changed)?;
        if selection(inputs, runtime)? != hit.selection {
            return Err(Fault::Changed);
        }
        if !hit.isolation.application_offline
            || hit.isolation.protection() != Protection::Enforced
            || (report.isolation_verified && report.isolation.method != hit.isolation.method)
        {
            return Err(Fault::Restricted);
        }
        report.isolation = hit.isolation;
        report.isolation_verified = true;
        report.protection = Protection::Enforced;
        row.execution = true;
        row.status = if hit.passed {
            report.capability_passes += 1;
            RunStatus::ChatPassed
        } else {
            RunStatus::ChatFailed
        };
    }
    if !measured.is_empty() {
        return Err(Fault::Changed);
    }
    Ok(report)
}

impl Context {
    pub fn drill_chat(
        &self,
        vault_id: &str,
        key: &str,
        pin: Option<&str>,
        mut confirm: impl FnMut(&DiagnosticPlan) -> Result<String>,
    ) -> Result<Drill> {
        if self.caller != "cli" {
            return Err(Fault::Restricted);
        }
        self.measure_drill(vault_id, key, pin, None, |review| {
            let displayed = confirm(review.plan())?;
            review.approve_measured(&displayed, true)
        })
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::local) fn drill_chat_native(
        &self,
        vault_id: &str,
        key: &str,
        pin: Option<&str>,
        scan: Drill,
    ) -> Result<Drill> {
        if self.caller != "desktop" {
            return Err(Fault::Restricted);
        }
        self.measure_drill(vault_id, key, pin, Some(scan), |review| {
            review.approve_native_measured()?.ok_or(Fault::Cancelled)
        })
    }

    fn measure_drill(
        &self,
        vault_id: &str,
        key: &str,
        pin: Option<&str>,
        inspected: Option<Drill>,
        mut execute: impl FnMut(DiagnosticReview) -> Result<(DiagnosticReceipt, Evidence)>,
    ) -> Result<Drill> {
        if !self.offline || self.kit.is_some() {
            return Err(Fault::Restricted);
        }
        Self::validate_runtime_key(key, pin)?;
        let vault = self.open()?;
        if vault.id.to_string() != vault_id {
            return Err(Fault::Changed);
        }
        let local = self.local(false)?.ok_or(Fault::UnknownIdentity)?;
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let catalogue = inspect_all::stamp(Some(&local), "drives.json")?;
        let models = drill_inventory(&vault, Some(&local))?;
        let check = || -> Result<()> {
            profile.verify(self, &binding)?;
            vault.root.verify()?;
            vault.unchanged()?;
            let catalog = self.raw_catalogue()?;
            let drive = catalog.drives.get(vault_id).ok_or(Fault::UnknownIdentity)?;
            if catalog.vault_trash.contains_key(vault_id)
                || drive.descriptor.as_deref() != Some(vault.descriptor_digest())
                || drive.key != vault.public_key
                || Path::new(&drive.path) != self.vault
                || inspect_all::stamp(Some(&local), "drives.json")? != catalogue
            {
                return Err(Fault::Changed);
            }
            Ok(())
        };
        check()?;
        let scan = match inspected {
            Some(scan) => scan,
            None => self.drill_with_runtime(key, pin)?,
        };
        let mut measured = BTreeMap::new();
        for row in &scan.outcomes {
            let Some((inputs, runtime)) = eligible(row) else {
                continue;
            };
            check()?;
            let context = if self.caller == "cli" {
                Self::new(self.home.clone(), self.vault.clone(), true)?
            } else {
                Self::desktop(self.home.clone(), self.vault.clone())?
            };
            let review = context.review_diagnostic(
                vault_id,
                &row.model_id,
                inputs.context,
                &runtime.version,
                key,
            )?;
            let plan = review.plan();
            let expected = selection(inputs, runtime)?;
            let same_model = models.iter().any(|entry| {
                matches!(entry, DrillEntry::Leaf(_, _, Ok((_, model)))
                    if model.id == row.model_id && model.content_id == plan.content_id && model.confirmed)
            });
            if !same_model || selection(&plan.inputs, &plan.runtime)? != expected {
                return Err(Fault::Changed);
            }
            let (receipt, isolation) = execute(review)?;
            measured.insert(
                row.model_id.clone(),
                Measured {
                    selection: expected,
                    passed: receipt.chat_passed,
                    isolation,
                },
            );
        }
        // Each approved diagnostic updates signed state. A new generation
        // must still select the same model inputs and verified runtime.
        let report = if measured.is_empty() {
            scan
        } else {
            self.drill_with_runtime(key, pin)?
        };
        check()?;
        if models != drill_inventory(&vault, Some(&local))? {
            return Err(Fault::Changed);
        }
        reconcile(report, measured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlq_engine::isolation::{Coverage::Blocked, Method};

    fn report() -> Drill {
        let mut rows = Vec::new();
        for id in ["a", "b", "c"] {
            let mut runtime = generation::tests::runtime();
            runtime.qualification = Qualification::Matched;
            rows.push(RunCheck {
                status: RunStatus::RuntimeChecksPending,
                inputs: Some(rlq_engine::inputs::InputSummary {
                    context: 512,
                    weight_files: 1,
                    weight_bytes: 1024,
                    inputs_sha256: id.repeat(64),
                    template_sha256: "e".repeat(64),
                }),
                runtime: Some(runtime),
                ..RunCheck::failed(id.into())
            });
        }
        Drill::offline_report(rows, Ok(vec![]), Ok(vec![]))
    }

    fn hit(row: &RunCheck, passed: bool) -> Result<Measured> {
        let (inputs, runtime) = eligible(row).ok_or(Fault::Invalid)?;
        Ok(Measured {
            selection: selection(inputs, runtime)?,
            passed,
            isolation: Evidence {
                application_offline: true,
                method: Method::MacSandbox,
                private_ipc: true,
                tcp4: Blocked,
                tcp6: Blocked,
                udp4: Blocked,
                udp6: Blocked,
                dns: Blocked,
                resolver_socket: Blocked,
                inherited: Blocked,
                unrelated_ipc: Blocked,
            },
        })
    }

    #[test]
    fn counts_only_fresh_isolated_correct_answers() -> Result<()> {
        let mut scan = report();
        let [a, b, c] = scan.outcomes.as_mut_slice() else {
            return Err(Fault::Invalid);
        };
        let hits = BTreeMap::from([("a".into(), hit(a, true)?), ("b".into(), hit(b, false)?)]);
        for row in [a, b, c] {
            row.runtime.as_mut().ok_or(Fault::Invalid)?.generated_text = true;
        }
        let result = reconcile(scan, hits)?;
        let [a, b, c] = result.outcomes.as_slice() else {
            return Err(Fault::Invalid);
        };
        assert!(matches!(a.status, RunStatus::ChatPassed) && a.execution);
        assert!(matches!(b.status, RunStatus::ChatFailed) && b.execution);
        assert!(matches!(c.status, RunStatus::RuntimeChecksPending) && !c.execution);
        assert!(result.isolation_verified && result.capability_passes == 1);
        Ok(())
    }

    #[test]
    fn rejects_stale_or_inconclusive_measurements() -> Result<()> {
        for case in 0..8 {
            let mut scan = report();
            let row = scan.outcomes.first_mut().ok_or(Fault::Invalid)?;
            let mut result = hit(row, true)?;
            match case {
                0 => row.model_id = "different".into(),
                1 => row.inputs.as_mut().ok_or(Fault::Invalid)?.context = 1024,
                2 => row.runtime.as_mut().ok_or(Fault::Invalid)?.manifest_sha256 = "d".repeat(64),
                3 => row.status = RunStatus::FailedVerification,
                4 => result.isolation.application_offline = false,
                5 => result.isolation.private_ipc = false,
                6 => result.isolation.dns = rlq_engine::isolation::Coverage::Untested,
                _ => {
                    row.runtime.as_mut().ok_or(Fault::Invalid)?.qualification =
                        Qualification::Unqualified
                }
            }
            assert!(reconcile(scan, BTreeMap::from([("a".into(), result)])).is_err());
        }
        Ok(())
    }
}
