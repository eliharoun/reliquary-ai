//! Shared signed runtime inventory rules. No storage or execution grants.
use super::*;
use crate::release::{Asset, hex, stable_tag};
use PortableError::{Authentication, Payload};
use serde::Deserialize;

#[derive(Debug, PartialEq, Eq)]
pub enum PortableError {
    Authentication,
    Payload,
}

/// Authenticated expectations. Engine paths are relative to payload/.
/// The source entry identifies the compressed archive, not extracted files.
#[derive(Debug, PartialEq, Eq)]
pub struct PortableManifest {
    pub commit: String,
    pub manifest_sha256: String,
    pub files: BTreeMap<String, (u64, String)>,
    pub publisher_digest: bool,
    /// Minimum version declared by a signed target. Sources have no platform.
    pub minimum_os: Option<String>,
}

pub(super) fn authenticated<T: serde::de::DeserializeOwned>(
    key: &str,
    raw: &[u8],
    sig: &[u8],
) -> Result<T, PortableError> {
    records::authenticate_runtime(key, raw, sig).map_err(|_| Authentication)?;
    serde_json::from_value(records::parse(raw).map_err(|_| Payload)?).map_err(|_| Payload)
}

/// Authenticate the inventory only. The caller must verify exact tree
/// membership, every payload byte and the snapshot's continued validity.
pub fn verify_portable_engine(
    version: &str,
    target: &str,
    key: &str,
    raw: &[u8],
    sig: &[u8],
) -> Result<PortableManifest, PortableError> {
    let manifest: Manifest = authenticated(key, raw, sig)?;
    manifest.inventory(version, target)?;
    Ok(manifest.portable(raw))
}

