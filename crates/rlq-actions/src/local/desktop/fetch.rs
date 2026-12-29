//! An online archive review never grants installation or launch permission.
use super::*;
use rlq_engine::release::{EXTRA, STANDARD, stable_tag};

impl DesktopReview {
    pub fn fetch_engine(
        context: Context,
        request: EngineRequest,
        output: PathBuf,
        resume: Option<String>,
    ) -> Result<Self> {
        if std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1") {
            return Err(Fault::Offline);
        }
        if context.engine_source.is_some()
            || context.engine_key.is_some()
            || context.desktop_engine_action.is_some()
        {
            return Err(Fault::Restricted);
        }
        if !stable_tag(&request.version)
            || !engine_add::valid_selection(request.target.as_deref(), request.all)
        {
            return Err(Fault::Invalid);
        }
        let to = host_path(output)?
            .join(format!("llama-{}", request.version))
            .into_os_string()
            .into_string()
            .map_err(|_| Fault::Invalid)?;
        let mut context = Self::online(context)?;
        let profile = Profile::capture(&context)?;
        let binding = profile.binding(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let input = context.select_fetch_records(request, to, resume, None)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        context.desktop_engine_action = Some(Box::new(input.clone()));
        let plan = context.plan(input)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        if !plan.is_desktop_fetch() || plan.vault_id != Some(vault.id.to_string()) {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
}

impl Plan {
    pub(crate) fn is_desktop_fetch(&self) -> bool {
        let Input::FetchEngine {
            version,
            commit,
            signer,
            to,
            all,
            target,
            resume_from,
            reused_archives,
            annotation,
            missing_digests,
        } = &self.input
        else {
            return false;
        };
        let targets = STANDARD
            .iter()
            .chain(EXTRA)
            .map(|(id, _)| *id)
            .filter(|id| match target {
                Some(single) => *id == single || id.strip_suffix("rt") == Some(single.as_str()),
                None => *all || STANDARD.iter().any(|(standard, _)| standard == id),
            });
        // FetchSet emits the manifest, signature and archive for each entry.
        let mut files = self.files.chunks_exact(3);
        let complete = files.remainder().is_empty()
            && files
                .by_ref()
                .map(|chunk| chunk.first().map(|f| f.path.clone()))
                .eq(std::iter::once(Some("source.json".into()))
                    .chain(targets.map(|id| Some(format!("{id}/engine.json")))));
        self.caller == "desktop"
            && !self.offline
            && self.network
            && self.trust_change
            && self.effect == Effect::Costly
            && !self.execution
            && !self.disclosure
            && !self.permanent
            && self.remote.is_none()
            && self.kit.is_none()
            && self.deletions.is_empty()
            && self.pack_items.is_empty()
            && self.batch.is_empty()
            && self.inverse.is_none()
            && self.vault_id.is_some()
            && stable_tag(version)
            && engine_add::valid_selection(target.as_deref(), *all)
            && crate::catalogue::hex(signer, 64)
            && crate::catalogue::hex(commit, 40)
            && annotation
                .as_deref()
                .is_none_or(|sha| crate::catalogue::hex(sha, 40))
            && self.destination == *to
            && Path::new(to).is_absolute()
            && Path::new(to).file_name() == Some(std::ffi::OsStr::new(&format!("llama-{version}")))
            && resume_from.is_some() != reused_archives.is_empty()
            && missing_digests
                .first()
                .is_some_and(|name| name == "source.tar.gz")
            && complete
    }
}

#[test]
fn desktop_fetch_requires_a_dedicated_online_review() -> Result<()> {
    let root = desktop_fixture()?;
    let desktop = || Context::desktop(root.join("private"), root.join("vault"));
    let input = Input::FetchEngine {
        version: "v1.2.3".into(),
        commit: "a".repeat(40),
        signer: "b".repeat(64),
        target: Some("macos-arm64-metal".into()),
        all: false,
        to: "/external/llama-v1.2.3".into(),
        annotation: None,
        missing_digests: vec!["source.tar.gz".into()],
        resume_from: None,
        reused_archives: vec![],
    };
    assert!(DesktopReview::prepare(desktop()?, input.clone()).is_err());
    let mut online = desktop()?;
    online.offline = false;
    assert!(matches!(online.plan(input.clone()), Err(Fault::Restricted)));
    let mut plan = desktop()?.plan(Input::Register)?;
    plan.input = input;
    assert!(Approval::desktop(&plan).is_err());
    assert!(Approval::desktop_engine(&plan, Some(&"b".repeat(64))).is_err());
    std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
    Ok(())
}
