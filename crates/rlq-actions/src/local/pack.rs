use super::*;
use std::collections::BTreeSet;
pub(super) const MAX: u64 = 4 << 20;
fn label(x: &str) -> bool {
    !x.is_empty() && x.len() <= 512 && !x.chars().any(char::is_control)
}
fn hex(x: &str, n: usize) -> bool {
    x.len() == n
        && x.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
impl StarterPack {
    pub(super) fn validate(&self) -> Result<u64> {
        if self.format != 1
            || !label(&self.name)
            || !label(&self.description)
            || self.models.is_empty()
            || self.models.len() > 128
        {
            return Err(Fault::Invalid);
        }
        let mut keys = BTreeSet::new();
        let mut bytes = 0u64;
        for e in &self.models {
            super::wishes::validate(&e.repo)?;
            if e.source != "huggingface"
                || !hex(&e.revision, 40)
                || !label(&e.variant)
                || rlq_vault::paths::slug(&e.variant) != e.variant
                || e.notes.as_deref().is_some_and(|n| !label(n))
                || !keys.insert((e.repo.to_ascii_lowercase(), &e.revision, &e.variant))
                || e.files.is_empty()
                || e.files.len() > 128
                || !rlq_vault::paths::distinct(e.files.iter().map(|f| f.path.as_str()))
            {
                return Err(Fault::Invalid);
            }
            for f in &e.files {
                if !rlq_vault::paths::valid(&f.path)
                    || f.path.contains(['*', '?'])
                    || !hex(&f.sha256, 64)
                {
                    return Err(Fault::Invalid);
                }
                bytes = bytes.checked_add(f.size).ok_or(Fault::Invalid)?;
            }
        }
        Ok(bytes)
    }
}
pub fn pack_input(path: &str, index: Option<usize>) -> Result<Input> {
    let path = host_path(path.into())?;
    let (dir, leaf) = parent(&path)?;
    let mut raw = String::new();
    dir.read(leaf)?
        .take(MAX + 1)
        .read_to_string(&mut raw)
        .map_err(|_| Fault::Invalid)?;
    if raw.len() as u64 > MAX {
        return Err(Fault::Invalid);
    }
    let pack: StarterPack = toml::from_str(&raw).map_err(|_| Fault::Invalid)?;
    pack.validate()?;
    let i = match index {
        Some(n) => n.checked_sub(1).ok_or(Fault::Invalid)?,
        None if pack.models.len() == 1 => 0,
        None => return Ok(Input::PackSave { pack }),
    };
    let e = pack.models.into_iter().nth(i).ok_or(Fault::Invalid)?;
    e.into_hub()
}
impl PackEntry {
    fn into_hub(self) -> Result<Input> {
        let e = self;
        let name = rlq_vault::paths::slug(e.repo.split_once('/').ok_or(Fault::Invalid)?.1);
        Ok(Input::Hub {
            limit: None,
            between: None,
            expected: e.files.clone(),
            variant: Some(e.variant),
            repo: e.repo,
            revision: e.revision,
            name,
            include: e.files.into_iter().map(|f| f.path).collect(),
            exclude: vec![],
            use_hf_token: false,
            cached_token: false,
        })
    }
}
#[cfg(feature = "https")]
impl StarterPack {
    pub(crate) fn requests(&self) -> Result<Vec<Input>> {
        self.validate()?;
        self.models
            .iter()
            .cloned()
            .map(PackEntry::into_hub)
            .collect()
    }
}
#[cfg(feature = "https")]
pub(super) fn peak(details: &RemotePlan) -> Result<u64> {
    if details.reuse.is_some() {
        return Ok(0);
    }
    transfer_peak(
        details.bytes,
        details.retry_allowance_bytes,
        details.selected.len(),
    )
}
pub(super) fn transfer_peak(bytes: u64, retry: u64, count: usize) -> Result<u64> {
    let metadata = (count as u64)
        .checked_mul(262144)
        .and_then(|n| n.checked_add(64 << 20))
        .ok_or(Fault::Invalid)?;
    bytes
        .checked_mul(3)
        .and_then(|n| n.checked_add(retry))
        .and_then(|n| n.checked_add(metadata))
        .ok_or(Fault::Invalid)
}
pub(super) struct Export {
    pub bytes: Vec<u8>,
    pub baseline: String,
    pub vault: Uuid,
    source: Vault,
    generation: rlq_vault::layout::Generation,
    models: Vec<Model>,
    checked: Vec<Check>,
}

impl Context {
    pub(super) fn pack_export(&self, local: &Directory) -> Result<Export> {
        let v = self.open()?;
        let generation = v.generation(&self.vault)?;
        let models = self.list()?;
        if models.is_empty() || models.len() > 128 {
            return Err(Fault::Invalid);
        }
        let mut checked = vec![];
        let mut observations = vec![];
        let mut pack = StarterPack {
            format: 1,
            name: "Reliquary AI".into(),
            description: crate::locale::fixed_english("pack-description").ok_or(Fault::Invalid)?,
            models: vec![],
        };
        for model in &models {
            if !model.confirmed {
                return Err(Fault::Damage);
            }
            let (group, leaf) = model.location.split_once('/').ok_or(Fault::Damage)?;
            let dir = v.models.child(group)?.child(leaf)?;
            let id = records::id(&model.id).map_err(|_| Fault::Damage)?;
            let pin = local.pin(v.id, id)?.ok_or(Fault::Changed)?;
            if pin.content != model.content_id || pin.model != id || pin.vault != v.id {
                return Err(Fault::Changed);
            }
            let check = disk::inspect_reuse(&v, local, &dir, &pin, &|| false).map_err(|e| {
                if e.0 == ErrorKind::InvalidData {
                    Fault::Damage
                } else {
                    e.into()
                }
            })?;
            let (r, _) = disk::metadata(&v, &dir)?;
            if *r.pin() != check.pin {
                return Err(Fault::Changed);
            }
            observations.push((
                &model.id,
                &model.location,
                pin.record,
                check.observation.clone(),
            ));
            checked.push(check);
            let doc = &r.manifest().data;
            let field = |p| {
                doc.pointer(p)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .ok_or(Fault::Unsupported)
            };
            let mut files = vec![];
            for f in doc
                .get("files")
                .and_then(|v| v.as_array())
                .ok_or(Fault::Damage)?
            {
                files.push(PackFile {
                    path: f
                        .get("path")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.strip_prefix("files/"))
                        .ok_or(Fault::Damage)?
                        .into(),
                    size: f
                        .get("size")
                        .and_then(|v| v.as_u64())
                        .ok_or(Fault::Damage)?,
                    sha256: f
                        .get("sha256")
                        .and_then(|v| v.as_str())
                        .ok_or(Fault::Damage)?
                        .into(),
                });
            }
            pack.models.push(PackEntry {
                source: field("/source/kind")?,
                repo: field("/source/repo")?,
                revision: field("/source/revision")?,
                variant: field("/variant/label")?,
                notes: None,
                files,
            });
        }
        pack.validate()?;
        pack.models.sort_by(|a, b| {
            (&a.repo, &a.revision, &a.variant).cmp(&(&b.repo, &b.revision, &b.variant))
        });
        let bytes = toml::to_string(&pack)
            .map_err(|_| Fault::Invalid)?
            .into_bytes();
        if bytes.len() as u64 > MAX {
            return Err(Fault::Invalid);
        }
        // Evidence stays local. The portable file contains only reproducible inputs.
        observations.sort_unstable();
        let baseline = digest(&(
            records::digest(&bytes),
            v.descriptor_digest(),
            v.root.identity().device,
            v.root.identity().inode,
            local.identity().device,
            local.identity().inode,
            observations,
        ))?;
        let export = Export {
            bytes,
            baseline,
            vault: v.id,
            source: v,
            generation,
            models,
            checked,
        };
        export.verify(self, local)?;
        Ok(export)
    }
}

