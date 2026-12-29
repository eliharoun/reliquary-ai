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
        let folder = to.parent().ok_or(Fault::Invalid)?;
        // Compare remembered paths as data, including alternate case and Unicode
        // spellings on portable media. Never open disconnected drive paths.
        let output = PathBuf::from(rlq_vault::paths::comparison_key(
            to.to_str().ok_or(Fault::Invalid)?,
        ));
        for drive in history(home)?.drives.values() {
            let path = host_path(rlq_vault::paths::comparison_key(&drive.path).into())?;
            if output.starts_with(&path) || path.starts_with(&output) {
                return Err(Fault::Invalid);
            }
        }
        // Protect unregistered vaults and sealed copies too, including the
        // backup manifest when the primary evidence has been damaged.
        for path in folder.ancestors() {
            let dir = Directory::absolute(path)?;
            if optional(dir.read("model.json"))?.is_some()
                || optional(dir.read("model.json.sig"))?.is_some()
                || optional(dir.read_path(".reliquary/vault.json"))?.is_some()
                || optional(dir.read_path("repair/model.json.copy"))?.is_some()
                || optional(dir.read_path("repair/model.json.sig.copy"))?.is_some()
            {
                return Err(Fault::Invalid);
            }
        }
        Ok(())
    }
}
