use super::*;

/// Only the worker owns this pair. The view cannot supply a plan or caller.
pub struct DesktopReview {
    context: Context,
    plan: Plan,
}

impl Context {
    pub fn desktop(home: PathBuf, vault: PathBuf) -> Result<Self> {
        let mut cx = Self::new(home, vault, true)?;
        cx.caller = "desktop".into();
        Ok(cx)
    }
}

impl DesktopReview {
    pub fn prepare(context: Context, input: Input) -> Result<Self> {
        let allowed = match &input {
            Input::Create { .. } | Input::Register | Input::Check { .. } | Input::Copy { .. } => {
                true
            }
            Input::Add {
                kind, item: None, ..
            } => kind == "folder",
            _ => false,
        };
        if !allowed || context.caller != "desktop" || !context.offline || context.kit.is_some() {
            return Err(Fault::Restricted);
        }
        let plan = context.plan(input)?;
        // Recovery onto a spare may only create a new copy. The normal
        // backup path has separate reviews for repair and reconciliation.
        if matches!(&plan.input, Input::Copy { from, .. } if !from.is_empty())
            && !matches!(
                plan.backup.as_ref().map(|b| &b.mode),
                Some(CopyMode::Create)
            )
        {
            return Err(Fault::Changed);
        }
        if plan.network
            || plan.execution
            || plan.disclosure
            || plan.trust_change
            || plan.permanent
            || !plan.deletions.is_empty()
        {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Consume even a rejected approval. Dropping a review has no side effects.
    pub fn approve(self, displayed_hash: &str, events: impl FnMut(Event)) -> Result<Output> {
        let p = &self.plan;
        if p.caller != "desktop" || p.plan_hash != displayed_hash {
            return Err(Fault::Changed);
        }
        let approval = Approval::desktop(p)?;
        self.context
            .apply_guarded(&p.input, p, approval, events, |_| Ok(()), &|_| Ok(()))
    }
}

#[test]
fn preview_rejects_other_principals_and_effects_before_planning() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let home = root.join(Uuid::now_v7().to_string());
    let drive = root.join(Uuid::now_v7().to_string());
    let cli = Context::new(home.clone(), drive.clone(), true)?;
    assert!(matches!(
        DesktopReview::prepare(cli, Input::Register),
        Err(Fault::Restricted)
    ));
    for input in [
        Input::ClearHistory,
        Input::Destroy { model: "x".into() },
        Input::Add {
            name: "x".into(),
            source: "x".into(),
            kind: "ollama".into(),
            item: None,
        },
    ] {
        let desktop = Context::desktop(home.clone(), drive.clone())?;
        assert!(matches!(
            DesktopReview::prepare(desktop, input),
            Err(Fault::Restricted)
        ));
    }
    assert!(!home.exists() && !drive.exists());
    Ok(())
}