impl Export {
    pub(super) fn verify(&self, context: &Context, local: &Directory) -> Result<()> {
        if context.list()? != self.models || self.models.len() != self.checked.len() {
            return Err(Fault::Changed);
        }
        for (model, check) in self.models.iter().zip(&self.checked) {
            let (group, leaf) = model.location.split_once('/').ok_or(Fault::Changed)?;
            let dir = self.source.models.child(group)?.child(leaf)?;
            check
                .verify_snapshot(&self.source, local, &dir)
                .map_err(|_| Fault::Changed)?;
        }
        self.generation
            .verify_vault(&self.source, &context.vault)
            .map_err(|_| Fault::Changed)?;
        if Directory::absolute(&context.home)?.identity() != local.identity() {
            return Err(Fault::Changed);
        }
        Ok(())
    }
}

pub(super) fn publish(
    dest: &Directory,
    leaf: &str,
    bytes: &[u8],
    mut authority: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut verify = || {
        authority()?;
        dest.require_restore_location(leaf)
            .map_err(|_| Fault::Changed)
    };
    verify()?;
    let mut rejected = None;
    let result = dest.put_new_guarded(leaf, bytes, || {
        verify().map_err(|error| {
            rejected = Some(error);
            Failure::io(ErrorKind::InvalidData)
        })
    });
    if let Some(error) = rejected {
        return Err(error);
    }
    result?;
    verify()
}

