use serde::{Deserialize, Serialize};

pub mod adapter;

#[derive(Clone, Copy)]
pub(crate) enum ServerArgument {
    None,
    Value,
    Fixed(&'static str),
}

/// Keep the watcher and offline review aligned on flag order and values.
pub(crate) const SERVER_OPTIONS: [(&str, ServerArgument); 9] = {
    use ServerArgument::{Fixed, None, Value};
    [
        ("--model", Value),
        ("--host", Value),
        ("--cors-origins", Fixed("localhost")),
        ("--offline", None),
        ("--no-ui", None),
        ("--fit", Fixed("on")),
        ("--ctx-size", Value),
        ("--alias", Value),
        ("--api-key-file", Value),
    ]
};

const BASE: &str = "https://github.com/ggml-org/llama.cpp/releases/download";
pub const STANDARD: &[(&str, &str)] = &[
    ("windows-x64-cpu", "win-cpu-x64.zip"),
    ("windows-x64-vulkan", "win-vulkan-x64.zip"),
    ("macos-arm64-metal", "macos-arm64.tar.gz"),
    ("linux-x64-cpu", "ubuntu-x64.tar.gz"),
    ("linux-x64-vulkan", "ubuntu-vulkan-x64.tar.gz"),
];
pub const EXTRA: &[(&str, &str)] = &[
    ("linux-arm64-cpu", "ubuntu-arm64.tar.gz"),
    ("linux-arm64-vulkan", "ubuntu-vulkan-arm64.tar.gz"),
    ("windows-arm64-cpu", "win-cpu-arm64.zip"),
    ("windows-arm64-vulkan", "win-vulkan-arm64.zip"),
    ("linux-x64-cuda", "ubuntu-cuda-13.5-x64.tar.gz"),
    ("linux-x64-cudart", "runtime:ubuntu-cuda-13.5-x64.tar.gz"),
    ("windows-x64-cuda", "win-cuda-13.5-x64.zip"),
    ("windows-x64-cudart", "runtime:win-cuda-13.5-x64.zip"),
    ("linux-arm64-cuda", "ubuntu-cuda-13.5-arm64.tar.gz"),
    (
        "linux-arm64-cudart",
        "runtime:ubuntu-cuda-13.5-arm64.tar.gz",
    ),
    ("windows-arm64-cuda", "win-cuda-13.5-arm64.zip"),
    ("windows-arm64-cudart", "runtime:win-cuda-13.5-arm64.zip"),
];

fn asset_name(tag: &str, suffix: &str) -> String {
    match suffix.strip_prefix("runtime:") {
        Some(s) if s.starts_with("win-") => format!("cudart-llama-bin-{s}"),
        Some(s) => format!("cudart-llama-{tag}-bin-{s}"),
        None => format!("llama-{tag}-bin-{suffix}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Unstable,
    Ambiguous,
    Missing,
}
#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub target_commitish: String,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub digest: Option<String>,
    pub browser_download_url: String,
}
pub(crate) fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
pub(crate) fn matches_asset(tag: &str, target: &str, name: &str) -> bool {
    stable_tag(tag)
        && STANDARD
            .iter()
            .chain(EXTRA)
            .any(|(id, suffix)| *id == target && asset_name(tag, suffix) == name)
}
pub fn stable_tag(tag: &str) -> bool {
    let Some(v) = tag.strip_prefix('v') else {
        return false;
    };
    v.split('.').count() == 3
        && v.split('.')
            .all(|s| s.parse::<u32>().is_ok_and(|n| n.to_string() == s))
}
#[derive(Serialize)]
pub struct Inventory<'a> {
    pub complete: bool,
    pub missing: Vec<&'static str>,
    pub without_digest: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<(&'static str, &'a Asset)>,
    #[serde(skip)]
    tag: &'a str,
    #[serde(skip)]
    observed: Vec<(&'static str, &'a Asset)>,
}

impl Inventory<'_> {
    /// Compare an existing signed record even if other targets are absent.
    /// Never expose a partial candidate or a download URL through this path.
    pub fn compare_record(
        &self,
        target: &str,
        name: &str,
        bytes: u64,
        sha256: &str,
    ) -> Result<Comparison, Error> {
        if !matches_asset(self.tag, target, name)
            || !hex(sha256, 64)
            || bytes == 0
            || bytes > 8 << 30
        {
            return Err(Error::Invalid);
        }
        let Some((_, asset)) = self.observed.iter().find(|(id, _)| *id == target) else {
            return if self.missing.contains(&target) {
                Ok(Comparison::Unlisted)
            } else {
                Err(Error::Invalid)
            };
        };
        if asset.name != name || asset.size != bytes {
            return Err(Error::Invalid);
        }
        match &asset.digest {
            Some(value) if value.strip_prefix("sha256:") == Some(sha256) => {
                Ok(Comparison::Sha256Matched)
            }
            Some(_) => Err(Error::Invalid),
            None => Ok(Comparison::NoDigest),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Sha256Matched,
    NoDigest,
    Unlisted,
}

impl Release {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > 4 << 20 {
            return Err(Error::Invalid);
        }
        let data = rlq_vault::records::parse(bytes).map_err(|_| Error::Invalid)?;
        serde_json::from_value(data).map_err(|_| Error::Invalid)
    }
    /// Resolve a candidate from the official latest endpoint. These names
    /// convey no executable trust or minimum OS proof.
    pub fn plan(&self, all: bool) -> Result<Vec<(&'static str, &Asset)>, Error> {
        let inventory = self.inventory(all)?;
        if !inventory.complete {
            return Err(Error::Missing);
        }
        Ok(inventory.candidates)
    }

    pub fn inventory(&self, all: bool) -> Result<Inventory<'_>, Error> {
        if self.prerelease || self.draft || !stable_tag(&self.tag_name) {
            return Err(Error::Unstable);
        }
        if !hex(&self.target_commitish, 40) || self.assets.len() > 512 {
            return Err(Error::Invalid);
        }
        let mut candidates = Vec::new();
        let mut missing = Vec::new();
        let mut without_digest = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        for a in &self.assets {
            if !a.name.is_ascii() || !rlq_vault::paths::component(&a.name) {
                return Err(Error::Invalid);
            }
            if !names.insert(a.name.to_ascii_lowercase()) {
                return Err(Error::Ambiguous);
            }
        }
        for &(target, suffix) in STANDARD.iter().chain(if all { EXTRA } else { &[] }) {
            let name = asset_name(&self.tag_name, suffix);
            let Some(item) = self.assets.iter().find(|a| a.name == name) else {
                missing.push(target);
                continue;
            };
            if item.size == 0
                || item.size > 8 << 30
                || item.browser_download_url != format!("{BASE}/{}/{name}", self.tag_name)
                || item
                    .digest
                    .as_deref()
                    .is_some_and(|d| !d.strip_prefix("sha256:").is_some_and(|h| hex(h, 64)))
            {
                return Err(Error::Invalid);
            }
            if item.digest.is_none() {
                without_digest.push(target);
            }
            candidates.push((target, item));
        }
        let complete = missing.is_empty();
        let observed = candidates;
        let candidates = if complete {
            observed.clone()
        } else {
            Vec::new()
        };
        Ok(Inventory {
            complete,
            tag: &self.tag_name,
            observed,
            missing,
            without_digest,
            candidates,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn f17_live_pointer_and_nightly_are_ineligible() -> Result<(), Error> {
        let raw = include_bytes!("../../../tests/contracts/llama-2026-12-25.json");
        let rows: Vec<Release> = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
        assert_eq!(rows.len(), 4);
        for row in rows {
            let expected = if row.prerelease {
                Error::Unstable
            } else {
                Error::Missing
            };
            assert_eq!(row.plan(false), Err(expected));
            assert_eq!(row.plan(true), Err(expected));
        }
        Ok(())
    }
    #[test]
    fn f17_exact_sets_only() -> Result<(), Error> {
        let mut r = Release {
            tag_name: "v2.1.3".into(),
            target_commitish: "a".repeat(40),
            prerelease: false,
            draft: false,
            assets: vec![],
        };
        for (_, suffix) in STANDARD.iter().chain(EXTRA) {
            let name = asset_name(&r.tag_name, suffix);
            r.assets.push(Asset {
                name: name.clone(),
                size: 1024,
                digest: Some(format!("sha256:{}", "f".repeat(64))),
                browser_download_url: format!("{BASE}/{}/{name}", r.tag_name),
            });
        }
        assert_eq!(r.plan(false)?.len(), 5);
        assert_eq!(r.plan(true)?.len(), STANDARD.len() + EXTRA.len());
        let first = r.assets.remove(0);
        r.assets.first_mut().ok_or(Error::Invalid)?.digest = None;
        let report = r.inventory(true)?;
        assert!(!report.complete);
        assert_eq!(report.missing, ["windows-x64-cpu"]);
        assert_eq!(report.without_digest, ["windows-x64-vulkan"]);
        assert!(report.candidates.is_empty());
        assert_eq!(r.plan(true), Err(Error::Missing));
        let last = r.assets.last_mut().ok_or(Error::Invalid)?;
        last.size = 0;
        assert_eq!(r.plan(true), Err(Error::Invalid));
        r.assets.last_mut().ok_or(Error::Invalid)?.size = 1024;
        r.assets.insert(0, first);
        assert!(r.inventory(false)?.complete);
        let a = r.assets.first().ok_or(Error::Invalid)?.clone();
        r.assets.push(a);
        assert_eq!(r.plan(false), Err(Error::Ambiguous));
        r.assets.pop();
        let a = r.assets.first_mut().ok_or(Error::Invalid)?;
        a.browser_download_url.push_str("?token=secret");
        assert_eq!(r.plan(false), Err(Error::Invalid));
        r.tag_name = "v2.1.3-rc1".into();
        assert_eq!(r.plan(false), Err(Error::Unstable));
        Ok(())
    }
}

/// Historical observation only. Never counts toward the current drill.
#[derive(Clone, Serialize, schemars::JsonSchema)]
pub struct PreviousGeneration {
    pub date: String,
    pub visible_tokens: u32,
    pub measured_millitokens_per_second: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_passed: Option<bool>,
}

/// Comparison with the application release pins, independent of local setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Qualification {
    Unqualified,
    Mismatch,
    Matched,
}

/// Independent application approvals for this exact release and host.
/// Readiness, user consent and live launch checks remain separate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Capabilities {
    pub chat: bool,
    pub comparison: bool,
    pub codex: bool,
    pub claude_code: bool,
}

/// Static evidence for the requested host only. This is never a launch token.
#[derive(Clone, Serialize, schemars::JsonSchema)]
pub struct Candidate {
    pub qualification: Qualification,
    pub capabilities: Capabilities,
    pub server_sha256: String,
    pub library_count: usize,
    pub required_library_count: usize,
    pub code_bytes: u64,
    pub session_peak_bytes: u64,
    pub local_space_sufficient: bool,
    pub version: String,
    pub commit: String,
    pub target: String,
    pub minimum_os: String,
    pub signer: String,
    pub manifest_sha256: String,
    pub source_manifest_sha256: String,
    pub pinned: bool,
    pub generated_text: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_generation: Option<PreviousGeneration>,
    pub cache_verified: bool,
    pub cache_copy_bytes: u64,
    pub cache_peak_bytes: u64,
    pub cache_space_sufficient: bool,
    pub loader_verified: bool,
    pub launch_authorized: bool,
}
