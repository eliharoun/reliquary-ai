//! Standalone recovery requires an external identity and a destination-specific
//! decision. Neither a local model registration nor a CLI plan can authorize it.
use super::*;

pub struct DesktopEmergency {
    home: PathBuf,
    plan: Plan,
}

impl DesktopEmergency {
    pub fn preview(
        home: PathBuf,
        model: String,
        evidence: String,
        expected: String,
        folder: PathBuf,
        from: Vec<String>,
    ) -> Result<Self> {
        validate_identity_digest(&expected)?;
        let to = host_path(folder)?.join("Recovered model");
        let input = Input::Restore {
            model,
            evidence,
            identity_sha256: Some(expected),
            to: to
                .into_os_string()
                .into_string()
                .map_err(|_| Fault::Invalid)?,
            from,
        };
        let plan = Emergency::build(
            input,
            Uuid::now_v7(),
            Timestamp::now().as_second(),
            Some(&home),
        )?
        .plan;
        Ok(Self { home, plan })
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn approve(self, hash: &str, confirmation: Option<&str>) -> Result<serde_json::Value> {
        let plan = self.plan;
        if hash != plan.plan_hash || plan.digest()? != plan.plan_hash {
            return Err(Fault::Changed);
        }
        if plan.caller != "desktop"
            || confirmation != Some(&plan.destination)
            || !plan.offline
            || plan.network
            || plan.execution
            || plan.permanent
            || plan.disclosure
            || plan.trust_change
            || plan.effect != Effect::Costly
        {
            return Err(Fault::Restricted);
        }
        Self::destination(&self.home, Path::new(&plan.destination)).map_err(|_| Fault::Changed)?;
        Emergency::execute(plan.input.clone(), &plan, Some(&self.home))
    }

    pub(in crate::local) fn destination(home: &Path, to: &Path) -> Result<()> {
        separate(home, to)?;
        outside_remembered(&history(home)?, to)
    }
}
