//! Static inventory only. A signature check neither pins a binary nor allows a launch.
use super::*;
use serde_json::Value;

// Bound each list of releases before opening or verifying their archives.
pub(in crate::local) const ENGINE_LIMIT: usize = 128;

impl Context {
    pub fn desktop_engines(mut self, check: bool, verify_key: Option<&str>) -> Result<Value> {
        if !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        if check {
            if !cfg!(feature = "https")
                || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
            {
                return Err(Fault::Offline);
            }
            // Consume this context so a metadata check cannot enable later transfers.
            self.offline = false;
        }
        let profile = Profile::capture(&self)?;
        let binding = profile.binding(&self)?;
        let mut report = self.engines(check, verify_key)?;
        redact(&mut report)?;
        profile.verify(&self, &binding)?;
        Ok(report)
    }
}

// All remaining strings are validated target IDs, tags, digests, fixed status
// codes or official archive names. Fail closed on paths, URLs and control text.
fn redact(value: &mut Value) -> Result<()> {
    match value {
        Value::Object(fields) => {
            fields.remove("cache_key");
            fields.remove("candidates");
            fields.values_mut().try_for_each(redact)
        }
        Value::Array(rows) => rows.iter_mut().try_for_each(redact),
        Value::String(s)
            if s.len() > 255
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) =>
        {
            Err(Fault::Damage)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn desktop_engines_verify_without_creating_cache_or_exposing_its_key() -> Result<()> {
        const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
        macro_rules! fixture {
            ($file:literal) => {
                include_bytes!(concat!("../../../../rlq-engine/src/archive/stored/", $file))
            };
        }
        let root = desktop_fixture()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let vault = desktop()?.open()?;
        let version = "v1.2.3";
        let target = "macos-arm64-metal";
        let dir = vault
            .root
            .mkdir("engines")?
            .mkdir("llama.cpp")?
            .mkdir(version)?;
        let input = Directory::absolute(&root)?.mkdir("input")?;
        input.put_new("engine.json", fixture!("stage/tar.json"))?;
        input.put_new("engine.json.sig", fixture!("source/tar.sig"))?;
        input.put_new(
            "llama-v1.2.3-bin-macos-arm64.tar.gz",
            fixture!("stage/tar.bin"),
        )?;
        let staged = rlq_engine::archive::stored::StagePlan::review(
            &input,
            &vault.staging,
            version,
            target,
            KEY,
        )
        .and_then(|p| p.stage())
        .map_err(|_| Fault::Damage)?;
        vault
            .staging
            .promote(&staged.name, staged.directory.identity(), &dir, target)?;
        let local = Directory::absolute(&root.join("private"))?;
        let before = local.entries()?;
        let report = desktop()?.desktop_engines(false, Some(KEY))?;
        let entry = report
            .pointer("/engine_versions/0/inventories/0")
            .ok_or(Fault::Damage)?;
        assert_eq!(entry.get("target"), Some(&json!(target)));
        assert_eq!(entry.get("recovery_verified"), Some(&json!(true)));
        assert_eq!(entry.get("execution"), Some(&json!(false)));
        assert_eq!(entry.get("cache_present"), Some(&json!(false)));
        assert!(entry.get("cache_key").is_none());
        assert_eq!(local.entries()?, before);
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engines_reject_overflow_instead_of_truncating() -> Result<()> {
        let root = desktop_fixture()?;
        let versions = Directory::absolute(&root.join("vault"))?
            .mkdir("engines")?
            .mkdir("llama.cpp")?;
        for i in 0..=ENGINE_LIMIT {
            versions.mkdir(&format!("v1.0.{i}"))?;
        }
        let cx = Context::desktop(root.join("private"), root.join("vault"))?;
        assert_eq!(cx.desktop_engines(false, None), Err(Fault::Damage));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engines_are_offline_by_default_and_require_a_scoped_request() -> Result<()> {
        let root = desktop_fixture()?;
        let desktop = || Context::desktop(root.join("private"), root.join("vault"));
        let cli = Context::new(root.join("private"), root.join("vault"), true)?;
        assert_eq!(cli.desktop_engines(false, None), Err(Fault::Restricted));
        let mut online = desktop()?;
        online.offline = false;
        assert_eq!(online.desktop_engines(true, None), Err(Fault::Restricted));
        assert_eq!(
            desktop()?.desktop_engines(false, Some("invalid")),
            Err(Fault::UnknownIdentity)
        );
        assert_eq!(
            desktop()?.desktop_engines(false, None)?,
            json!({
                "engine_versions":[], "conversion_kits":[], "pending_removals":[], "checked_online":false
            })
        );
        if !cfg!(feature = "https")
            || std::env::var_os("RELIQUARY_OFFLINE").is_some_and(|v| v == "1")
        {
            assert_eq!(desktop()?.desktop_engines(true, None), Err(Fault::Offline));
        }
        let versions = Directory::absolute(&root.join("vault"))?
            .mkdir("engines")?
            .mkdir("llama.cpp")?;
        let tag = versions.mkdir("v1.2.3")?;
        tag.mkdir("macos-arm64-metal")?;
        let report = desktop()?.desktop_engines(false, None)?;
        assert_eq!(
            report.pointer("/engine_versions/0/directories"),
            Some(&json!(["macos-arm64-metal"]))
        );
        assert_eq!(
            report.pointer("/engine_versions/0/verified"),
            Some(&json!(false))
        );
        tag.mkdir("private-sentinel")?;
        assert_eq!(desktop()?.desktop_engines(false, None), Err(Fault::Damage));
        std::fs::remove_dir_all(root).map_err(|_| Fault::Storage)
    }

    #[test]
    fn desktop_engines_redact_private_and_download_fields() -> Result<()> {
        let mut report = json!({
            "engine_versions":[{"version":"v1.2.3","inventories":[{
                "cache_key":"private-sentinel","cache_present":true,"target":"macos-arm64-metal"
            }]}],
            "latest":{"standard":{"complete":true,"candidates":[["id",{"browser_download_url":"https://invalid.test"}]]},
                "extended":{"complete":false,"candidates":[]}}
        });
        redact(&mut report)?;
        assert_eq!(
            report,
            json!({
                "engine_versions":[{"version":"v1.2.3","inventories":[{
                    "cache_present":true,"target":"macos-arm64-metal"
                }]}],
                "latest":{"standard":{"complete":true},"extended":{"complete":false}}
            })
        );
        for value in ["/private/path", "https://invalid.test", "unsafe\nname"] {
            assert_eq!(redact(&mut json!({"field":value})), Err(Fault::Damage));
        }
        Ok(())
    }
}
