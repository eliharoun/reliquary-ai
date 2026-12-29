//! An independently supplied signer authorizes data verification only.
use super::*;
use engine_cache::{Review, fault};
use rlq_engine::archive::stored::BundlePlan;
use rlq_vault::fsx::Phase;

fn missing(plan: &BundlePlan<'_>) -> Vec<String> {
    let mut names = Vec::new();
    if !plan.source().publisher_digest {
        names.push("source.tar.gz".into());
    }
    names.extend(
        plan.targets()
            .iter()
            .filter(|t| !t.publisher_digest)
            .map(|t| t.asset.clone()),
    );
    names
}
fn identity(dir: &Directory) -> (u64, u64) {
    (dir.identity().device, dir.identity().inode)
}
fn existing(parent: &Directory, name: &str) -> Result<Option<Directory>> {
    let dir = optional(parent.child(name))?;
    if let Some(d) = &dir {
        d.require_local_write()?;
        if d.identity().device != parent.identity().device {
            return Err(Fault::Changed);
        }
    }
    Ok(dir)
}

struct Destination {
    engines: Option<Directory>,
    versions: Option<Directory>,
}
impl Destination {
    fn review(v: &Vault, version: &str) -> Result<Self> {
        let engines = existing(&v.root, "engines")?;
        let versions = match &engines {
            Some(root) => existing(root, "llama.cpp")?,
            None => None,
        };
        if let Some(dir) = &versions
            && dir
                .entries()?
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(version))
        {
            return Err(Fault::Changed);
        }
        Ok(Self { engines, versions })
    }
    fn binding(&self) -> [Option<(u64, u64)>; 2] {
        [
            self.engines.as_ref().map(identity),
            self.versions.as_ref().map(identity),
        ]
    }
    fn create(self, v: &Vault) -> Result<Directory> {
        if let Some(dir) = self.versions {
            dir.verify()?;
            return Ok(dir);
        }
        let root = match self.engines {
            Some(root) => root,
            None => v.root.mkdir("engines")?,
        };
        root.verify()?;
        Ok(root.mkdir("llama.cpp")?)
    }
}

