//! A separate, anonymous web archive is allowed only after the pinned
//! public Hub object is independently shown to be missing on every probe.
use super::*;

pub(in crate::local) struct AlternateArchive {
    input: Input,
    drive: ConnectedVault,
}

impl AlternateArchive {
    pub(in crate::local) fn verify(&self, cx: &Context, input: &Input) -> Result<()> {
        if cx.caller != "desktop" || cx.offline || cx.kit.is_some() || &self.input != input {
            return Err(Fault::Restricted);
        }
        if self.drive.confirm(&cx.home)? != cx.vault {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

impl DesktopReview {
    pub fn alternative(
        context: Context,
        url: String,
        sha256: String,
        original: Alternative,
        limit: Option<String>,
        between: Option<String>,
    ) -> Result<Self> {
        let mut context = Self::online(context)?;
        let input = context.web_input(url, None, Some(sha256), Some(original), limit, between)?;
        input.validate_alternative()?;
        let drive =
            ConnectedVault::inspect(&context.raw_catalogue()?, &context.open()?.id.to_string())?;
        context.desktop_alternative = Some(Box::new(AlternateArchive {
            input: input.clone(),
            drive,
        }));
        let plan = context.plan(input)?;
        let review = Self::checked(context, plan)?;
        review.check_alternative()?;
        Ok(review)
    }

    fn check_alternative(&self) -> Result<()> {
        let selection = self
            .context
            .desktop_alternative
            .as_ref()
            .ok_or(Fault::Restricted)?;
        let p = &self.plan;
        selection.verify(&self.context, &p.input)?;
        if p.vault_id.as_ref() != Some(&selection.drive.id) || !p.is_desktop_alternative() {
            return Err(Fault::Restricted);
        }
        Ok(())
    }

    pub(super) fn alternative_approval(&self) -> Result<Approval> {
        self.check_alternative()?;
        Approval::desktop_alternative(&self.plan)
    }
}

#[test]
fn desktop_alternative_binds_missing_public_object_only() -> Result<()> {
    let root = desktop_fixture()?;
    let mut context = Context::desktop(root.join("private"), root.join("vault"))?;
    let mut plan = context.plan(Input::Register)?;
    let original = Alternative {
        repo: "maker/demo".into(),
        revision: "1".repeat(40),
        path: "group/model.bin".into(),
    };
    let cli = Context::new(root.join("private"), root.join("vault"), true)?;
    let url = "https://example.invalid/download/model.bin";
    assert!(matches!(
        DesktopReview::alternative(
            cli,
            url.into(),
            "a".repeat(64),
            original.clone(),
            None,
            None
        ),
        Err(Fault::Restricted)
    ));
    context.offline = false;
    let input = context.web_input(
        url.into(),
        None,
        Some("a".repeat(64)),
        Some(original),
        None,
        None,
    )?;
    input.validate_alternative()?;
    assert!(
        !serde_json::to_string(&input)
            .map_err(|_| Fault::Invalid)?
            .contains("example.invalid")
    );
    for field in [
        "repo", "path", "revision", "sha256", "name", "digest", "missing",
    ] {
        let mut changed = input.clone();
        let Input::Web {
            name,
            alternative: Some(item),
            sha256,
            source_digest,
            ..
        } = &mut changed
        else {
            return Err(Fault::Invalid);
        };
        match field {
            "repo" => item.repo = "a/b/c".into(),
            "path" => item.path = "../model.bin".into(),
            "revision" => item.revision = "main".into(),
            "sha256" => *sha256 = Some("a".repeat(40)),
            "name" => *name = "alias".into(),
            "digest" => *source_digest = "wrong".into(),
            _ => *sha256 = None,
        }
        assert_eq!(changed.validate_alternative(), Err(Fault::Invalid));
    }
    context.offline = true;
    assert!(matches!(
        context.plan(input.clone()),
        Err(Fault::Restricted)
    ));
    context.offline = false;
    plan.effect = Effect::Costly;
    plan.network = true;
    plan.offline = false;
    plan.input = input.clone();
    plan.download_bytes = 1;
    plan.copy_bytes = 1;
    plan.web_retry_bytes = Some(1);
    assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
    assert!(Approval::desktop_alternative(&plan)?.matches(&plan));
    let drive =
        ConnectedVault::inspect(&context.raw_catalogue()?, &context.open()?.id.to_string())?;
    context.desktop_alternative = Some(Box::new(AlternateArchive { input, drive }));
    let mut review = DesktopReview { context, plan };
    review.alternative_approval()?;
    review.plan.execution = true;
    assert!(matches!(
        review.alternative_approval(),
        Err(Fault::Restricted)
    ));
    review.plan.execution = false;
    if let Input::Web { alternative, .. } = &mut review.plan.input {
        *alternative = None;
    }
    assert!(matches!(
        review.alternative_approval(),
        Err(Fault::Restricted)
    ));
    assert!(matches!(
        Approval::desktop_alternative(&review.plan),
        Err(Fault::Restricted)
    ));
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
}
