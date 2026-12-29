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
pub use unix::{InputReview, SelectedInputs};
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

    /// Short-lived evidence for previews. No asset list or open descriptors.
    pub struct InputReview {
        pub(crate) binding: rlq_vault::disk::GenerationBinding,
        pub(crate) root: std::path::PathBuf,
    }
    impl InputReview {
        pub fn verify(&self, vault: &Vault, local: &Directory) -> Result<(), Failure> {
            let bad = Failure::io(ErrorKind::InvalidData);
            let name = |p: &Path| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                    .ok_or(bad)
            };
            let group = name(self.root.parent().ok_or(bad)?)?;
            let dir = vault.models.child(&group)?.child(&name(&self.root)?)?;
            let check = || -> Result<(), Failure> {
                if Directory::absolute(&self.root)?.identity() != dir.identity() {
                    return Err(bad);
                }
                Ok(())
            };
            check()?;
            self.binding.verify_selection(vault, local, &dir)?;
            check()
        }
    }

    pub struct SelectedInputs {
        pub(crate) generation: Generation,
        binding: Option<InputReview>,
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
                    binding: Some(InputReview {
                        binding: selection.binding,
                        root: root.to_owned(),
                    }),
                    files: assets,
                    alias: selection.slug,
                    context,
                },
                summary,
            ))
        }
        pub fn into_review(self) -> Option<InputReview> {
            self.binding
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        pub(crate) fn watch_pin(
            &self,
            payload: &Path,
        ) -> Result<Option<rlq_vault::disk::ModelTrust>, Failure> {
            #[cfg(test)]
            if self.binding.is_none() {
                return Ok(None);
            }
            let bad = || Failure::io(ErrorKind::InvalidData);
            let home = payload.parent().and_then(Path::parent).ok_or_else(bad)?;
            self.profile_trust(home).map(Some)
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        pub(crate) fn profile_trust(
            &self,
            home: &Path,
        ) -> Result<rlq_vault::disk::ModelTrust, Failure> {
            let review = self
                .binding
                .as_ref()
                .ok_or(Failure::io(ErrorKind::InvalidData))?;
            review.binding.watch_pin(home)
        }
        pub fn recheck(&self, local: &Directory) -> Result<(), Failure> {
            let review = self
                .binding
                .as_ref()
                .ok_or(Failure::io(ErrorKind::InvalidData))?;
            review.verify(&self.generation.open_vault()?, local)?;
            self.generation.verify()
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
                binding: None,
                alias: "demo".into(),
                context: std::num::NonZeroU32::new(2048).unwrap_or(std::num::NonZeroU32::MIN),
            }
        }
    }
}
