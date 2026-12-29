//! Copy only the independently reviewed quantizer startup set. This is
//! private data, with no executable lease or launch authority.
use super::*;
mod approval;
#[cfg(target_os = "macos")]
mod sizing;
#[cfg(target_os = "macos")]
pub use sizing::{QuantizedCandidate, SizingEstimate, SizingPair, SizingParent};
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod fixture;
use rlq_vault::fsx::{Object, SessionTree};
use std::path::{Path, PathBuf};

#[derive(PartialEq)]
struct Selection {
    source: Vec<Stamp>,
    directory: Object,
    installed: BTreeMap<String, Stamp>,
    files: BTreeMap<String, (u64, String)>,
    peak: u64,
    identity: approval::Identity,
}

pub(super) struct Tool {
    selection: Selection,
    pub(super) snapshot: Option<Box<cache::Snapshot>>,
}

fn allocation<'a>(unit: u64, files: impl Iterator<Item = (&'a str, u64)>) -> Result<u64, Failure> {
    if unit == 0 {
        return Err(Payload);
    }
    let mut dirs = BTreeSet::new();
    let mut blocks = 0u64;
    for (path, size) in files {
        if !paths::valid(path) || size == 0 {
            return Err(Payload);
        }
        dirs.extend(Path::new(path).ancestors().skip(1));
        blocks = blocks.checked_add(size.div_ceil(unit)).ok_or(Payload)?;
    }
    blocks
        .checked_add(dirs.len() as u64)
        .and_then(|v| v.checked_mul(unit))
        .ok_or(Payload)
}

impl Tool {
    pub(super) fn select(
        item: &Checked,
        unit: u64,
        source: &[Stamp],
        dir: &Directory,
        version: &str,
        signer: &str,
        source_manifest: &str,
    ) -> Result<Self, Failure> {
        let imports = item.quantizer_imports.as_ref().ok_or(Payload)?;
        let mut files = BTreeMap::new();
        let mut size = 0u64;
        for file in &item.roles {
            match file.role {
                Role::Quantizer => (),
                Role::Library if imports.contains(&file.path) => (),
                _ => continue,
            }
            size = size.checked_add(file.size).ok_or(Payload)?;
            files.insert(file.path.clone(), (file.size, file.sha256.clone()));
        }
        if files.len() != imports.len() + 1 || Some(size) != item.evidence.quantizer_startup_bytes {
            return Err(Payload);
        }
        let peak = allocation(unit, files.iter().map(|(p, (n, _))| (p.as_str(), *n)))?;
        Ok(Self {
            snapshot: None,
            selection: Selection {
                source: source.to_vec(),
                directory: dir.identity(),
                installed: item.stamps.clone(),
                files,
                peak,
                identity: approval::Identity::observed(
                    version,
                    signer,
                    source_manifest,
                    &item.evidence,
                )?,
            },
        })
    }
    pub(super) fn qualification(&self) -> (crate::release::Qualification, Option<String>) {
        approval::compare(&self.selection.identity, approval::approved()).report()
    }
    pub(super) fn peak(&self) -> u64 {
        self.selection.peak
    }
    pub(super) fn libraries(&self) -> usize {
        self.selection.files.len().saturating_sub(1)
    }
}

/// Single-use binding to one signed installation and an existing, private,
/// verified cache. Only the caller can bind this to its approved model plan.
pub struct QuantizerPlan<'a> {
    root: &'a Directory,
    home: &'a Directory,
    version: &'a str,
    signer: &'a str,
    target: &'a str,
    selection: Selection,
    snapshot: Box<cache::Snapshot>,
    approval: Box<approval::Pin>,
}

