//! Store authenticated conversion inputs without preparing an environment.
use super::*;

impl DesktopReview {
    pub fn add_conversion(
        mut context: Context,
        version: String,
        target: String,
        folder: PathBuf,
        key: String,
    ) -> Result<Self> {
        if !context.offline_desktop()
            || context.engine_source.is_some()
            || context.engine_key.is_some()
            || context.engine_evidence.is_some()
            || context.desktop_engine_action.is_some()
        {
            return Err(Fault::Restricted);
        }
        let profile = Profile::capture(&context)?;
        let binding = profile.binding(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let input = context.select_conversion_records(version, target, folder, key)?;
        context.desktop_engine_action = Some(Box::new(input.clone()));
        let plan = context.plan(input)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        if !plan.is_desktop_conversion() || plan.vault_id != Some(vault.id.to_string()) {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
}

impl Plan {
    pub(crate) fn is_desktop_conversion(&self) -> bool {
        let Input::AddConversion {
            version,
            target,
            signer,
        } = &self.input
        else {
            return false;
        };
        let [record, signature, payload @ ..] = self.files.as_slice() else {
            return false;
        };
        self.caller == "desktop"
            && self.offline
            && self.trust_change
            && self.effect == Effect::Costly
            && !self.network
            && !self.execution
            && !self.disclosure
            && !self.permanent
            && self.download_bytes == 0
            && self.remote.is_none()
            && self.kit.is_none()
            && self.deletions.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.inverse.is_none()
            && self.vault_id.is_some()
            && rlq_engine::release::stable_tag(version)
            && rlq_vault::kit::TARGETS.contains(&target.as_str())
            && crate::catalogue::hex(signer, 64)
            && self.destination == format!("VAULT/engines/convert-kit/{version}/{target}")
            && record.path == "conversion.json"
            && record.size <= 4 << 20
            && signature.path == "conversion.json.sig"
            && signature.size == 88
            && (6..=1028).contains(&payload.len())
            && payload.len().is_multiple_of(2)
            && payload.iter().all(|f| {
                f.path
                    .strip_prefix("payload/")
                    .is_some_and(rlq_vault::paths::component)
            })
            && payload
                .windows(2)
                .all(|w| matches!(w,[a,b] if a.path < b.path))
            && [
                "LICENSE",
                "convert_hf_to_gguf.py",
                "python.LICENSE",
                "python.tar.gz",
            ]
            .iter()
            .all(|name| {
                payload
                    .iter()
                    .any(|f| f.path.strip_prefix("payload/") == Some(*name))
            })
            && self
                .files
                .iter()
                .all(|f| f.size > 0 && crate::catalogue::hex(&f.sha256, 64))
            && self
                .files
                .iter()
                .try_fold(0u64, |n, f| n.checked_add(f.size))
                == Some(self.copy_bytes)
            && self.peak_bytes >= self.copy_bytes
    }
}

#[test]
fn desktop_conversion_requires_a_dedicated_offline_review() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let input = Input::AddConversion {
        version: "v1.2.3".into(),
        target: "aarch64-apple-darwin".into(),
        signer: "a".repeat(64),
    };
    assert!(matches!(
        desktop()?.plan(input.clone()),
        Err(Fault::Restricted)
    ));
    assert!(DesktopReview::prepare(desktop()?, input.clone()).is_err());
    let mut plan = desktop()?.plan(Input::Register)?;
    plan.input = input;
    assert!(Approval::desktop(&plan).is_err());
    assert!(Approval::desktop_engine(&plan, Some(&"a".repeat(64))).is_err());
    let mut online = desktop()?;
    online.offline = false;
    assert!(matches!(
        DesktopReview::add_conversion(
            online,
            "v1.2.3".into(),
            "aarch64-apple-darwin".into(),
            root.join("other"),
            String::new()
        ),
        Err(Fault::Restricted)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
