//! A serializable summary is never an input list for a server.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct InputSummary {
    pub weight_files: usize,
    pub weight_bytes: u64,
    pub inputs_sha256: String,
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
        layout::Vault,
        records,
    };
    use std::{io::ErrorKind, path::Path};

    pub struct SelectedInputs(Vec<Asset>);

    impl SelectedInputs {
        pub fn review(
            check: &Check,
            vault: &Vault,
            local: &Directory,
            dir: &Directory,
            root: &Path,
        ) -> Result<(Self, InputSummary), Failure> {
            let bad = Failure(ErrorKind::InvalidData);
            let valid = || -> Result<(), Failure> {
                if root.canonicalize()?.as_os_str() != root.as_os_str()
                    || Directory::absolute(root)?.identity() != dir.identity()
                {
                    return Err(bad);
                }
                Ok(())
            };
            valid()?;
            let files = check.chat_inputs(vault, local, dir)?;
            valid()?;
            let summary = InputSummary {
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
            Ok((Self(assets), summary))
        }
        pub(crate) fn files(&self) -> &[Asset] {
            &self.0
        }
        #[cfg(test)]
        pub(crate) fn fixture(files: Vec<Asset>) -> Self {
            Self(files)
        }
    }
}
