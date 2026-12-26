//! Compare only locally authenticated evidence with the public latest release.
//! Never send stored versions, target names, keys or observations upstream.
use super::{Fault, Result};
use rlq_engine::release::Release;
use serde_json::{Value, json};

/// Input is the just-verified internal inventory, never a caller-supplied report.
pub(super) fn compare<'a>(
    result: &mut Value,
    release: &'a Release,
) -> Result<rlq_engine::release::Inventory<'a>> {
    let extended = release.inventory(true).map_err(|_| Fault::Damage)?;
    let versions = result
        .get_mut("engine_versions")
        .and_then(Value::as_array_mut)
        .ok_or(Fault::Damage)?;
    for row in versions {
        if row.get("version").and_then(Value::as_str) != Some(&release.tag_name) {
            continue;
        }
        let check_commit = |record: &Value| {
            if record.get("commit").and_then(Value::as_str) != Some(&release.target_commitish) {
                return Err(Fault::EngineConflict);
            }
            Ok(())
        };
        if let Some(source) = row.get("source").filter(|s| !s.is_null()) {
            check_commit(source)?;
            row.as_object_mut()
                .ok_or(Fault::Damage)?
                .insert("source_commit_matched".into(), json!(true));
        }
        for item in row
            .get_mut("inventories")
            .and_then(Value::as_array_mut)
            .ok_or(Fault::Damage)?
        {
            check_commit(item)?;
            let field = |key: &str| item.get(key).and_then(Value::as_str).ok_or(Fault::Damage);
            let status = extended
                .compare_record(
                    field("target")?,
                    field("asset")?,
                    item.get("asset_bytes")
                        .and_then(Value::as_u64)
                        .ok_or(Fault::Damage)?,
                    field("asset_sha256")?,
                )
                .map_err(|_| Fault::EngineConflict)?;
            item.as_object_mut()
                .ok_or(Fault::Damage)?
                .insert("release_comparison".into(), json!(status));
        }
    }
    Ok(extended)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlq_engine::release::Asset;

    #[test]
    fn compare_signed_metadata_without_requiring_a_complete_bundle() -> Result<()> {
        let asset = "llama-v1.2.3-bin-macos-arm64.tar.gz";
        let mut release = Release {
            tag_name: "v1.2.3".into(),
            target_commitish: "a".repeat(40),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: asset.into(),
                size: 123,
                digest: Some(format!("sha256:{}", "b".repeat(64))),
                browser_download_url: format!(
                    "https://github.com/ggml-org/llama.cpp/releases/download/v1.2.3/{asset}"
                ),
            }],
        };
        let item = json!({"target":"macos-arm64-metal","asset":asset,"asset_bytes":123,
            "asset_sha256":"b".repeat(64),"commit":"a".repeat(40),"publisher_digest":false});
        let stored = json!({"engine_versions":[{"version":"v1.2.3","source":{"commit":"a".repeat(40)},"inventories":[item]}]});
        let path = "/engine_versions/0/inventories/0/release_comparison";
        let mut valid = stored.clone();
        let report = compare(&mut valid, &release)?;
        assert!(report.candidates.is_empty());
        assert!(!json!(report).to_string().contains("github.com"));
        assert_eq!(
            valid.pointer("/engine_versions/0/source_commit_matched"),
            Some(&json!(true))
        );
        let mut unchecked =
            json!({"engine_versions":[{"version":"v1.2.3","source":null,"inventories":[]}]});
        let before = unchecked.clone();
        compare(&mut unchecked, &release)?;
        assert_eq!(before, unchecked);
        assert_eq!(valid.pointer(path), Some(&json!("sha256_matched")));
        assert_eq!(
            valid.pointer("/engine_versions/0/inventories/0/publisher_digest"),
            Some(&json!(false))
        );
        assert!(!release.inventory(true).map_err(|_| Fault::Damage)?.complete);
        for (key, value) in [
            ("asset", json!("alternate")),
            ("asset_sha256", json!("c".repeat(64))),
            ("asset_bytes", json!(124)),
            ("commit", json!("f".repeat(40))),
            ("target", json!("windows-x64-cpu")),
        ] {
            let mut invalid = stored.clone();
            *invalid
                .pointer_mut(&format!("/engine_versions/0/inventories/0/{key}"))
                .ok_or(Fault::Invalid)? = value;
            assert!(matches!(
                compare(&mut invalid, &release),
                Err(Fault::EngineConflict)
            ));
        }
        let mut other = stored.clone();
        *other
            .pointer_mut("/engine_versions/0/version")
            .ok_or(Fault::Invalid)? = json!("v1.2.2");
        compare(&mut other, &release)?;
        assert!(other.pointer(path).is_none());
        let mut source = stored.clone();
        *source
            .pointer_mut("/engine_versions/0/source/commit")
            .ok_or(Fault::Invalid)? = json!("c".repeat(40));
        assert!(matches!(
            compare(&mut source, &release),
            Err(Fault::EngineConflict)
        ));
        release.assets.first_mut().ok_or(Fault::Invalid)?.digest = None;
        let mut unsigned = stored.clone();
        compare(&mut unsigned, &release)?;
        assert_eq!(unsigned.pointer(path), Some(&json!("no_digest")));
        release.assets.clear();
        let mut absent = stored;
        compare(&mut absent, &release)?;
        assert_eq!(absent.pointer(path), Some(&json!("unlisted")));
        Ok(())
    }
}
