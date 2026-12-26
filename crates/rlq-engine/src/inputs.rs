//! A serializable summary is never an input list for a server.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct InputSummary {
    pub context: u32,
    pub weight_files: usize,
    pub weight_bytes: u64,
    pub inputs_sha256: String,
    pub template_sha256: String,
}

#[cfg(unix)]
pub use unix::SelectedInputs;
#[cfg(unix)]
mod unix {
    use super::*;
    use crate::archive::stored::Asset;
    use rlq_vault::{
        disk::Check,
        fsx::{Directory, Failure},
        layout::{Generation, Vault},
        records,
    };
    use std::{io::ErrorKind, path::Path};

    pub struct SelectedInputs {
        pub(crate) generation: Generation,
        #[cfg(all(
            feature = "gateway-http",
            any(target_os = "linux", target_os = "macos")
        ))]
        pub(crate) binding: Option<(rlq_vault::disk::GenerationBinding, std::path::PathBuf)>,
        files: Vec<Asset>,
        alias: String,
        context: std::num::NonZeroU32,
    }

    fn settings(slug: &str, context: u64, limit: Option<u64>) -> Option<std::num::NonZeroU32> {
        if slug.is_empty()
            || slug.starts_with('-')
            || slug.len() > 64
            || !slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            || !rlq_vault::paths::component(slug)
            || limit.is_some_and(|n| context > n)
        {
            return None;
        }
        std::num::NonZeroU32::new(context.try_into().ok()?)
    }

    #[test]
    fn reject_ambiguous_alias_and_unsupported_context() {
        for slug in ["", "--host", "a,b", "x y", "..", "demo\n", "a/b"] {
            assert!(settings(slug, 512, Some(1024)).is_none());
        }
        for size in [0, 1025, u64::MAX] {
            assert!(settings("demo", size, Some(1024)).is_none());
        }
        assert!(settings("demo", 1 << 32, None).is_none());
        assert!(settings("demo-3.5_q4", 1024, Some(1024)).is_some());
    }

    impl SelectedInputs {
        pub fn review(
            check: &Check,
            vault: &Vault,
            local: &Directory,
            dir: &Directory,
            root: &Path,
            context: u64,
            vault_path: &Path,
        ) -> Result<(Self, InputSummary), Failure> {
            let bad = Failure::io(ErrorKind::InvalidData);
            let valid = || -> Result<(), Failure> {
                if root.canonicalize()?.as_os_str() != root.as_os_str()
                    || Directory::absolute(root)?.identity() != dir.identity()
                {
                    return Err(bad);
                }
                Ok(())
            };
            let generation = vault.generation(vault_path)?;
            valid()?;
            let selection = check.chat_inputs(vault, local, dir)?;
            let context = settings(&selection.slug, context, selection.context_limit).ok_or(bad)?;
            let files = selection.weights;
            valid()?;
            generation.verify()?;
            let summary = InputSummary {
                context: context.get(),
                template_sha256: selection.template_sha256,
                weight_files: files.len(),
                weight_bytes: files
                    .iter()
                    .try_fold(0u64, |n, (_, size, _)| n.checked_add(*size))
                    .ok_or(bad)?,
                inputs_sha256: records::digest(&serde_json::to_vec(&files).map_err(|_| bad)?),
            };
            let assets = files
                .into_iter()
                .map(|(path, size, digest)| Asset {
                    path: root.join(path),
                    size,
                    digest,
                })
                .collect();
            Ok((
                Self {
                    generation,
                    #[cfg(all(
                        feature = "gateway-http",
                        any(target_os = "linux", target_os = "macos")
                    ))]
                    binding: Some((selection.binding, root.to_owned())),
                    files: assets,
                    alias: selection.slug,
                    context,
                },
                summary,
            ))
        }
        pub(crate) fn files(&self) -> &[Asset] {
            &self.files
        }
        pub(crate) fn alias(&self) -> &str {
            &self.alias
        }
        pub(crate) fn context(&self) -> u32 {
            self.context.get()
        }
        #[cfg(test)]
        pub(crate) fn fixture(files: Vec<Asset>, generation: Generation) -> Self {
            Self {
                generation,
                files,
                #[cfg(all(
                    feature = "gateway-http",
                    any(target_os = "linux", target_os = "macos")
                ))]
                binding: None,
                alias: "demo".into(),
                context: std::num::NonZeroU32::new(2048).unwrap_or(std::num::NonZeroU32::MIN),
            }
        }
    }
}