pub(super) fn recovery_scope(
    v: &Vault,
    version: &str,
    signer: &str,
    target: &str,
    manifest: &str,
) -> Result<String> {
    digest(&(
        v.id,
        v.descriptor_digest(),
        version,
        signer,
        target,
        manifest,
    ))
}
impl Context {
    pub fn select_engine_add(
        &mut self,
        version: String,
        source: PathBuf,
        key: String,
        target: Option<String>,
        all: bool,
    ) -> Result<Input> {
        if self.caller != "cli" {
            return Err(Fault::Invalid);
        }
        self.select_bundle(version, source, key, target, all)
    }
    pub(super) fn select_bundle(
        &mut self,
        version: String,
        source: PathBuf,
        key: String,
        target: Option<String>,
        all: bool,
    ) -> Result<Input> {
        if self.kit.is_some() || !rlq_engine::release::stable_tag(&version) {
            return Err(Fault::Invalid);
        }
        if self.caller != "cli" && !self.offline_desktop() {
            return Err(Fault::Restricted);
        }
        let source = host_path(source)?;
        separate(&self.vault, &source)?;
        separate(&self.home, &source)?;
        let public = records::public(&key).map_err(|_| Fault::UnknownIdentity)?;
        let signer = records::digest(public.as_bytes());
        let v = self.open()?;
        if self.offline_desktop() {
            file_limits::writer(&v)?;
        }
        Destination::review(&v, &version)?;
        let dir = Directory::absolute(&source)?;
        let plan = BundlePlan::review(&dir, &v.staging, &version, &key, all, target.as_deref())
            .map_err(fault)?;
        let commit = plan.source().commit.clone();
        let missing_digests = missing(&plan);
        let reuse_staged = plan.reusing();
        let staging = plan.ready_name().to_string();
        if self.offline_desktop() {
            self.desktop_engine_selection = Some(digest(&(
                &source,
                &key,
                identity(&dir),
                identity(&v.root),
                &plan,
            ))?);
        }
        self.engine_source = Some(source);
        self.engine_key = Some(key);
        Ok(Input::AddEngine {
            staging,
            reuse_staged,
            version,
            signer,
            target,
            all,
            commit,
            missing_digests,
        })
    }
    pub(super) fn bundle_review(
        &self,
        input: &Input,
        apply: Option<(EngineApproval<'_>, &mut Catalogue, Uuid, Uuid, &Directory)>,
    ) -> Result<Review> {
        let Input::AddEngine {
            staging,
            reuse_staged,
            version,
            signer,
            target,
            all,
            commit,
            missing_digests,
        } = input
        else {
            return Err(Fault::Invalid);
        };
        if (self.caller != "cli"
            && (!self.offline_desktop() || self.desktop_engine_selection.is_none()))
            || self.kit.is_some()
            || !rlq_engine::release::stable_tag(version)
        {
            return Err(Fault::Restricted);
        }
        let source = self.engine_source.as_ref().ok_or(Fault::Invalid)?;
        let key = self.engine_key.as_deref().ok_or(Fault::UnknownIdentity)?;
        if records::digest(
            records::public(key)
                .map_err(|_| Fault::UnknownIdentity)?
                .as_bytes(),
        ) != *signer
        {
            return Err(Fault::UnknownIdentity);
        }
        let v = self.open()?;
        let tx = apply
            .as_ref()
            .map(|(_, _, host, _, _)| v.writer(*host))
            .transpose()?;
        let existing = Destination::review(&v, version)?;
        let dir = Directory::absolute(source)?;
        let plan = BundlePlan::review(&dir, &v.staging, version, key, *all, target.as_deref())
            .map_err(fault)?;
        if let Some(binding) = &self.desktop_engine_selection
            && *binding != digest(&(source, key, identity(&dir), identity(&v.root), &plan))?
        {
            return Err(Fault::Changed);
        }
        if plan.source().commit != *commit || missing(&plan) != *missing_digests {
            return Err(Fault::Changed);
        }
        if plan.ready_name() != staging || plan.reusing() != *reuse_staged {
            return Err(Fault::Changed);
        }
        let mut bytes = plan.source().asset_bytes;
        let mut files = vec![Selection {
            path: "source.tar.gz".into(),
            size: bytes,
            sha256: plan.source().asset_sha256.clone(),
        }];
        for t in plan.targets() {
            bytes = bytes.checked_add(t.expanded_bytes).ok_or(Fault::Invalid)?;
            files.push(Selection {
                path: format!("{}/{}", t.target, t.asset),
                size: t.asset_bytes,
                sha256: t.asset_sha256.clone(),
            });
        }
        if plan.reusing() {
            bytes = 0;
        }
        let peak = plan.peak_bytes;
        let home = self.local(false)?;
        let local_identity = home
            .as_ref()
            .map(|d| optional(d.identity_key(false)))
            .transpose()?
            .flatten();
        let baseline = digest(&(
            local_identity.as_ref().map(records::Identity::public_key),
            v.descriptor_digest(),
            source,
            identity(&dir),
            identity(&v.staging),
            existing.binding(),
            &plan,
        ))?;
        plan.verify_input().map_err(|_| Fault::Changed)?;
        v.unchanged()?;
        if let (
            Some((
                EngineApproval {
                    plan: p,
                    verify_profile,
                },
                catalogue,
                _,
                id,
                local,
            )),
            Some(tx),
        ) = (apply, tx.as_ref())
        {
            if p.baseline != digest(&(&baseline, &*catalogue))?
                || p.vault_id != Some(v.id.to_string())
                || (p.device, p.directory) != identity(&v.root)
                || p.files != files
                || p.copy_bytes != bytes
                || p.peak_bytes != peak
                || !p.trust_change
            {
                return Err(Fault::Changed);
            }
            if Timestamp::now().as_second() >= p.expires_at {
                return Err(Fault::Expired);
            }
            if home.as_ref().map(identity) != Some(identity(local)) {
                return Err(Fault::Changed);
            }
            verify_profile()?;
            let local_key = match local_identity {
                Some(key) => key,
                None => local.identity_key(true)?,
            };
            let current = || -> Result<()> {
                tx.verify()?;
                verify_profile()?;
                plan.verify_input().map_err(|_| Fault::Changed)?;
                let now = Timestamp::now().as_second();
                if now < p.created_at || now >= p.expires_at {
                    return Err(Fault::Expired);
                }
                if Directory::absolute(source)?.identity() != dir.identity()
                    || Directory::absolute(&self.vault)?.identity() != v.root.identity()
                    || local.identity_key(false)?.public_key() != local_key.public_key()
                {
                    return Err(Fault::Changed);
                }
                Ok(())
            };
            current()?;
            tx.record(id, Phase::Intent, "engines_add")?;
            let refusal = std::cell::Cell::new(None);
            let item = plan
                .stage_guarded(&|| {
                    current().map_err(|error| {
                        refusal.set(Some(error));
                        Failure::io(ErrorKind::InvalidData)
                    })
                })
                .map_err(|error| refusal.take().unwrap_or_else(|| fault(error)))?;
            let sign = |proofs: std::collections::BTreeMap<
                String,
                (String, disk::assets::AssetProof),
            >|
             -> Result<_> {
                let mut receipts = std::collections::BTreeMap::new();
                for (target, (manifest, proof)) in proofs {
                    let scope = recovery_scope(&v, version, signer, &target, &manifest)?;
                    receipts.insert(target, proof.receipt(&scope, &local_key)?);
                }
                Ok(receipts)
            };
            // Persist expectations while the fully authenticated data is still
            // staged. These receipts assert content only, never installation.
            current()?;
            let receipts = sign(item.proofs)?;
            current()?;
            catalogue
                .engine_recovery
                .entry(v.id.to_string())
                .or_default()
                .insert(version.clone(), receipts.clone());
            current()?;
            persist_catalogue(local, catalogue)?;
            tx.record(id, Phase::Prepared, "engines_add")?;
            current()?;
            let dest = existing.create(&v)?;
            current()?;
            v.staging
                .promote(&item.name, item.directory.identity(), &dest, version)?;
            tx.record(id, Phase::Promoted, "engines_add")?;
            let installed = dest.child(version)?;
            if installed.identity() != item.directory.identity()
                || sign(plan.proofs(&installed).map_err(fault)?)? != receipts
                || local.identity_key(false)?.public_key() != local_key.public_key()
                || read_catalogue(local)?
                    .engine_recovery
                    .get(&v.id.to_string())
                    .and_then(|versions| versions.get(version))
                    != Some(&receipts)
            {
                return Err(Fault::Changed);
            }
            current()?;
            tx.record(id, Phase::Completed, "engines_add")?;
        }
        drop(tx);
        Ok(Review {
            root: v.root,
            vault: v.id,
            destination: format!("VAULT/engines/llama.cpp/{version}"),
            files,
            bytes,
            peak,
            baseline,
        })
    }
}

/// Explicit credentials for a read-only planner check. Never serialised.
pub struct EngineRequest {
    pub version: String,
    pub key: String,
    pub from: Option<PathBuf>,
    pub target: Option<String>,
    pub all: bool,
}
impl Context {
    pub(super) fn engine_budget(
        &self,
        v: &Vault,
        destination: &Path,
        request: EngineRequest,
    ) -> Result<(u64, EngineBudget)> {
        let EngineRequest {
            version,
            key,
            from,
            target,
            all,
        } = request;
        if self.caller != "cli"
            || self.kit.is_some()
            || !rlq_engine::release::stable_tag(&version)
            || (all && target.is_some())
        {
            return Err(Fault::Invalid);
        }
        records::public(&key).map_err(|_| Fault::UnknownIdentity)?;
        if let Some(source) = from {
            let source = host_path(source)?;
            for root in [&self.vault, &self.home, destination] {
                separate(root, &source)?;
            }
            Destination::review(v, &version)?;
            let dir = Directory::absolute(&source)?;
            let plan = BundlePlan::review(&dir, &v.staging, &version, &key, all, target.as_deref())
                .map_err(fault)?;
            dir.verify()?;
            v.unchanged()?;
            Ok((
                plan.peak_bytes,
                EngineBudget {
                    version: version.clone(),
                    commit: plan.source().commit.clone(),
                    targets: plan.targets().iter().map(|t| t.target.clone()).collect(),
                    missing_digests: missing(&plan),
                    installed: false,
                    reuse_staged: plan.reusing(),
                },
            ))
        } else {
            let root = existing(&v.root, "engines")?.ok_or(Fault::Damage)?;
            let releases = existing(&root, "llama.cpp")?.ok_or(Fault::Damage)?;
            let dir = existing(&releases, &version)?.ok_or(Fault::Damage)?;
            let set = rlq_engine::archive::stored::review_installed(
                &dir,
                &version,
                &key,
                all,
                target.as_deref(),
            )
            .map_err(fault)?;
            dir.verify()?;
            v.unchanged()?;
            Ok((
                0,
                EngineBudget {
                    version,
                    commit: set.commit,
                    targets: set.targets,
                    missing_digests: set.missing_digests,
                    installed: true,
                    reuse_staged: false,
                },
            ))
        }
    }
}
