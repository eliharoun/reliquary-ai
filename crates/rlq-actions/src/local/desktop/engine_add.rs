//! A local install is an explicit decision about a signed bundle, never
//! permission to run a binary or to select a signer from the archive.
use super::*;
use rlq_engine::release::{EXTRA, STANDARD};

pub(super) fn valid_selection(target: Option<&str>, all: bool) -> bool {
    target.is_none_or(|name| {
        !all && !name.ends_with("-cudart")
            && STANDARD.iter().chain(EXTRA).any(|(id, _)| *id == name)
    })
}

impl Context {
    /// Explicit, read-only storage estimate. The selected signer is used for
    /// this inspection only and never becomes an installation approval.
    pub fn desktop_space_plan(
        &self,
        size: &str,
        uses: &str,
        broad: bool,
        to: Option<&str>,
        engine: EngineRequest,
    ) -> Result<SpacePlan> {
        if !self.offline_desktop() || self.engine_source.is_some() || self.engine_key.is_some() {
            return Err(Fault::Restricted);
        }
        if !valid_selection(engine.target.as_deref(), engine.all) {
            return Err(Fault::Invalid);
        }
        let profile = Profile::capture(self)?;
        let binding = profile.binding(self)?;
        let drive = ConnectedVault::inspect(&self.raw_catalogue()?, &self.open()?.id.to_string())?;
        if drive.path != self.vault {
            return Err(Fault::Changed);
        }
        let report = self.plan_from_guide(
            size,
            uses,
            broad,
            to,
            Some(engine),
            crate::catalogue::Guide::load()?,
        )?;
        if drive.confirm(&self.home)? != self.vault {
            return Err(Fault::Changed);
        }
        profile.verify(self, &binding)?;
        Ok(report)
    }
}

impl DesktopReview {
    pub fn add_engine(
        mut context: Context,
        version: String,
        folder: PathBuf,
        key: String,
        target: Option<String>,
        all: bool,
    ) -> Result<Self> {
        if !context.offline_desktop()
            || context.engine_source.is_some()
            || context.engine_key.is_some()
        {
            return Err(Fault::Restricted);
        }
        if !valid_selection(target.as_deref(), all) {
            return Err(Fault::Invalid);
        }
        let profile = Profile::capture(&context)?;
        let binding = profile.binding(&context)?;
        let vault = context.open()?;
        let generation = vault.generation(&context.vault)?;
        let input = context.select_bundle(version, folder, key, target, all)?;
        let plan = context.plan(input)?;
        generation.verify_vault(&vault, &context.vault)?;
        profile.verify(&context, &binding)?;
        if !plan.is_desktop_engine() {
            return Err(Fault::Restricted);
        }
        Ok(Self { context, plan })
    }
}