/// Authenticate the source inventory and stream the exact tar.gz through
/// its signed member list. No member is extracted or executed.
pub fn verify_portable_source(
    version: &str,
    key: &str,
    raw: &[u8],
    sig: &[u8],
    archive: impl Read,
) -> Result<PortableManifest, PortableError> {
    let source: Source = authenticated(key, raw, sig)?;
    let inv = source.inventory(version)?;
    source.audit_archive(&inv, archive, None)?;
    Ok(PortableManifest {
        commit: source.commit,
        manifest_sha256: records::digest(raw),
        publisher_digest: source.publisher_sha256.is_some(),
        minimum_os: None,
        files: BTreeMap::from([(NAME.into(), (source.asset_bytes, source.asset_sha256))]),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub(super) version: u8,
    pub(super) release: String,
    pub(super) commit: String,
    pub(super) target: String,
    pub(super) minimum_os: String,
    pub(super) asset: String,
    pub(super) asset_bytes: u64,
    pub(super) asset_sha256: String,
    pub(super) publisher_sha256: Option<String>,
    pub(super) files: Vec<File>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct File {
    pub(super) path: String,
    pub(super) role: Role,
    pub(super) size: u64,
    pub(super) sha256: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
    Server,
    Cli,
    Quantizer,
    Library,
    Notice,
}
impl Manifest {
    pub(super) fn portable(&self, raw: &[u8]) -> PortableManifest {
        PortableManifest {
            commit: self.commit.clone(),
            manifest_sha256: records::digest(raw),
            publisher_digest: self.publisher_sha256.is_some(),
            minimum_os: Some(self.minimum_os.clone()),
            files: self
                .files
                .iter()
                .map(|entry| (entry.path.clone(), (entry.size, entry.sha256.clone())))
                .collect(),
        }
    }

    pub(super) fn inventory(
        &self,
        version: &str,
        target: &str,
    ) -> Result<Inventory, PortableError> {
        if self.version != 1
            || self.release != version
            || self.target != target
            || !crate::release::matches_asset(version, target, &self.asset)
            || !crate::release::hex(&self.commit, 40)
            || !crate::release::hex(&self.asset_sha256, 64)
            || self.asset_bytes == 0
            || self.asset_bytes > 8 << 30
            || self
                .publisher_sha256
                .as_ref()
                .is_some_and(|s| s != &self.asset_sha256)
            || self.minimum_os.len() > 32
            || self.minimum_os.split('.').count() > 4
            || !self
                .minimum_os
                .split('.')
                .all(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok())
            || self.files.is_empty()
            || self.files.len() > 4096
        {
            return Err(Payload);
        }
        let windows = target.starts_with("windows-");
        let server_name = if windows {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let cli_name = if windows {
            "llama-cli.exe"
        } else {
            "llama-cli"
        };
        let mut inv = Inventory::default();
        let companion = target.ends_with("-cudart");
        let mut runtime = false;
        let mut servers = 0;
        let mut notices = 0;
        let quantizer_name = if windows {
            "llama-quantize.exe"
        } else {
            "llama-quantize"
        };
        let mut quantizer = false;
        let mut cli = false;
        for item in &self.files {
            if item.size == 0 {
                return Err(Payload);
            }
            let leaf = item.path.rsplit('/').next().ok_or(Payload)?;
            let kind = match item.role {
                Role::Server if leaf == server_name => {
                    servers += 1;
                    Kind::Executable
                }
                Role::Cli if !cli && leaf == cli_name => {
                    cli = true;
                    Kind::Executable
                }
                Role::Quantizer if !quantizer && leaf == quantizer_name && !companion => {
                    quantizer = true;
                    Kind::Executable
                }
                Role::Library if library(leaf, target) => {
                    runtime |= if windows {
                        leaf.eq_ignore_ascii_case("cudart64_13.dll")
                    } else {
                        leaf == "libcudart.so.13" || leaf.starts_with("libcudart.so.13.")
                    };
                    Kind::File
                }
                Role::Notice
                    if ["LICENSE", "NOTICE", "COPYING", "LICENCE"]
                        .iter()
                        .any(|v| leaf.to_ascii_uppercase().starts_with(v))
                        && !library(leaf, target) =>
                {
                    notices += 1;
                    Kind::File
                }
                _ => return Err(Payload),
            };
            inv.add_signed_member(
                &item.path,
                kind,
                item.size,
                &item.sha256,
                matches!(item.role, Role::Quantizer),
            )
            .map_err(|_| Payload)?;
        }
        if notices == 0
            || if companion {
                servers != 0 || cli || !runtime
            } else {
                servers != 1
            }
        {
            return Err(Payload);
        }
        Ok(inv)
    }
}
pub(super) fn library(name: &str, target: &str) -> bool {
    if target.starts_with("windows-") {
        return name.to_ascii_lowercase().ends_with(".dll");
    }
    if target.starts_with("macos-") {
        return name.ends_with(".dylib");
    }
    name.ends_with(".so")
        || name.rsplit_once(".so.").is_some_and(|(_, v)| {
            v.split('.')
                .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
}

pub(super) const NAME: &str = "source.tar.gz";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub(super) version: u8,
    pub(super) release: String,
    pub(super) commit: String,
    pub(super) asset: String,
    pub(super) asset_bytes: u64,
    pub(super) asset_sha256: String,
    pub(super) publisher_sha256: Option<String>,
    pub(super) files: Vec<Member>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Member {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) sha256: String,
}
impl Source {
    pub(super) fn inventory(&self, version: &str) -> Result<Inventory, PortableError> {
        if self.version != 1
            || self.release != version
            || !stable_tag(version)
            || !hex(&self.commit, 40)
            || self.asset != NAME
            || !hex(&self.asset_sha256, 64)
            || self.asset_bytes == 0
            || self.asset_bytes > 8 << 30
            || self
                .publisher_sha256
                .as_ref()
                .is_some_and(|v| v != &self.asset_sha256)
            || self.files.len() > 4096
        {
            return Err(Payload);
        }
        let mut inv = Inventory::default();
        let prefix = format!("llama.cpp-{}/", self.commit);
        for item in &self.files {
            if !item.path.starts_with(&prefix) {
                return Err(Payload);
            }
            inv.add_hashed(&item.path, Kind::File, item.size, &item.sha256)
                .map_err(|_| Payload)?;
        }
        for required in ["LICENSE", "convert_hf_to_gguf.py"] {
            if inv
                .files
                .get(&format!("{prefix}{required}"))
                .is_none_or(|size| *size == 0)
            {
                return Err(Payload);
            }
        }
        Ok(inv)
    }
    pub(super) fn audit_archive(
        &self,
        inv: &Inventory,
        file: impl Read,
        collect: Option<&mut BTreeMap<String, Vec<u8>>>,
    ) -> Result<(), PortableError> {
        let asset = Asset {
            name: self.asset.clone(),
            size: self.asset_bytes,
            digest: self
                .publisher_sha256
                .as_ref()
                .map(|v| format!("sha256:{v}")),
            browser_download_url: String::new(),
        };
        let report = if let Some(requirements) = collect {
            let prefix = format!("llama.cpp-{}/requirements/", self.commit);
            let mut remaining = 1usize << 20;
            inv.stream_tar_gz(&asset, file, |path, data| {
                if let Some(name) = path.strip_prefix(&prefix)
                    && !name.contains('/')
                    && name.ends_with(".txt")
                {
                    remaining = remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
                    if !requirements.contains_key(name) && requirements.len() >= 128 {
                        return Err(Error::Limit);
                    }
                    let dst = requirements.entry(name.into()).or_default();
                    if dst.len().saturating_add(data.len()) > 65536 {
                        return Err(Error::Limit);
                    }
                    dst.extend_from_slice(data);
                }
                Ok(())
            })
        } else {
            inv.audit_tar_gz(&asset, file)
        }
        .map_err(|_| Payload)?;
        if report.sha256 != self.asset_sha256 {
            return Err(Payload);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "ed25519:rpiELS7o7vDCYbcic0caIWZD51vd/p6rpl64r3lPjjc=";
    const VERSION: &str = "v1.2.3";
    const TARGET: &str = "windows-x64-cpu";
    const ENGINE: &[u8] = include_bytes!("stored/stage/zip.json");
    const SIGNATURE: &[u8] = include_bytes!("stored/source/zip.sig");
    const SOURCE: &[u8] = include_bytes!("stored/source/source.json");
    const ARCHIVE: &[u8] = include_bytes!("stored/source/source.tar.gz");
    const SOURCE_SIG: &[u8] = include_bytes!("stored/source/source.json.sig");

    #[test]
    fn portable_engine_binds_signer_release_and_target() -> Result<(), PortableError> {
        let verified = verify_portable_engine(VERSION, TARGET, KEY, ENGINE, SIGNATURE)?;
        assert_eq!(verified.commit, "a".repeat(40));
        assert_eq!(verified.manifest_sha256, records::digest(ENGINE));
        assert!(verified.publisher_digest);
        assert_eq!(verified.minimum_os.as_deref(), Some("13.3"));
        assert_eq!(verified.files.len(), 2);
        assert_eq!(
            verified.files.get("bin/llama-server.exe"),
            Some(&(
                79800,
                "6df632aca7526a4ad5a3e98dba10199c456c10c2414fc148a2864a29b2d69929".into()
            ))
        );
        for (version, target) in [(VERSION, "windows-arm64-cpu"), ("v1.2.4", TARGET)] {
            assert_eq!(
                verify_portable_engine(version, target, KEY, ENGINE, SIGNATURE),
                Err(Payload)
            );
        }
        for (raw, sig) in [
            (ENGINE, SOURCE_SIG),
            (ENGINE, include_bytes!("stored/stage/zip.sig").as_slice()),
            (SOURCE, SIGNATURE),
        ] {
            assert_eq!(
                verify_portable_engine(VERSION, TARGET, KEY, raw, sig),
                Err(Authentication)
            );
        }
        assert_eq!(
            verify_portable_engine(VERSION, TARGET, KEY, SOURCE, SOURCE_SIG),
            Err(Payload)
        );
        Ok(())
    }

    #[test]
    fn portable_source_authenticates_then_checks_exact_stream() -> Result<(), PortableError> {
        let verify =
            |archive: &[u8]| verify_portable_source(VERSION, KEY, SOURCE, SOURCE_SIG, archive);
        let verified = verify(ARCHIVE)?;
        assert_eq!(verified.commit, "a".repeat(40));
        assert_eq!(verified.manifest_sha256, records::digest(SOURCE));
        assert!(!verified.publisher_digest);
        assert!(verified.minimum_os.is_none());
        assert_eq!(
            verified.files,
            BTreeMap::from([(
                NAME.into(),
                (ARCHIVE.len() as u64, records::digest(ARCHIVE))
            )])
        );
        let mut changed = ARCHIVE.to_vec();
        // Alter gzip's timestamp only: same expanded members, wrong compressed bytes.
        *changed.get_mut(4).ok_or(Payload)? ^= 1;
        assert_eq!(verify(&changed), Err(Payload));
        let mut extra = ARCHIVE.to_vec();
        extra.push(0);
        assert_eq!(verify(&extra), Err(Payload));
        let mut truncated = ARCHIVE.to_vec();
        truncated.pop();
        assert_eq!(verify(&truncated), Err(Payload));
        let mut input = ARCHIVE;
        assert_eq!(
            verify_portable_source(VERSION, KEY, SOURCE, SIGNATURE, &mut input),
            Err(Authentication)
        );
        assert_eq!(
            verify_portable_source("v1.2.4", KEY, SOURCE, SOURCE_SIG, &mut input),
            Err(Payload)
        );
        assert_eq!(input, ARCHIVE);
        Ok(())
    }
}