#[test]
fn f09_pack_validation() -> Result<()> {
    let file = PackFile {
        path: "weights.gguf".into(),
        size: 90,
        sha256: "c".repeat(64),
    };
    let p = StarterPack {
        format: 1,
        name: "sample".into(),
        description: "test".into(),
        models: vec![PackEntry {
            repo: "maker/demo".into(),
            source: "huggingface".into(),
            revision: "a".repeat(40),
            variant: "archive".into(),
            notes: None,
            files: vec![file.clone()],
        }],
    };
    let raw = toml::to_string(&p).map_err(|_| Fault::Invalid)?;
    let mut parsed: StarterPack = toml::from_str(&raw).map_err(|_| Fault::Invalid)?;
    assert_eq!(parsed.validate()?, 90);
    assert!(toml::from_str::<StarterPack>(&format!("shell='bad'\n{raw}")).is_err());
    parsed
        .models
        .first_mut()
        .ok_or(Fault::Invalid)?
        .files
        .push(file);
    assert!(parsed.validate().is_err());
    Ok(())
}

#[test]
fn pack_rechecks_parent_after_staging() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-pack-{}", Uuid::now_v7());
    let ancestor = Directory::absolute(&root)?.mkdir(&name)?;
    let dir = ancestor.mkdir("output")?;
    let mut calls = 0;
    let result = publish(&dir, "pack.toml", b"reviewed", || {
        calls += 1;
        if calls == 2 {
            ancestor.mkdir(".reliquary")?;
        }
        Ok(())
    });
    assert!(matches!(result, Err(Fault::Changed)));
    assert_eq!(calls, 2);
    assert!(dir.entries()?.is_empty());
    std::fs::remove_dir_all(root.join(name)).map_err(|_| Fault::Storage)?;
    Ok(())
}

#[test]
fn pack_authority_loss_during_publication() -> Result<()> {
    let root = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = format!("rlq-pack-{}", Uuid::now_v7());
    let dir = Directory::absolute(&root)?.mkdir(&name)?;
    for failure in 1..=3 {
        let mut count = 0;
        let result = publish(&dir, "pack.toml", b"reviewed", || {
            count += 1;
            if count == failure {
                Err(Fault::Expired)
            } else {
                Ok(())
            }
        });
        assert!(matches!(result, Err(Fault::Expired)));
        assert_eq!(count, failure);
        if failure < 3 {
            assert!(dir.entries()?.is_empty());
        } else {
            assert_eq!(
                std::fs::read(root.join(&name).join("pack.toml")).map_err(|_| Fault::Storage)?,
                b"reviewed"
            );
        }
    }
    std::fs::remove_dir_all(root.join(name)).map_err(|_| Fault::Storage)?;
    Ok(())
}
