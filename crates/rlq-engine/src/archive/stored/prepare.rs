//! Offline maintainer tooling. Observations cannot authorize installation or launch.
use super::*;
use crate::release::{self, Asset as Archive};
use serde_json::json;
use std::{io::Seek, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    release: String,
    commit: String,
    asset: String,
    asset_bytes: u64,
    asset_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    publisher_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum_os: Option<String>,
}

impl Review {
    fn parse(raw: &[u8]) -> Result<Self, Failure> {
        if raw.len() > 4096 {
            return Err(Payload);
        }
        let fields = records::parse(raw).map_err(|_| Payload)?;
        if fields
            .as_object()
            .ok_or(Payload)?
            .values()
            .any(|v| v.is_null())
        {
            return Err(Payload);
        }
        let r: Self = serde_json::from_value(fields).map_err(|_| Payload)?;
        if !release::stable_tag(&r.release)
            || !release::hex(&r.commit, 40)
            || !release::hex(&r.asset_sha256, 64)
            || r.asset_bytes == 0
            || r.asset_bytes > 8 << 30
            || r.publisher_sha256
                .as_ref()
                .is_some_and(|v| v != &r.asset_sha256)
        {
            return Err(Payload);
        }
        match (&r.target, &r.minimum_os) {
            (None, None) if r.asset == "source.tar.gz" => (),
            (Some(t), Some(_)) if release::matches_asset(&r.release, t, &r.asset) => (),
            _ => return Err(Payload),
        }
        Ok(r)
    }

    // The signed-manifest parser checks the final classification, including
    // platform-specific names, required notices and companion-only targets.
    fn role(&self, path: &str) -> Result<Option<&'static str>, Failure> {
        let Some(target) = &self.target else {
            return Ok(None);
        };
        let leaf = path.rsplit('/').next().ok_or(Payload)?;
        Ok(Some(match leaf {
            "llama-server" | "llama-server.exe" => "server",
            "llama-cli" | "llama-cli.exe" => "cli",
            "llama-quantize" | "llama-quantize.exe" => "quantizer",
            _ if library(leaf, target) => "library",
            _ => "notice",
        }))
    }

    fn build(&self, file: &mut std::fs::File) -> Result<Vec<u8>, Failure> {
        readback(&mut *file, self.asset_bytes, Some(&self.asset_sha256)).map_err(|_| Payload)?;
        file.rewind().map_err(|_| Payload)?;
        let asset = Archive {
            name: self.asset.clone(),
            size: self.asset_bytes,
            digest: self
                .publisher_sha256
                .as_ref()
                .map(|d| format!("sha256:{d}")),
            browser_download_url: String::new(),
        };
        let members = bundle::discover(&asset, &mut *file).map_err(|_| Payload)?;
        let mut observed = Inventory::default();
        for (path, size) in &members {
            let role = self.role(path)?;
            let executable = matches!(role, Some("cli" | "server" | "quantizer"));
            observed
                .insert_member(
                    path,
                    if executable {
                        Kind::Executable
                    } else {
                        Kind::File
                    },
                    *size,
                    (role == Some("quantizer")).then_some(path.as_str()),
                )
                .map_err(|_| Payload)?;
        }
        file.rewind().map_err(|_| Payload)?;
        let report = if asset.name.ends_with(".zip") {
            observed.audit_zip(&asset, file)
        } else {
            observed.audit_tar_gz(&asset, file)
        }
        .map_err(|_| Payload)?;
        if report.sha256 != self.asset_sha256 {
            return Err(Payload);
        }
        let mut files = Vec::new();
        for (path, size) in &members {
            let mut member =
                json!({"path":path,"size":size,"sha256":report.files.get(path).ok_or(Payload)?});
            if let Some(role) = self.role(path)? {
                member
                    .as_object_mut()
                    .ok_or(Payload)?
                    .insert("role".into(), json!(role));
            }
            files.push(member);
        }
        let mut doc = serde_json::to_value(self).map_err(|_| Payload)?;
        let fields = doc.as_object_mut().ok_or(Payload)?;
        fields.insert("version".into(), json!(1));
        fields.insert("files".into(), serde_json::Value::Array(files));
        let raw = serde_json::to_vec(&doc).map_err(|_| Payload)?;
        if raw.len() > 4 << 20 {
            return Err(Payload);
        }
        let verified = if let Some(target) = &self.target {
            let m: Manifest = serde_json::from_value(records::parse(&raw).map_err(|_| Payload)?)
                .map_err(|_| Payload)?;
            m.inventory(&self.release, target)?
        } else {
            source::validate_unsigned(&raw, &self.release)?
        };
        if verified.hashes != report.files || verified.programs != observed.programs {
            return Err(Payload);
        }
        Ok(raw)
    }
}

/// Emit unsigned review bytes only. The caller supplies the independent
/// release, revision, target and exact compressed byte count and SHA-256.
pub fn unsigned_inventory(path: &Path, request: &[u8]) -> Result<Vec<u8>, Failure> {
    prepare(path, Review::parse(request)?, || Ok(()))
}

fn prepare(
    path: &Path,
    review: Review,
    before_return: impl FnOnce() -> Result<(), Failure>,
) -> Result<Vec<u8>, Failure> {
    let root = Directory::absolute(path)?;
    let mut file = root.read(&review.asset)?;
    let stamp = Stamp::read(&file)?;
    if stamp.len != review.asset_bytes {
        return Err(Payload);
    }
    let raw = review.build(&mut file)?;
    before_return()?;
    let current = Directory::absolute(path)?;
    if current.identity() != root.identity()
        || Stamp::read(&file)? != stamp
        || Stamp::read(&current.read(&review.asset)?)? != stamp
    {
        return Err(Payload);
    }
    Ok(raw)
}

#[test]
fn identical_archive_or_parent_replacement_invalidates_review() -> Result<(), Failure> {
    let tmp = std::env::temp_dir().canonicalize().map_err(|_| Payload)?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| Payload)?;
    let leaf = records::digest(&nonce);
    let base = Directory::absolute(&tmp)?.mkdir(&leaf)?;
    let path = tmp.join(&leaf);
    let bytes = include_bytes!("source/source.tar.gz");
    let request = serde_json::to_vec(&json!({
        "release":"v1.2.3", "commit":"a".repeat(40), "asset":"source.tar.gz",
        "asset_bytes":bytes.len(), "asset_sha256":records::digest(bytes)
    }))
    .map_err(|_| Payload)?;
    for (name, swap_directory) in [("file", false), ("directory", true)] {
        let input = base.mkdir(name)?;
        input.put_new("source.tar.gz", bytes)?;
        let selected = path.join(name);
        let original = unsigned_inventory(&selected, &request)?;
        let mut changed = false;
        let result = prepare(&selected, Review::parse(&request)?, || {
            if swap_directory {
                std::fs::rename(&selected, path.join("old")).map_err(|_| Payload)?;
                base.mkdir(name)?.put_new("source.tar.gz", bytes)?;
            } else {
                std::fs::rename(selected.join("source.tar.gz"), selected.join("old"))
                    .map_err(|_| Payload)?;
                input.put_new("source.tar.gz", bytes)?;
            }
            changed = true;
            Ok(())
        });
        assert!(changed && result.is_err());
        assert_eq!(unsigned_inventory(&selected, &request)?, original);
    }
    std::fs::remove_dir_all(path).map_err(|_| Payload)
}
