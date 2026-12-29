//! A local install is an explicit decision about a signed bundle, never
//! permission to run a binary or to select a signer from the archive.
use super::*;
use rlq_engine::release::{EXTRA, STANDARD};

fn valid_selection(target: Option<&str>, all: bool) -> bool {
    target.is_none_or(|name| {
        !all && !name.ends_with("-cudart")
            && STANDARD.iter().chain(EXTRA).any(|(id, _)| *id == name)
    })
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

    #[test]
    fn desktop_engine_install_only_accepts_the_original_local_selection() -> Result<()> {
        let root = desktop_fixture()?;
        let source = root.join("bundle");
        let dir = Directory::absolute(&root)?.mkdir("bundle")?;
        dir.put_new("source.json", fixture!("source/source.json"))?;
        dir.put_new("source.json.sig", fixture!("source/source.json.sig"))?;
        dir.put_new("source.tar.gz", fixture!("source/source.tar.gz"))?;
        let target = dir.mkdir(TARGET)?;
        target.put_new("engine.json", fixture!("stage/tar.json"))?;
        target.put_new("engine.json.sig", fixture!("source/tar.sig"))?;
        target.put_new(ASSET, fixture!("stage/tar.bin"))?;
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
}