impl Plan {
    pub(crate) fn is_desktop_engine(&self) -> bool {
        let Input::AddEngine {
            version,
            target,
            all,
            signer,
            reuse_staged,
            ..
        } = &self.input
        else {
            return false;
        };
        let expected = STANDARD
            .iter()
            .chain(EXTRA)
            .map(|(id, _)| *id)
            .filter(|id| match target {
                Some(single) => *id == single || id.strip_suffix("rt") == Some(single.as_str()),
                None => *all || STANDARD.iter().any(|(standard, _)| standard == id),
            });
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
            && valid_selection(target.as_deref(), *all)
            && crate::catalogue::hex(signer, 64)
            && self.destination == format!("VAULT/engines/llama.cpp/{version}")
            && *reuse_staged == (self.copy_bytes == 0)
            && self
                .files
                .first()
                .is_some_and(|f| f.path == "source.tar.gz")
            && self
                .files
                .iter()
                .skip(1)
                .map(|f| f.path.split_once('/').map(|(id, _)| id))
                .eq(expected.map(Some))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
    const VERSION: &str = "v1.2.3";
    const TARGET: &str = "macos-arm64-metal";
    const ASSET: &str = "llama-v1.2.3-bin-macos-arm64.tar.gz";

    macro_rules! fixture {
        ($file:literal) => {
            include_bytes!(concat!("../../../../rlq-engine/src/archive/stored/", $file))
        };
    }

    fn engine_fixture() -> Result<PathBuf> {
        let root = desktop_fixture()?;
        let dir = Directory::absolute(&root)?.mkdir("bundle")?;
        dir.put_new("source.json", fixture!("source/source.json"))?;
        dir.put_new("source.json.sig", fixture!("source/source.json.sig"))?;
        dir.put_new("source.tar.gz", fixture!("source/source.tar.gz"))?;
        let target = dir.mkdir(TARGET)?;
        target.put_new("engine.json", fixture!("stage/tar.json"))?;
        target.put_new("engine.json.sig", fixture!("source/tar.sig"))?;
        target.put_new(ASSET, fixture!("stage/tar.bin"))?;
        Ok(root)
    }

    fn estimate_request(from: Option<PathBuf>) -> EngineRequest {
        EngineRequest {
            version: VERSION.into(),
            key: KEY.into(),
            target: Some(TARGET.into()),
            all: false,
            from,
        }
    }

    #[test]
    fn desktop_space_plan_requires_an_explicit_offline_runtime() -> Result<()> {
        let root = engine_fixture()?;
        let source = root.join("bundle");
        let request = || estimate_request(Some(source.clone()));
        let cx = Context::desktop(root.join("private"), root.join("vault"))?;
        let cli = Context::new(root.join("private"), root.join("vault"), true)?;
        let plan = |cx: &Context, input| cx.desktop_space_plan("5GB", "coding", false, None, input);
        assert!(matches!(plan(&cli, request()), Err(Fault::Restricted)));
        let mut online = Context::desktop(root.join("private"), root.join("vault"))?;
        online.offline = false;
        assert!(matches!(plan(&online, request()), Err(Fault::Restricted)));
        assert!(matches!(
            cx.space_plan_for("5GB", "coding", false, None, Some(request())),
            Err(Fault::Invalid)
        ));
        let mut invalid = request();
        invalid.target = Some("linux-x64-cudart".into());
        assert!(matches!(plan(&cx, invalid), Err(Fault::Invalid)));
        let mut conflict = request();
        conflict.all = true;
        assert!(matches!(plan(&cx, conflict), Err(Fault::Invalid)));
        let mut bad_key = request();
        bad_key.key = "invalid".into();
        assert!(matches!(plan(&cx, bad_key), Err(Fault::UnknownIdentity)));
        let vault = cx.open()?;
        let generation = vault.generation(&cx.vault)?;
        let desktop = plan(&cx, request())?;
        let terminal = cli.space_plan_for("5GB", "coding", false, None, Some(request()))?;
        let raw = serde_json::to_string(&desktop).map_err(|_| Fault::Invalid)?;
        assert_eq!(
            raw,
            serde_json::to_string(&terminal).map_err(|_| Fault::Invalid)?
        );
        assert!(!raw.contains(KEY) && !raw.contains(root.to_str().ok_or(Fault::Invalid)?));
        assert!(desktop.engine_bytes.is_some_and(|bytes| bytes > 0));
        let budget = desktop.engine.ok_or(Fault::Missing)?;
        assert_eq!(budget.targets, [TARGET]);
        assert!(!budget.installed);
        assert!(!root.join("vault/engines").exists());
        generation.verify()?;

        let selection = cx.engine_budget(&cx.vault, request())?;
        let reviewed = selection.review(&vault)?;
        std::fs::rename(source.join(TARGET).join(ASSET), root.join("old"))
            .map_err(|_| Fault::Storage)?;
        Directory::absolute(&source)?
            .child(TARGET)?
            .put_new(ASSET, fixture!("stage/tar.bin"))?;
        assert!(matches!(reviewed.finish(), Err(Fault::Changed)));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_space_plan_rechecks_installed_runtime_after_model_scans() -> Result<()> {
        let (root, _) = installed_engine()?;
        let cx = Context::desktop(root.join("private"), root.join("vault"))?;
        let report = cx.desktop_space_plan("5GB", "coding", true, None, estimate_request(None))?;
        assert_eq!(report.engine_bytes, Some(0));
        assert!(report.engine.is_some_and(|entry| entry.installed));
        assert!(matches!(
            cx.desktop_space_plan(
                "5GB",
                "coding",
                true,
                None,
                estimate_request(Some(root.join("bundle")))
            ),
            Err(Fault::Changed)
        ));
        let vault = cx.open()?;
        let selection = cx.engine_budget(&cx.vault, estimate_request(None))?;
        let reviewed = selection.review(&vault)?;
        let version = root.join("vault/engines/llama.cpp").join(VERSION);
        std::fs::rename(version.join("source.json"), root.join("old"))
            .map_err(|_| Fault::Storage)?;
        Directory::absolute(&version)?.put_new("source.json", fixture!("source/source.json"))?;
        assert!(matches!(reviewed.finish(), Err(Fault::Changed)));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engine_install_only_accepts_the_original_local_selection() -> Result<()> {
        let root = engine_fixture()?;
        let source = root.join("bundle");
        let target = Directory::absolute(&source)?.child(TARGET)?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let add = |cx, selected: Option<&str>, all| {
            DesktopReview::add_engine(
                cx,
                VERSION.to_owned(),
                source.clone(),
                KEY.to_owned(),
                selected.map(str::to_owned),
                all,
            )
        };
        let review = || add(desktop()?, Some(TARGET), false);
        let mut cx = desktop()?;
        assert!(
            cx.select_engine_add(
                VERSION.into(),
                source.clone(),
                KEY.into(),
                Some(TARGET.into()),
                false
            )
            .is_err()
        );
        cx.offline = false;
        assert!(matches!(
            add(cx, Some(TARGET), false),
            Err(Fault::Restricted)
        ));
        let cli = Context::new(root.join("private"), root.join("vault"), true)?;
        assert!(matches!(
            add(cli, Some(TARGET), false),
            Err(Fault::Restricted)
        ));
        for name in ["", "linux-x64-cudart", "../../outside", "custom"] {
            assert!(matches!(
                add(desktop()?, Some(name), false),
                Err(Fault::Invalid)
            ));
        }
        assert!(matches!(
            add(desktop()?, Some(TARGET), true),
            Err(Fault::Invalid)
        ));
        for (selection, all) in [(None, false), (None, true), (Some("linux-x64-cuda"), false)] {
            assert!(matches!(
                add(desktop()?, selection, all),
                Err(Fault::Damage)
            ));
        }
        let stale = review()?;
        let plan = stale.plan().clone();
        let Input::AddEngine { signer, .. } = &plan.input else {
            return Err(Fault::Invalid);
        };
        assert_eq!(
            signer,
            &records::digest(records::public(KEY).map_err(|_| Fault::Invalid)?.as_bytes())
        );
        assert_eq!(
            plan.destination,
            format!("VAULT/engines/llama.cpp/{VERSION}")
        );
        assert!(plan.trust_change && plan.offline && !plan.network && !plan.execution);
        let raw = serde_json::to_string(&plan).map_err(|_| Fault::Invalid)?;
        assert!(!raw.contains(KEY) && !raw.contains(&root.to_string_lossy().to_string()));
        assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
        let mut incomplete = plan.clone();
        if let Input::AddEngine { target, .. } = &mut incomplete.input {
            *target = None;
        }
        assert!(matches!(
            Approval::desktop_engine(&incomplete, Some(signer)),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            desktop()?.plan(plan.input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            DesktopReview::prepare(desktop()?, plan.input.clone()),
            Err(Fault::Restricted)
        ));
        for invalid in [
            None,
            Some(KEY),
            Some(plan.plan_id.as_str()),
            signer.get(..8),
        ] {
            let denied = review()?;
            let hash = denied.plan().plan_hash.clone();
            assert_eq!(
                denied.approve_typed(&hash, invalid, |_| {}).err(),
                Some(Fault::Restricted)
            );
        }
        std::fs::rename(source.join(TARGET).join(ASSET), root.join("original"))
            .map_err(|_| Fault::Storage)?;
        target.put_new(ASSET, fixture!("stage/tar.bin"))?;
        assert_eq!(
            stale
                .approve_typed(&plan.plan_hash, Some(signer), |_| {})
                .err(),
            Some(Fault::Changed)
        );
        assert!(!root.join("vault/engines").exists());
        let install = review()?;
        let hash = install.plan().plan_hash.clone();
        install.approve_typed(&hash, Some(signer), |_| {})?;
        let report = desktop()?.desktop_engines(false, Some(KEY))?;
        assert_eq!(
            report.pointer("/engine_versions/0/inventories/0/recovery_verified"),
            Some(&serde_json::json!(true))
        );
        assert_eq!(
            report.pointer("/engine_versions/0/inventories/0/execution"),
            Some(&serde_json::json!(false))
        );
        assert!(matches!(review(), Err(Fault::Changed)));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engine_repair_uses_only_local_receipts_and_requires_the_signer() -> Result<()> {
        let (root, signer) = installed_engine()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let review = || DesktopReview::repair_engine(desktop()?, VERSION.into(), KEY.into());
        let cli = Context::new(root.join("private"), root.join("vault"), true)?;
        assert!(matches!(
            DesktopReview::repair_engine(cli, VERSION.into(), KEY.into()),
            Err(Fault::Restricted)
        ));
        let mut online = desktop()?;
        online.offline = false;
        assert!(matches!(
            DesktopReview::repair_engine(online, VERSION.into(), KEY.into()),
            Err(Fault::Restricted)
        ));
        assert!(
            desktop()?
                .select_engine_repair(VERSION.into(), KEY.into(), None, None)
                .is_err()
        );
        let intact = review()?;
        let plan = intact.plan().clone();
        assert!(plan.engine_damage.iter().all(|d| d.intact));
        assert!(matches!(
            desktop()?.plan(plan.input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            DesktopReview::prepare(desktop()?, plan.input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
        assert_eq!(
            intact
                .approve_typed(&plan.plan_hash, Some(&signer), |_| {})
                .err(),
            Some(Fault::Changed)
        );

        let path = root
            .join("vault/engines/llama.cpp")
            .join(VERSION)
            .join(TARGET)
            .join("payload");
        let dir = Directory::absolute(&path)?;
        let license = path.join("LICENSE");
        let change = |bytes: &[u8]| -> Result<()> {
            std::fs::rename(&license, root.join(Uuid::now_v7().to_string()))
                .map_err(|_| Fault::Storage)?;
            dir.put_new("LICENSE", bytes)?;
            Ok(())
        };
        change(b"damaged-data")?;
        for typed in [None, Some(KEY)] {
            let denied = review()?;
            let hash = denied.plan().plan_hash.clone();
            assert_eq!(
                denied.approve_typed(&hash, typed, |_| {}).err(),
                Some(Fault::Restricted)
            );
        }
        let stale = review()?;
        let hash = stale.plan().plan_hash.clone();
        change(b"more-damage!")?;
        assert_eq!(
            stale.approve_typed(&hash, Some(&signer), |_| {}).err(),
            Some(Fault::Changed)
        );
        let repair = review()?;
        let plan = repair.plan().clone();
        assert!(!plan.trust_change && plan.offline && !plan.execution && !plan.network);
        assert!(
            plan.engine_damage
                .iter()
                .any(|d| d.target == TARGET && d.repairable && !d.intact)
        );
        let mut forged = plan.clone();
        if let Input::RepairEngine {
            recovery_sha256, ..
        } = &mut forged.input
        {
            *recovery_sha256 = Some("a".repeat(64));
        }
        assert!(matches!(
            Approval::desktop_engine(&forged, Some(&signer)),
            Err(Fault::Restricted)
        ));
        repair.approve_typed(&plan.plan_hash, Some(&signer), |_| {})?;
        assert!(review()?.plan().engine_damage.iter().all(|d| d.intact));
        change(b"longer than original")?;
        let blocked = review()?;
        let hash = blocked.plan().plan_hash.clone();
        assert_eq!(
            blocked.approve_typed(&hash, Some(&signer), |_| {}).err(),
            Some(Fault::Damage)
        );
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engine_external_record_requires_a_separate_review() -> Result<()> {
        let (root, signer) = installed_engine()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        Directory::absolute(&root)?.mkdir("records")?;
        let export = DesktopReview::export_engine_recovery(
            desktop()?,
            VERSION.into(),
            KEY.into(),
            root.join("records"),
        )?;
        let file = PathBuf::from(&export.plan().destination);
        let digest = export
            .plan()
            .files
            .first()
            .ok_or(Fault::Missing)?
            .sha256
            .clone();
        let hash = export.plan().plan_hash.clone();
        export.approve_typed(&hash, Some(&signer), |_| {})?;
        let review = |cx, digest: String| {
            DesktopReview::repair_engine_from_record(
                cx,
                VERSION.into(),
                KEY.into(),
                file.clone(),
                digest,
            )
        };
        let mut online = desktop()?;
        online.offline = false;
        assert!(matches!(
            review(online, digest.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            review(desktop()?, String::new()),
            Err(Fault::Invalid)
        ));
        let record = review(desktop()?, digest)?;
        let plan = record.plan();
        assert!(plan.trust_change && plan.is_desktop_engine_repair());
        assert!(Approval::desktop(plan).is_err());
        assert!(DesktopReview::prepare(desktop()?, plan.input.clone()).is_err());
        assert!(desktop()?.plan(plan.input.clone()).is_err());
        let mut forged = plan.clone();
        forged.trust_change = false;
        assert!(!forged.is_desktop_engine_repair());
        forged.trust_change = true;
        if let Input::RepairEngine {
            recovery_sha256, ..
        } = &mut forged.input
        {
            *recovery_sha256 = Some("A".repeat(64));
        }
        assert!(!forged.is_desktop_engine_repair());
        let hash = plan.plan_hash.clone();
        assert_eq!(
            record.approve_typed(&hash, Some(&signer), |_| {}).err(),
            Some(Fault::Changed)
        );
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    fn installed_engine() -> Result<(PathBuf, String)> {
        let root = engine_fixture()?;
        let cx = Context::desktop(root.join("private"), root.join("vault"))?;
        let install = DesktopReview::add_engine(
            cx,
            VERSION.into(),
            root.join("bundle"),
            KEY.into(),
            Some(TARGET.into()),
            false,
        )?;
        let hash = install.plan().plan_hash.clone();
        let Input::AddEngine { signer, .. } = install.plan().input.clone() else {
            return Err(Fault::Invalid);
        };
        install.approve_typed(&hash, Some(&signer), |_| {})?;
        Ok((root, signer))
    }

    #[test]
    fn desktop_engine_removal_binds_ownership_and_retention() -> Result<()> {
        let (root, signer) = installed_engine()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let remove =
            |release| DesktopReview::remove_engine(desktop()?, VERSION.into(), KEY.into(), release);
        let mut cli = Context::new(root.join("private"), root.join("vault"), true)?;
        assert!(
            desktop()?
                .select_engine_removal(VERSION.into(), KEY.into(), false)
                .is_err()
        );
        let input = cli.select_engine_removal(VERSION.into(), KEY.into(), false)?;
        assert!(matches!(
            DesktopReview::remove_engine(cli, VERSION.into(), KEY.into(), false),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            desktop()?.plan(input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            DesktopReview::prepare(desktop()?, input.clone()),
            Err(Fault::Restricted)
        ));
        let stale = remove(false)?;
        let plan = stale.plan().clone();
        assert_eq!(plan.input, input);
        assert_eq!(plan.confirmation()?, VERSION);
        assert!(matches!(Approval::desktop(&plan), Err(Fault::Restricted)));
        assert!(plan.dependent_kits.is_empty());
        for targets in [
            vec!["not-a-target"],
            vec!["x86_64-apple-darwin", "x86_64-apple-darwin"],
            vec!["x86_64-apple-darwin", "aarch64-apple-darwin"],
        ] {
            let mut altered = plan.clone();
            altered.dependent_kits = targets.into_iter().map(String::from).collect();
            assert!(altered.confirmation().is_err());
            assert!(altered.digest().is_err());
        }
        let mut altered = plan.clone();
        altered.dependent_kits = vec!["aarch64-apple-darwin".into()];
        assert_ne!(altered.digest()?, plan.plan_hash);
        altered.input = Input::ClearHistory;
        assert!(altered.digest().is_err());
        let mut forged = plan.clone();
        forged.files.clear();
        assert!(forged.confirmation().is_err());
        forged.destination = "VAULT/.reliquary/staging/remove-engine-../outside".into();
        assert!(forged.confirmation().is_err());
        for (typed, error) in [
            (None, Fault::Restricted),
            (Some(signer.as_str()), Fault::Invalid),
            (Some("v1.2.4"), Fault::Invalid),
        ] {
            let denied = remove(false)?;
            let hash = denied.plan().plan_hash.clone();
            assert_eq!(
                denied.approve_typed(&hash, typed, |_| {}).err(),
                Some(error)
            );
        }
        let state = Directory::absolute(&root.join("vault/.reliquary/state"))?;
        state.put_new(
            "00000000-0000-4000-8000-000000000001.json",
            br#"{"runtime":"v1.2.3","outcome":"generated text"}"#,
        )?;
        assert_eq!(
            stale
                .approve_typed(&plan.plan_hash, Some(VERSION), |_| {})
                .err(),
            Some(Fault::EngineRetained)
        );
        assert!(matches!(remove(false), Err(Fault::EngineRetained)));
        let approved = remove(true)?;
        assert!(matches!(
            approved.plan().input,
            Input::RemoveEngine {
                release_retention: true,
                ..
            }
        ));
        let hash = approved.plan().plan_hash.clone();
        approved.approve_typed(&hash, Some(VERSION), |_| {})?;
        assert!(!root.join("vault/engines/llama.cpp").join(VERSION).exists());
        assert!(desktop()?.catalogue()?.engine_recovery.is_empty());
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engine_removal_and_cli_confirm_only_signed_empty_cleanup() -> Result<()> {
        for desktop_approval in [true, false] {
            let (root, signer) = installed_engine()?;
            let desktop = || Context::desktop(root.join("private"), root.join("vault"));
            let remove =
                || DesktopReview::remove_engine(desktop()?, VERSION.into(), KEY.into(), false);
            let mut cli = Context::new(root.join("private"), root.join("vault"), true)?;
            let input = cli.select_engine_removal(VERSION.into(), KEY.into(), false)?;
            let v = cli.open()?;
            let home = cli.local(false)?.ok_or(Fault::Storage)?;
            let mut c = cli.catalogue()?;
            let verified = cli.runtime_repair(
                &Input::RepairEngine {
                    version: VERSION.into(),
                    signer: signer.clone(),
                    recovery_sha256: None,
                },
                &c,
                None,
            )?;
            let mut target = disk::RuntimeRemoval::capture(&v, &home, VERSION)?;
            target.selection(&verified.root, &verified.protected)?;
            let id = Uuid::now_v7();
            let ticket = target.ticket(&v, id, &signer, &home.identity_key(false)?)?;
            c.engine_removals
                .entry(v.id.to_string())
                .or_default()
                .insert(VERSION.into(), ticket);
            persist_catalogue(&home, &c)?;
            let original = remove()?;
            assert!(!original.plan().files.is_empty());
            let destination = format!(".reliquary/staging/remove-engine-{id}");
            let staged = root.join("vault").join(&destination);
            std::fs::rename(root.join("vault/engines/llama.cpp").join(VERSION), &staged)
                .map_err(|_| Fault::Storage)?;
            let partial = remove()?;
            assert_eq!(partial.plan().destination, format!("VAULT/{destination}"));
            assert_eq!(partial.plan().files, original.plan().files);
            std::fs::remove_dir_all(staged).map_err(|_| Fault::Storage)?;
            let hash = partial.plan().plan_hash.clone();
            assert_eq!(
                partial.approve_typed(&hash, Some(VERSION), |_| {}).err(),
                Some(Fault::Changed)
            );
            let review = remove()?;
            let plan = cli.plan(input.clone())?;
            for p in [review.plan(), &plan] {
                assert!(p.files.is_empty());
                assert_eq!(p.confirmation()?, VERSION);
            }
            if desktop_approval {
                let hash = review.plan().plan_hash.clone();
                review.approve_typed(&hash, Some(VERSION), |_| {})?;
            } else {
                cli.apply(&input, &plan, Approval::permanent(&plan, VERSION)?, |_| {})?;
            }
            let after = cli.catalogue()?;
            assert!(after.engine_removals.is_empty() && after.engine_recovery.is_empty());
            std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)?;
        }
        Ok(())
    }

    #[test]
    fn desktop_engine_cache_requires_eligible_signed_target_and_network_isolation() -> Result<()> {
        let (root, _) = installed_engine()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let cache = |cx, name: &str, clear, finish| {
            DesktopReview::cache_engine(cx, VERSION.into(), name.into(), KEY.into(), clear, finish)
        };
        let mut cli = Context::new(root.join("private"), root.join("vault"), true)?;
        let input =
            cli.select_engine_cache(VERSION.into(), TARGET.into(), KEY.into(), false, false)?;
        assert!(matches!(
            desktop()?.plan(input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(matches!(
            DesktopReview::prepare(desktop()?, input.clone()),
            Err(Fault::Restricted)
        ));
        assert!(
            desktop()?
                .select_engine_cache(VERSION.into(), TARGET.into(), KEY.into(), false, false)
                .is_err()
        );
        assert!(matches!(
            cache(cli, TARGET, false, false),
            Err(Fault::Restricted)
        ));
        let mut online = desktop()?;
        online.offline = false;
        assert!(matches!(
            cache(online, TARGET, false, false),
            Err(Fault::Restricted)
        ));
        for name in ["", "MACOS-ARM64-METAL", "../macos-arm64-metal", "unknown"] {
            assert!(matches!(
                cache(desktop()?, name, false, false),
                Err(Fault::Invalid)
            ));
        }
        assert!(matches!(
            cache(desktop()?, TARGET, false, true),
            Err(Fault::Invalid)
        ));
        // The signed inert fixture is not a runnable Mach-O image. Both
        // callers must reject it before any private copy or cleanup.
        assert!(matches!(
            cache(desktop()?, TARGET, false, false),
            Err(Fault::Unsupported)
        ));
        assert!(matches!(
            cache(desktop()?, TARGET, true, true),
            Err(Fault::Unsupported)
        ));
        let key = records::digest(b"cache approval test");
        let mut p = desktop()?.plan(Input::Register)?;
        p.input = input;
        p.destination = format!("RELIQUARY_HOME/engine-cache-{key}");
        p.effect = Effect::Costly;
        p.copy_bytes = 0;
        p.peak_bytes = 0;
        p.files = ["engine.json", "engine.json.sig", "payload/license"]
            .map(|path| Selection {
                path: path.into(),
                size: 1,
                sha256: key.clone(),
            })
            .to_vec();
        let Input::CacheEngine { signer, .. } = p.input.clone() else {
            return Err(Fault::Invalid);
        };
        assert!(Approval::desktop(&p).is_err());
        assert!(Approval::desktop_engine(&p, None).is_err());
        assert!(Approval::desktop_engine(&p, Some(KEY)).is_err());
        Approval::desktop_engine(&p, Some(&signer))?;
        p.effect = Effect::Permanent;
        p.permanent = true;
        if let Input::CacheEngine { clear, .. } = &mut p.input {
            *clear = true;
        }
        assert!(Approval::desktop_engine(&p, Some(&signer)).is_err());
        assert!(Approval::permanent(&p, &signer).is_err());
        Approval::permanent(&p, &p.plan_id)?;
        p.files.clear();
        for caller in ["cli", "desktop"] {
            p.caller = caller.into();
            let mut finish = p.clone();
            assert!(finish.confirmation().is_err());
            if let Input::CacheEngine { finish_removal, .. } = &mut finish.input {
                *finish_removal = true;
            }
            assert!(finish.confirmation().is_err());
            finish.destination = format!("RELIQUARY_HOME/.removing-engine-cache-{key}");
            assert_eq!(finish.confirmation()?, finish.plan_id);
            finish.destination.push_str("/other");
            assert!(finish.confirmation().is_err());
        }
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }
}