/// Hold the original installation and private cache observations across
/// interactive sizing consent. A fresh plan must still pass full review.
#[cfg(target_os = "macos")]
pub struct QuantizerBinding {
    selection: Selection,
    snapshot: Box<cache::Snapshot>,
}
impl<'a> QuantizerPlan<'a> {
    #[cfg(target_os = "macos")]
    pub fn sizing_binding(self) -> Result<QuantizerBinding, Failure> {
        if self.selection.identity.commit != sizing::SOURCE {
            return Err(Authentication);
        }
        self.current()?;
        Ok(QuantizerBinding {
            selection: self.selection,
            snapshot: self.snapshot,
        })
    }
    #[cfg(target_os = "macos")]
    pub fn confirm_binding(&self, previous: &QuantizerBinding) -> Result<(), Failure> {
        previous.snapshot.check_home(self.home)?;
        if self.selection != previous.selection {
            return Err(Payload);
        }
        self.current()
    }

    pub fn review(
        root: &'a Directory,
        home: &'a Directory,
        version: &'a str,
        signer: &'a str,
        target: &'a str,
    ) -> Result<Self, Failure> {
        Self::review_from(root, home, version, signer, target, approval::approved())
    }
    fn review_from(
        root: &'a Directory,
        home: &'a Directory,
        version: &'a str,
        signer: &'a str,
        target: &'a str,
        pins: impl Iterator<Item = approval::Pin>,
    ) -> Result<Self, Failure> {
        let tool = set::reviewed_tool(root, home, version, signer, target)?;
        let approval::Decision::Exact(approval) = approval::compare(&tool.selection.identity, pins)
        else {
            return Err(Authentication);
        };

        Ok(Self {
            root,
            home,
            version,
            signer,
            target,
            approval,
            selection: tool.selection,
            snapshot: tool.snapshot.ok_or(Payload)?,
        })
    }
    /// Local identity evidence for the two independent reviews. Signed
    /// release identity and target approval must also match separately.
    #[cfg(target_os = "macos")]
    pub fn handoff_digest(&self) -> Result<String, Failure> {
        self.snapshot.check_home(self.home)?;
        let s = &self.selection;
        let bytes = serde_json::to_vec(&(
            self.root.identity(),
            s.directory,
            &s.source,
            &s.installed,
            &s.files,
            self.snapshot.installation(),
            &self.snapshot.stamps,
        ))
        .map_err(|_| Payload)?;
        Ok(rlq_vault::records::digest(&bytes))
    }
    pub fn manifest_sha256(&self) -> &str {
        &self.selection.identity.manifest
    }
    pub fn build(&self) -> &str {
        &self.approval.build
    }
    pub fn peak_bytes(&self) -> u64 {
        self.selection.peak
    }
    fn current(&self) -> Result<(), Failure> {
        self.snapshot.check_home(self.home)?;
        let fresh =
            set::reviewed_tool(self.root, self.home, self.version, self.signer, self.target)?;
        if fresh.selection.identity != self.approval.identity
            || fresh.selection != self.selection
            || fresh.snapshot.is_none()
        {
            return Err(Payload);
        }
        self.snapshot.check_home(self.home)
    }
    /// Consume after approval. Cancellation is checked before private writes,
    /// during every copy and on both sides of the final revalidation.
    pub fn stage(
        self,
        home_path: &Path,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<QuantizerSession<'a>, Failure> {
        let session = self.copy_data(home_path, &mut cancelled)?;
        session.verify_while(cancelled)?;
        Ok(session)
    }

    // Kept private so that a staged session cannot escape platform checks.
    fn copy_data(
        self,
        home_path: &Path,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<QuantizerSession<'a>, Failure> {
        if cancelled() || Directory::absolute(home_path)?.identity() != self.home.identity() {
            return Err(Payload);
        }
        self.current()?;
        let payload = self.snapshot.open_payload(self.home)?;
        let (_, free) = self.home.available()?;
        if self
            .peak_bytes()
            .checked_add(2 << 30)
            .is_none_or(|n| n > free)
        {
            return Err(Failure::Space);
        }
        if cancelled() {
            return Err(Payload);
        }
        let mut tree = SessionTree::new(self.home)?;
        let path = home_path.join(tree.name());
        for (relative, (size, digest)) in &self.selection.files {
            let stamp = self
                .snapshot
                .stamps
                .get(&format!("payload/{relative}"))
                .ok_or(Payload)?;
            if stamp.len != *size || cancelled() {
                return Err(Payload);
            }
            tree.copy(
                relative,
                payload.read_path(relative)?,
                *stamp,
                digest,
                &mut cancelled,
            )?;
        }
        if cancelled() {
            return Err(Payload);
        }
        Ok(QuantizerSession {
            tree,
            path,
            plan: self,
        })
    }
}

