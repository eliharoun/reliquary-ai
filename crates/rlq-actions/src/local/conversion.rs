//! Install only authenticated inert data from the operator's selected kit.
use super::*;
use engine_cache::{Review, fault};
use rlq_engine::archive::stored::{ConversionPlan, verify_conversion};
use rlq_vault::fsx::Phase;

fn identity(d: &Directory) -> (u64, u64) {
    let o = d.identity();
    (o.device, o.inode)
}
fn existing(parent: &Directory, name: &str) -> Result<Option<Directory>> {
    let child = optional(parent.child(name))?;
    if let Some(d) = &child {
        d.require_local_write()?;
        if d.identity().device != parent.identity().device {
            return Err(Fault::Changed);
        }
    }
    Ok(child)
}
fn signer(key: &str) -> Result<String> {
    Ok(records::digest(
        records::public(key)
            .map_err(|_| Fault::UnknownIdentity)?
            .as_bytes(),
    ))
}
pub(super) fn quantizer_proof(
    root: &Directory,
    home: &Directory,
    selection: KitSelection<'_>,
) -> Result<QuantizerProof> {
    let KitSelection {
        release,
        target,
        key,
    } = selection;
    if !rlq_engine::release::stable_tag(release) {
        return Err(Fault::Invalid);
    }
    let signer_sha256 = signer(key)?;
    let version = root.child("engines")?.child("llama.cpp")?.child(release)?;
    if version.identity().device != root.identity().device {
        return Err(Fault::Changed);
    }
    let proof =
        rlq_engine::archive::stored::quantizer_inventory(&version, home, release, key, target)
            .map_err(fault)?;
    version.verify()?;
    Ok(QuantizerProof {
        qualification: proof.qualification,
        build: proof.build,
        release: release.to_owned(),
        target: target.to_owned(),
        signer_sha256,
        manifest_sha256: proof.manifest_sha256,
        executable_sha256: proof.executable_sha256,
        source_sha256: proof.source_sha256,
        imports_matched: proof.imports_matched,
        startup_code_bytes: proof.startup_code_bytes,
        startup_library_count: proof.startup_library_count,
        session_peak_bytes: proof.session_peak_bytes,
        companion_sha256: proof.companion_sha256,
        cache_verified: proof.cache.as_ref().map(|c| c.verified),
        cache_peak_bytes: proof.cache.map(|c| c.peak_bytes),
    })
}
pub(super) fn shrink_proof(root: &Directory, selection: KitSelection<'_>) -> Result<KitProof> {
    let KitSelection {
        release,
        target,
        key,
    } = selection;
    if !rlq_engine::release::stable_tag(release) || !rlq_vault::kit::TARGETS.contains(&target) {
        return Err(Fault::Invalid);
    }
    let signer_sha256 = signer(key)?;
    let engines = root.child("engines")?;
    let llama = engines.child("llama.cpp")?;
    let source = llama.child(release)?;
    let kits = engines.child("convert-kit")?;
    let version = kits.child(release)?;
    let installed = version.child(target)?;
    let proof = verify_conversion(&installed, &source, release, target, key).map_err(fault)?;
    if proof.execution || proof.qualified || !proof.recovery_verified {
        return Err(Fault::Damage);
    }
    for dir in [&installed, &version, &kits, &source, &llama, &engines] {
        if dir.identity().device != root.identity().device {
            return Err(Fault::Changed);
        }
        dir.verify()?;
    }
    Ok(KitProof {
        release: proof.release,
        target: proof.target,
        manifest_sha256: proof.manifest_sha256,
        source_sha256: proof.source_sha256,
        signer_sha256,
        python: proof.python,
        qualified: proof.qualified,
    })
}
impl Context {
    pub fn select_conversion(
        &mut self,
        version: String,
        target: String,
        folder: PathBuf,
        key: String,
    ) -> Result<Input> {
        if self.caller != "cli" {
            return Err(Fault::Invalid);
        }
        self.select_conversion_records(version, target, folder, key)
    }
    pub(super) fn select_conversion_records(
        &mut self,
        version: String,
        target: String,
        folder: PathBuf,
        key: String,
    ) -> Result<Input> {
        let folder = host_path(folder)?;
        if (self.caller != "cli" && !self.offline_desktop())
            || self.kit.is_some()
            || !rlq_engine::release::stable_tag(&version)
            || !rlq_vault::kit::TARGETS.contains(&target.as_str())
        {
            return Err(Fault::Invalid);
        }
        separate(&self.vault, &folder)?;
        separate(&self.home, &folder)?;
        let fingerprint = signer(&key)?;
        self.engine_key = Some(key);
        self.engine_source = Some(folder);
        Ok(Input::AddConversion {
            version,
            target,
            signer: fingerprint,
        })
    }
    pub(super) fn conversion_review(
        &self,
        input: &Input,
        apply: Option<(EngineApproval<'_>, Uuid, Uuid, &Catalogue)>,
    ) -> Result<Review> {
        let Input::AddConversion {
            version,
            target,
            signer: fingerprint,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if self.caller != "cli"
            && (!self.offline_desktop() || self.desktop_engine_action.as_deref() != Some(input))
        {
            return Err(Fault::Restricted);
        }
        if self.kit.is_some()
            || !rlq_engine::release::stable_tag(version)
            || !rlq_vault::kit::TARGETS.contains(&target.as_str())
        {
            return Err(Fault::Invalid);
        }
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if signer(key)? != *fingerprint {
            return Err(Fault::UnknownIdentity);
        }
        let path = self.engine_source.as_ref().ok_or(Fault::Invalid)?;
        separate(&self.vault, path)?;
        separate(&self.home, path)?;
        let root = Directory::absolute(path)?;
        let v = self.open()?;
        v.preflight_writer()?;
        let engines = v.root.child("engines")?;
        engines.require_local_write()?;
        if engines.identity().device != v.root.identity().device {
            return Err(Fault::Changed);
        }
        let source = engines.child("llama.cpp")?.child(version)?;
        let kits = existing(&engines, "convert-kit")?;
        let releases = kits
            .as_ref()
            .map(|d| existing(d, version))
            .transpose()?
            .flatten();
        if let Some(d) = &releases
            && existing(d, target)?.is_some()
        {
            return Err(Fault::Changed);
        }
        let plan = ConversionPlan::review(&root, &source, version, target, key).map_err(fault)?;
        let files: Vec<_> = plan
            .members()
            .into_iter()
            .map(|(path, size, sha256)| Selection { path, size, sha256 })
            .collect();
        let bytes = files.iter().map(|f| f.size).sum::<u64>();
        let (unit, free) = v.staging.available()?;
        // ConversionPlan::peak includes the staging reserve. The action
        // reports only allocations and checks the reserve separately.
        let charged = plan
            .peak(unit)
            .map_err(fault)?
            .checked_add(unit.checked_mul(2).ok_or(Fault::Invalid)?)
            .ok_or(Fault::Invalid)?;
        let peak = charged.checked_sub(2 << 30).ok_or(Fault::Invalid)?;
        check_plan_space(peak, free)?;
        let destination = format!("VAULT/engines/convert-kit/{version}/{target}");
        let baseline = digest(&(
            v.descriptor_digest(),
            identity(&v.staging),
            identity(&engines),
            kits.as_ref().map(identity),
            releases.as_ref().map(identity),
            path,
            plan.binding().map_err(fault)?,
            plan.evidence(),
        ))?;
        v.unchanged()?;
        if let Some((approval, host, id, catalogue)) = apply {
            let p = approval.plan;
            if p.baseline != digest(&(&baseline, catalogue))?
                || p.vault_id != Some(v.id.to_string())
                || (p.device, p.directory) != identity(&v.root)
                || p.files != files
                || p.copy_bytes != bytes
                || p.peak_bytes != peak
                || p.destination != destination
                || !p.trust_change
                || p.execution
                || p.network
            {
                return Err(Fault::Changed);
            }
            let invalid = Failure::io(ErrorKind::InvalidData);
            let authority = || {
                (approval.verify_profile)().map_err(|_| invalid)?;
                let now = Timestamp::now().as_second();
                if now < p.created_at
                    || now >= p.expires_at
                    || Directory::absolute(&self.vault)?.identity() != v.root.identity()
                    || Directory::absolute(path)?.identity() != root.identity()
                {
                    return Err(invalid);
                }
                root.verify()?;
                source.verify()?;
                engines.verify()?;
                Ok(())
            };
            let tx = v.guarded_writer(host, &authority)?;
            plan.current().map_err(fault)?;
            tx.record(id, Phase::Intent, "conversion_add")?;
            let name = id.to_string();
            let stage = v.staging.mkdir(&name)?;
            let checked = plan
                .stage(&stage, || tx.verify().map_err(Into::into))
                .map_err(fault)?;
            tx.record(id, Phase::Prepared, "conversion_add")?;
            tx.verify()?;
            let kits = match kits {
                Some(dir) => dir,
                None => engines.mkdir("convert-kit")?,
            };
            kits.require_local_write()?;
            tx.verify()?;
            let dest = match releases {
                Some(dir) => dir,
                None => kits.mkdir(version)?,
            };
            dest.require_local_write()?;
            if verify_conversion(&stage, &source, version, target, key).map_err(fault)? != checked {
                return Err(Fault::Changed);
            }
            plan.current().map_err(fault)?;
            tx.verify()?;
            v.staging.promote(&name, stage.identity(), &dest, target)?;
            tx.record(id, Phase::Promoted, "conversion_add")?;
            let installed = dest.child(target)?;
            if installed.identity() != stage.identity()
                || verify_conversion(&installed, &source, version, target, key).map_err(fault)?
                    != checked
            {
                return Err(Fault::Changed);
            }
            plan.current().map_err(fault)?;
            installed.verify()?;
            tx.verify()?;
            tx.record(id, Phase::Completed, "conversion_add")?;
        }
        Ok(Review {
            root: v.root,
            vault: v.id,
            destination,
            files,
            bytes,
            peak,
            baseline,
        })
    }
}

/// Report only fixed target IDs and validated release tags. Never consult
/// the source or kit for a signing key. No proof is a launch permit.
pub(super) fn inventory(
    v: &Vault,
    key: Option<&str>,
    version_limit: usize,
) -> Result<Vec<serde_json::Value>> {
    let Some(engines) = optional(v.root.child("engines"))? else {
        return Ok(vec![]);
    };
    let Some(kits) = optional(engines.child("convert-kit"))? else {
        return Ok(vec![]);
    };
    let versions = kits.entries()?;
    if versions.len() > version_limit {
        return Err(Fault::Damage);
    }
    let llama = optional(engines.child("llama.cpp"))?;
    let mut result = vec![];
    for (release, dir) in &versions {
        if !dir || !rlq_engine::release::stable_tag(release) {
            return Err(Fault::Damage);
        }
        let source = llama
            .as_ref()
            .map(|d| optional(d.child(release)))
            .transpose()?
            .flatten();
        let version = kits.child(release)?;
        let targets = version.entries()?;
        for (target, dir) in &targets {
            if !dir || !rlq_vault::kit::TARGETS.contains(&target.as_str()) {
                return Err(Fault::Damage);
            }
            let installed = version.child(target)?;
            let evidence = if let Some(key) = key {
                let origin = source.as_ref().ok_or(Fault::Damage)?;
                let proof =
                    verify_conversion(&installed, origin, release, target, key).map_err(fault)?;
                if proof.execution || proof.qualified || !proof.recovery_verified {
                    return Err(Fault::Damage);
                }
                Some(proof)
            } else {
                None
            };
            installed.verify()?;
            result.push(serde_json::json!({"release":release,"target":target,"source_present":source.is_some(),"evidence":evidence,"execution":false}));
        }
        if version.entries()? != targets {
            return Err(Fault::Changed);
        }
        version.verify()?;
        if let Some(d) = source {
            d.verify()?;
        }
    }
    if kits.entries()? != versions {
        return Err(Fault::Changed);
    }
    kits.verify()?;
    Ok(result)
}
