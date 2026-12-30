//! Private transport diagnostics only. No observations or semantic verdicts
//! are inferred from provider responses. Never emit a scoreable trace here.
use super::*;
use crate::{Look, brain::evaluation::suite};
use rlq_vault::fsx::Directory;
use std::path::Path;
mod scenario;
use scenario::Scenario;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn live(
    root: &Path,
    cpu: &mut CpuOllama,
    verify: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let scenario = Scenario::open(root)?;
    run(root, &scenario.scope, Some(&scenario), cpu, verify)
}

fn run(
    root: &Path,
    scope: &Look,
    scenario: Option<&Scenario>,
    cpu: &mut CpuOllama,
    verify: &dyn Fn() -> Result<()>,
) -> Result<()> {
    scope.require_local_look()?;
    let guard = scope.dialogue_guard()?;
    let parent = Directory::absolute(root)?;
    parent.require_local_write()?;
    let receipts = parent.mkdir("rehearsal")?;
    receipts.require_local_write()?;
    let model = cpu.model().to_owned();
    for case in suite()? {
        guard()?;
        verify()?;
        let id = case.id();
        let mut step = 0;
        let attempt = case.run(
            scope,
            scenario.map(|s| s.selected.as_str()),
            Provider::Ollama,
            &model,
            |mut request| {
                step += 1;
                cpu.prepare(&mut request)?;
                if let Some(s) = scenario {
                    s.check(&request.body)?;
                }
                let bytes = serde_json::to_vec(&request.body).map_err(|_| Fault::Invalid)?;
                receipts.put_new(&format!("{id}-{step}.request.json"), &bytes)?;
                let response = cpu.exchange_guarded(request, &|| {
                    guard()?;
                    verify()
                })?;
                receipts.put_new(&format!("{id}-{step}.response.bin"), &response)?;
                Ok(response)
            },
        )?;
        let reply_kind = match &attempt.reply {
            Some(crate::Reply::Answer { .. }) => Some("answer"),
            Some(crate::Reply::Question { .. }) => Some("question"),
            Some(crate::Reply::Action { .. }) => return Err(Fault::Invalid),
            None => None,
        };
        let summary = json!({
            "reply_kind": reply_kind,
            "id":id, "steps":attempt.steps(), "failed":attempt.failure.is_some(),
            "inspections":attempt.inspections.len(), "rejections":attempt.rejections.len(),
            "rejection_reasons":attempt.rejection_reasons,
            "validated_action":attempt.action
        });
        receipts.put_new(
            &format!("{id}.json"),
            &serde_json::to_vec(&summary).map_err(|_| Fault::Invalid)?,
        )?;
        if attempt.interrupted || step != attempt.steps() || step == 0 {
            return Err(attempt.failure.unwrap_or(Fault::Restricted));
        }
        guard()?;
        verify()?;
    }
    receipts.verify()?;
    parent.verify()?;
    Ok(())
}

#[test]
#[ignore = "tests/helper_cpu.py owns a synthetic loopback provider"]
fn synthetic_rehearsal() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("RLQ_CPU_FIXTURE").ok_or(Fault::Missing)?);
    let scope = Look::new(root.join("home"), root.join("drive"), true)?;
    let manifest = std::env::var("RLQ_CPU_MANIFEST").map_err(|_| Fault::Missing)?;
    let mut cpu = CpuOllama::new("demo", &manifest, 4096)?;
    run(&root, &scope, None, &mut cpu, &|| Ok(()))?;
    // An existing diagnostic directory is never overwritten or resumed.
    assert!(run(&root, &scope, None, &mut cpu, &|| Ok(())).is_err());
    let parent = Directory::absolute(&root)?;
    parent.mkdir("lost-monitor")?;
    let checked = std::cell::Cell::new(0);
    let result = run(&root.join("lost-monitor"), &scope, None, &mut cpu, &|| {
        checked.set(checked.get() + 1);
        if checked.get() >= 3 {
            return Err(Fault::Changed);
        }
        Ok(())
    });
    assert!(matches!(result, Err(Fault::Changed)));
    Ok(())
}
