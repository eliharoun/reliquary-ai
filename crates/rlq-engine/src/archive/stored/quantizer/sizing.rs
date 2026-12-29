//! An input for read-only sizing, never a path supplied by the renderer.
use super::*;
use rlq_vault::{
    disk::{Check, SizingInput},
    layout::{Generation, Vault},
};
use std::fs::File;

pub struct SizingParent<'a> {
    vault: &'a Vault,
    local: &'a Directory,
    dir: &'a Directory,
    check: &'a Check,
    generation: Generation,
    path: PathBuf,
    file: File,
    input: SizingInput,
}

impl<'a> SizingParent<'a> {
    pub fn review(
        vault: &'a Vault,
        local: &'a Directory,
        dir: &'a Directory,
        check: &'a Check,
        vault_path: &Path,
        model_path: &Path,
    ) -> Result<Self, Failure> {
        let generation = vault.generation(vault_path)?;
        let models = vault_path.join("models");
        let relative = model_path.strip_prefix(&models).map_err(|_| Payload)?;
        if relative.components().count() != 2
            || Directory::absolute(model_path)?.identity() != dir.identity()
            || model_path.canonicalize().map_err(|_| Payload)?.as_os_str() != model_path.as_os_str()
        {
            return Err(Payload);
        }
        let input = check.sizing_input(vault, local, dir)?;
        let path = model_path.join(&input.path);
        let file = dir.read_path(&input.path)?;
        let parent = Self {
            vault,
            local,
            dir,
            check,
            generation,
            path,
            file,
            input,
        };
        parent.verify()?;
        Ok(parent)
    }
    fn held(&self) -> Result<(), Failure> {
        let stamp = self.input.stamp;
        if self.input.size != stamp.len
            || Stamp::read(&self.file)? != stamp
            || Stamp::read(&self.dir.read_path(&self.input.path)?)? != stamp
            || self.path.canonicalize().map_err(|_| Payload)?.as_os_str() != self.path.as_os_str()
        {
            return Err(Payload);
        }
        self.dir.verify()?;
        Ok(())
    }
    pub fn verify(&self) -> Result<(), Failure> {
        self.generation.verify()?;
        self.check
            .verify_snapshot(self.vault, self.local, self.dir)?;
        self.held()?;
        self.generation.verify()?;
        Ok(())
    }
}
impl QuantizerSession<'_> {
    /// Exercise the application worker with the selected model and imported
    /// libraries. No executable permission, cacheable grant or model launch.
    pub fn check_parent_isolation(
        &self,
        parent: &SizingParent<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        parent.verify()?;
        self.verify_while(&mut cancelled)?;
        self.probe_parent(parent, &mut cancelled)?;
        self.verify_while(cancelled)?;
        parent.verify()
    }

    pub(super) fn probe_parent(
        &self,
        parent: &SizingParent<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        if self.plan.home.identity() != parent.local.identity()
            || parent
                .generation
                .runtime_versions()?
                .child(self.plan.version)?
                .identity()
                != self.plan.root.identity()
        {
            return Err(Payload);
        }
        parent.verify()?;
        let libraries: Vec<_> = self
            .plan
            .selection
            .files
            .keys()
            .filter(|name| {
                Path::new(name).file_name() != Some(std::ffi::OsStr::new("llama-quantize"))
            })
            .map(|name| Ok((self.path.join(name), self.tree.data_stamp(name)?)))
            .collect::<Result<_, Failure>>()?;
        if libraries.len() + 1 != self.plan.selection.files.len() {
            return Err(Payload);
        }
        crate::supervision::check_quantizer_parent(
            &parent.path,
            parent.input.stamp,
            &libraries,
            || {
                if cancelled() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                parent
                    .held()
                    .map_err(|_| std::io::ErrorKind::PermissionDenied)?;
                self.tree
                    .verify(&self.path)
                    .map_err(|e| std::io::Error::from(e.0))
            },
        )
        .map_err(|_| Payload)?;
        parent.verify()
    }
}
