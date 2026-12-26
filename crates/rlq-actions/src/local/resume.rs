//! A consistency check for a new preview. Never an approval or a credential.
use super::*;

fn binding(
    input: &Input,
    vault_id: &str,
    device: u64,
    directory: u64,
    private: &str,
) -> Result<String> {
    digest(&(
        "rlq-download-preview-v1",
        input,
        vault_id,
        device,
        directory,
        private,
    ))
}
impl Plan {
    pub fn retry_input(&self) -> Result<(Input, String)> {
        if self.caller != "cli" || !self.network || self.digest()? != self.plan_hash {
            return Err(Fault::Invalid);
        }
        let mut input = self.input.clone();
        match &mut input {
            Input::Hub {
                revision, expected, ..
            } if expected.is_empty() => {
                *revision = self.remote.as_ref().ok_or(Fault::Invalid)?.revision.clone();
            }
            Input::Web { .. } => (),
            _ => return Err(Fault::Invalid),
        }
        let key = binding(
            &input,
            self.vault_id.as_deref().ok_or(Fault::Invalid)?,
            self.device,
            self.directory,
            &self.private_context,
        )?;
        Ok((input, format!("{key}.{}", self.baseline)))
    }
}

impl Context {
    /// Reject substituted sources and destinations before resolving credentials or DNS.
    pub fn retry_plan(&self, input: Input, check: &str) -> Result<Plan> {
        if self.caller != "cli" || !matches!(input, Input::Hub { .. } | Input::Web { .. }) {
            return Err(Fault::Changed);
        }
        let (key, baseline) = check.split_once('.').ok_or(Fault::Changed)?;
        let v = self.open()?;
        let root = v.root.identity();
        let private = digest(&(&self.home, &self.vault))?;
        if key != binding(&input, &v.id.to_string(), root.device, root.inode, &private)?
            || baseline.len() != 64
            || !baseline.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(Fault::Changed);
        }
        let plan = self.plan(input)?;
        if plan.retry_input()?.1 != check {
            return Err(Fault::Changed);
        }
        Ok(plan)
    }
}