/// No path or file handle can be supplied to a launcher through this type.
pub struct QuantizerSession<'a> {
    tree: SessionTree,
    path: PathBuf,
    plan: QuantizerPlan<'a>,
}
impl QuantizerSession<'_> {
    /// Explicit local controls, separate from staging. No model or staged
    /// program is opened by the worker. This grants no right to launch.
    #[cfg(target_os = "macos")]
    pub fn check_sizing_isolation(
        &self,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        self.verify_while(&mut cancelled)?;
        crate::supervision::check_quantizer(|| {
            if cancelled() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            self.tree
                .verify(&self.path)
                .map_err(|e| std::io::Error::from(e.0))
        })
        .map_err(|_| Payload)?;
        self.verify_while(cancelled)
    }
    pub fn verify(&self) -> Result<(), Failure> {
        self.verify_while(|| false)
    }
    fn verify_while(&self, mut cancelled: impl FnMut() -> bool) -> Result<(), Failure> {
        if cancelled() {
            return Err(Payload);
        }
        #[cfg(not(target_os = "macos"))]
        self.verify_data()?;
        #[cfg(target_os = "macos")]
        {
            use std::{cell::RefCell, io};
            self.plan.current()?;
            let team = self.plan.approval.team.as_deref().ok_or(Authentication)?;
            let cancel = RefCell::new(&mut cancelled);
            crate::supervision::verify_quantizer_images(
                &self.tree,
                &self.path,
                &self.plan.selection.files,
                team,
                || {
                    if cancel.borrow_mut()() {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    self.plan
                        .home
                        .verify()
                        .map_err(|_| io::ErrorKind::PermissionDenied)?;
                    self.plan
                        .root
                        .verify()
                        .map_err(|_| io::ErrorKind::PermissionDenied)?;
                    Ok(())
                },
            )
            .map_err(|e| {
                if e.kind() == io::ErrorKind::Interrupted {
                    Payload
                } else {
                    Authentication
                }
            })?;
            // The OS verifier opened the images by name. Recheck the vault,
            // profile, pinned inputs and exact temporary tree after it exits.
            self.plan.current()?;
            self.tree.verify(&self.path)?;
        }
        if cancelled() {
            return Err(Payload);
        }
        Ok(())
    }
    #[cfg(any(not(target_os = "macos"), all(test, target_arch = "aarch64")))]
    fn verify_data(&self) -> Result<(), Failure> {
        self.plan.current()?;
        self.tree
            .verify_data(&self.path, &self.plan.selection.files)?;
        Ok(())
    }
    pub fn remove(mut self) -> Result<(), Failure> {
        self.tree.remove()?;
        Ok(())
    }
}

#[test]
fn allocation_counts_each_parent_once_and_rounds_files_separately() {
    let files = [
        ("bin/llama-quantize", 4097),
        ("lib/a", 1),
        ("lib/deps/b", 2),
        ("lib/deps/c", 4096),
    ];
    assert_eq!(allocation(4096, files.into_iter()).ok(), Some(9 * 4096));
    for unit in [0, u64::MAX] {
        assert!(allocation(unit, files.into_iter()).is_err());
    }
    for path in ["../escape", "/absolute", "lib//a"] {
        assert!(allocation(4096, [(path, 1)].into_iter()).is_err());
    }
}
