//! Portable runtime folders and signed inventory inputs. Never execute or
//! extract programs. Signature policy and source archive checks live upstream.
use super::*;
#[cfg(windows)]
use crate::fsx::windows_read::{Id, checked_digest};
#[cfg(unix)]
use crate::{disk::checked_digest, fsx::Object as Id};
use std::path::Path;
mod recovery;

type Folders = BTreeMap<String, (Vec<String>, bool)>;
type Members = Vec<(String, bool, Id)>;
type Expected = BTreeMap<String, (u64, String)>;

fn directory(parent: &Directory, members: &[(String, bool, Id)], name: &str) -> Result<Directory> {
    let (_, _, id) = members
        .iter()
        .find(|(item, folder, _)| *folder && item == name)
        .ok_or(BAD)?;
    let dir = parent.child(name)?;
    #[cfg(unix)]
    ensure(dir.identity() == *id)?;
    #[cfg(windows)]
    ensure(dir.identity().last() == Some(id))?;
    Ok(dir)
}

// Bind the exact directory entries (including repair directory identities)
// and the stamps of regular files. Never trust case-insensitive lookup.
#[derive(PartialEq, Eq)]
struct Layer {
    members: Members,
    stamps: BTreeMap<String, Stamp>,
}

impl Layer {
    fn capture(dir: &Directory, limit: usize) -> Result<Self> {
        let members = dir.identified_members(limit)?;
        let mut stamps = BTreeMap::new();
        for (name, folder, _) in &members {
            if !folder {
                stamps.insert(name.clone(), Stamp::read(&dir.read(name)?)?);
            }
        }
        Ok(Self { members, stamps })
    }
    fn file(&self, dir: &Directory, name: &str) -> Result<(File, Stamp)> {
        let stamp = *self
            .stamps
            .get(name)
            .ok_or(Failure::io(io::ErrorKind::NotFound))?;
        let file = dir.read(name)?;
        ensure(Stamp::read(&file)? == stamp)?;
        Ok((file, stamp))
    }
    fn signed(&self, dir: &Directory, name: &str) -> Result<(Vec<u8>, Vec<u8>)> {
        let read = |name: &str, limit| {
            let (file, stamp) = self.file(dir, name)?;
            crate::proof::read_bounded(&file, stamp, limit)
        };
        Ok((read(name, 4 << 20)?, read(&format!("{name}.sig"), 88)?))
    }
}

struct Target {
    layer: Layer,
    payload: Option<CheckedPayload>,
}

struct CheckedPayload {
    tree: blake3::Hash,
    inventory: blake3::Hash,
}

fn inventory_hash(files: &Expected) -> Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    serde_json::to_writer(&mut hash, files).map_err(|_| BAD)?;
    Ok(hash.finalize())
}

struct Inspection<'a> {
    files: &'a Expected,
    inspect: &'a mut dyn FnMut(&str, &File),
}

/// An offline observation, never a trust or execution grant. Read each
/// manifest before its payload. Finish with verify() before reporting.
pub struct EngineSnapshot {
    drive: Drive,
    engines: Option<Directory>,
    versions: Option<Directory>,
    names: Members,
    releases: BTreeMap<String, Layer>,
    folders: Folders,
    targets: BTreeMap<(String, String), Target>,
    repairs: BTreeMap<(String, Option<String>), Layer>,
    remaining: usize,
}

const MAX_ENTRIES: usize = 65536;

impl EngineSnapshot {
    pub fn open(
        path: &Path,
        version: impl Fn(&str) -> bool,
        target: impl Fn(&str) -> bool,
    ) -> Result<Self> {
        let drive = Drive::open(path)?;
        let engines = maybe(drive.root.child("engines"))?;
        let versions = engines
            .as_ref()
            .map(|dir| maybe(dir.child("llama.cpp")))
            .transpose()?
            .flatten();
        let mut folders = BTreeMap::new();
        let mut releases = BTreeMap::new();
        let mut names = Vec::new();
        if let Some(parent) = &versions {
            names = parent.identified_members(128)?;
            for (name, folder, _) in &names {
                ensure(*folder && version(name))?;
                let dir = directory(parent, &names, name)?;
                let release = Layer::capture(&dir, 64)?;
                let mut targets = Vec::new();
                let mut source = false;
                for (item, folder, _) in &release.members {
                    match (item.as_str(), *folder) {
                        ("repair", true)
                        | (
                            "source.json" | "source.json.sig" | "source.tar.gz" | "SHA256SUMS",
                            false,
                        ) => source = true,
                        (_, true) if target(item) => targets.push(item.clone()),
                        _ => return Err(BAD),
                    }
                }
                folders.insert(name.clone(), (targets, source));
                releases.insert(name.clone(), release);
            }
        }
        Ok(Self {
            drive,
            engines,
            versions,
            names,
            releases,
            folders,
            targets: BTreeMap::new(),
            repairs: BTreeMap::new(),
            remaining: MAX_ENTRIES,
        })
    }
    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// Bind a combined read-only report to one observed vault generation.
    /// A copied descriptor and matching public key alone cannot join drives.
    pub fn verify_with_models(&self, models: &Connected) -> Result<()> {
        let a = &self.drive;
        let b = &models.drive;
        ensure(
            a.root.identity() == b.root.identity()
                && a.control.identity() == b.control.identity()
                && a.descriptor == b.descriptor
                && a.writer == b.writer
                && a.journal.as_ref().map(Directory::identity)
                    == b.journal.as_ref().map(Directory::identity)
                && a.activity == b.activity,
        )?;
        self.verify()?;
        models.verify()
    }

    fn release(&self, version: &str) -> Result<(Directory, &Layer)> {
        let parent = self.versions.as_ref().ok_or(BAD)?;
        Ok((
            directory(parent, &self.names, version)?,
            self.releases.get(version).ok_or(BAD)?,
        ))
    }

    fn target(&self, version: &str, target: &str) -> Result<Directory> {
        let (dir, release) = self.release(version)?;
        ensure(
            self.folders
                .get(version)
                .is_some_and(|(ids, _)| ids.iter().any(|id| id == target)),
        )?;
        directory(&dir, &release.members, target)
    }

    pub fn manifest(&mut self, version: &str, target: Option<&str>) -> Result<(Vec<u8>, Vec<u8>)> {
        let Some(name) = target else {
            let (dir, release) = self.release(version)?;
            return release.signed(&dir, "source.json");
        };
        let dir = self.target(version, name)?;
        let layer = Layer::capture(&dir, 5)?;
        let signed = layer.signed(&dir, "engine.json")?;
        let mut repair = false;
        for (item, folder, _) in &layer.members {
            match (item.as_str(), *folder) {
                ("repair", true) => repair = true,
                ("engine.json" | "engine.json.sig" | "SHA256SUMS", false) | ("payload", true) => (),
                _ => return Err(BAD),
            }
        }
        ensure(repair == layer.stamps.contains_key("SHA256SUMS"))?;
        let key = (version.to_owned(), name.to_owned());
        if let Some(seen) = self.targets.get(&key) {
            ensure(layer == seen.layer)?;
        } else {
            self.targets.insert(
                key,
                Target {
                    layer,
                    payload: None,
                },
            );
        }
        Ok(signed)
    }

    /// Read-only archive handle. The caller audits its signed size, digest
    /// and archive members before the final path and stamp check.
    pub fn source(&mut self, version: &str) -> Result<File> {
        let (dir, release) = self.release(version)?;
        Ok(release.file(&dir, "source.tar.gz")?.0)
    }

    /// Paths are relative to payload/. No repair data is authenticated here.
    pub fn payload(&mut self, version: &str, target: &str, files: &Expected) -> Result<()> {
        self.inspect_payload(version, target, files, &mut |_, _| {})
    }

    /// Inspect only a checked file, positioned at its start. Discard any
    /// observations if this scan or the final snapshot verification fails.
    pub fn inspect_payload(
        &mut self,
        version: &str,
        target: &str,
        files: &Expected,
        inspect: &mut dyn FnMut(&str, &File),
    ) -> Result<()> {
        ensure(!files.is_empty() && files.len() <= 4096)?;
        let mut total = 0u64;
        for (size, _) in files.values() {
            ensure(*size <= 4 << 30)?;
            total = total.checked_add(*size).ok_or(BAD)?;
        }
        ensure(total <= 16 << 30)?;
        let dir = self.target(version, target)?;
        let record = self
            .targets
            .get_mut(&(version.into(), target.into()))
            .ok_or(BAD)?;
        ensure(record.payload.is_none() && Layer::capture(&dir, 5)? == record.layer)?;
        let inspection = Inspection { files, inspect };
        record.payload = Some(CheckedPayload {
            tree: record.scan(&dir, Some(inspection), &mut self.remaining)?,
            inventory: inventory_hash(files)?,
        });
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        let mut remaining = MAX_ENTRIES;
        for ((version, name), record) in &self.targets {
            let dir = self.target(version, name)?;
            if let Some(checked) = &record.payload {
                ensure(record.scan(&dir, None, &mut remaining)? == checked.tree)?;
            }
            ensure(record.layer == Layer::capture(&dir, 5)?)?;
        }
        self.verify_repairs()?;
        for (version, layer) in &self.releases {
            let (dir, _) = self.release(version)?;
            ensure(*layer == Layer::capture(&dir, 64)?)?;
        }
        if let Some(parent) = &self.versions {
            ensure(parent.identified_members(128)? == self.names)?;
        }
        if let Some(held) = &self.engines {
            let current = maybe(held.child("llama.cpp"))?;
            ensure(
                current.as_ref().map(Directory::identity)
                    == self.versions.as_ref().map(Directory::identity),
            )?;
        }
        let current = maybe(self.drive.root.child("engines"))?;
        ensure(
            current.as_ref().map(Directory::identity)
                == self.engines.as_ref().map(Directory::identity),
        )?;
        self.drive.verify()
    }
}

impl Target {
    fn scan(
        &self,
        dir: &Directory,
        mut inspection: Option<Inspection<'_>>,
        remaining: &mut usize,
    ) -> Result<blake3::Hash> {
        let root = directory(dir, &self.layer.members, "payload")?;
        let mut hash = blake3::Hasher::new();
        let count = walk_payload(&root, "", 12, remaining, &mut inspection, &mut hash)?;
        ensure(inspection.is_none_or(|check| count == check.files.len()))?;
        Ok(hash.finalize())
    }
}

// Stream a bounded, sorted snapshot of every directory identity and file
// stamp. Recheck it after all packages without retaining one handle per file.
fn walk_payload(
    dir: &Directory,
    prefix: &str,
    depth: usize,
    remaining: &mut usize,
    inspection: &mut Option<Inspection<'_>>,
    hash: &mut blake3::Hasher,
) -> Result<usize> {
    let next = depth.checked_sub(1).ok_or(BAD)?;
    let members = dir.identified_members((*remaining).min(4096))?;
    ensure(!members.is_empty())?;
    *remaining = remaining.checked_sub(members.len()).ok_or(BAD)?;
    serde_json::to_writer(&mut *hash, &(prefix, dir.identity(), &members)).map_err(|_| BAD)?;
    let mut count = 0;
    for (name, folder, _) in &members {
        let path = format!("{prefix}{name}");
        ensure(path.len() <= 512)?;
        if *folder {
            let child = directory(dir, &members, name)?;
            count += walk_payload(
                &child,
                &format!("{path}/"),
                next,
                remaining,
                inspection,
                hash,
            )?;
        } else {
            let file = dir.read(name)?;
            let stamp = Stamp::read(&file)?;
            if let Some(check) = inspection {
                let (size, digest) = check.files.get(&path).ok_or(BAD)?;
                ensure(stamp.len == *size && checked_digest(file.try_clone()?, stamp)? == *digest)?;
                (&file).rewind()?;
                (check.inspect)(&path, &file);
                ensure(Stamp::read(&file)? == stamp && Stamp::read(&dir.read(name)?)? == stamp)?;
            }
            serde_json::to_writer(&mut *hash, &stamp).map_err(|_| BAD)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Map stable versions to (target folders, source marker present). The
/// caller supplies the release policy. No local profile or model scan.
pub fn engine_folders(
    path: &Path,
    version: impl Fn(&str) -> bool,
    target: impl Fn(&str) -> bool,
) -> Result<Folders> {
    inspect(path, version, target, || Ok(()))
}

fn inspect(
    path: &Path,
    version: impl Fn(&str) -> bool,
    target: impl Fn(&str) -> bool,
    before_recheck: impl FnOnce() -> Result<()>,
) -> Result<Folders> {
    let snapshot = EngineSnapshot::open(path, version, target)?;
    before_recheck()?;
    snapshot.verify()?;
    Ok(snapshot.folders)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn trial(test: impl FnOnce(&Path, &Path) -> Result<()>) -> Result<()> {
        let tmp = std::env::temp_dir().canonicalize()?;
        let name = uuid::Uuid::now_v7().to_string();
        let root = Directory::absolute(&tmp)?.mkdir(&name)?;
        let key = root.mkdir("profile")?.identity_key(true)?;
        crate::layout::Vault::create(&root, "drive", "Test", &key, b"fixture")?;
        let path = tmp.join(name);
        let drive = path.join("drive");
        let result = test(&drive, &drive.join("engines/llama.cpp"));
        fs::remove_dir_all(path)?;
        result
    }

    fn version(name: &str) -> bool {
        matches!(name, "v1.0.0" | "v2.0.0")
    }
    fn target(name: &str) -> bool {
        matches!(name, "windows-x64-cpu" | "linux-x64-cpu")
    }

    #[test]
    fn portable_engine_snapshot_rejects_another_model_generation() -> Result<()> {
        trial(|drive, root| {
            let open = || EngineSnapshot::open(drive, version, target);
            let engines = open()?;
            let models = inventory_unconfirmed(drive)?;
            engines.verify_with_models(&models)?;

            // The same descriptor bytes on a different root are not this drive.
            let other = drive.with_file_name("copy");
            fs::create_dir_all(other.join(".reliquary"))?;
            fs::create_dir(other.join("models"))?;
            let descriptor = drive.join(".reliquary/vault.json");
            fs::copy(&descriptor, other.join(".reliquary/vault.json"))?;
            let copy = inventory_unconfirmed(&other)?;
            copy.verify()?;
            engines.verify()?;
            assert!(engines.verify_with_models(&copy).is_err());

            // Invalidating only the engine tree also invalidates the joint report.
            fs::create_dir_all(root.join("v1.0.0/windows-x64-cpu"))?;
            models.verify()?;
            assert!(engines.verify_with_models(&models).is_err());
            let current = open()?;
            current.verify_with_models(&models)?;
            fs::rename(&descriptor, drive.join("old-descriptor"))?;
            fs::copy(drive.join("old-descriptor"), &descriptor)?;
            assert!(current.verify_with_models(&models).is_err());
            let fresh = inventory_unconfirmed(drive)?;
            open()?.verify_with_models(&fresh)
        })
    }

    #[test]
    fn portable_engine_snapshot_checks_exact_payload_and_metadata() -> Result<()> {
        trial(|drive, root| {
            let release = root.join("v1.0.0");
            let name = "windows-x64-cpu";
            let package = release.join(name);
            let payload = package.join("payload");
            let bin = payload.join("bin");
            fs::create_dir_all(&bin)?;
            let server = bin.join("server.exe");
            let bytes = vec![42; 65537];
            fs::write(&server, &bytes)?;
            fs::write(package.join("engine.json"), b"raw")?;
            let sig = package.join("engine.json.sig");
            let manifest = || {
                let mut view = EngineSnapshot::open(drive, version, target)?;
                let pair = view.manifest("v1.0.0", Some(name))?;
                assert_eq!(pair, (b"raw".to_vec(), b"sig".to_vec()));
                Ok::<_, Failure>(view)
            };
            assert!(matches!(
                manifest(),
                Err(Failure(io::ErrorKind::NotFound, ..))
            ));
            fs::write(&sig, [0; 89])?;
            assert!(manifest().is_err());
            fs::write(&sig, b"sig")?;
            let expected =
                Expected::from([("bin/server.exe".into(), (65537, records::digest(&bytes)))]);
            let inspect = || {
                let mut view = manifest()?;
                view.payload("v1.0.0", name, &expected)?;
                view.verify()?;
                Ok::<_, Failure>(view)
            };
            inspect()?;
            fs::create_dir(payload.join("extra"))?;
            assert!(inspect().is_err());
            fs::remove_dir(payload.join("extra"))?;
            fs::write(package.join("extra"), b"private")?;
            assert!(manifest().is_err());
            fs::remove_file(package.join("extra"))?;
            fs::create_dir(package.join("repair"))?;
            fs::write(package.join("SHA256SUMS"), b"unverified")?;
            fs::write(package.join("repair/index.bin"), b"unverified")?;
            let view = inspect()?;
            let moved = drive.join("moved");
            fs::rename(&bin, &moved)?;
            fs::create_dir(&bin)?;
            fs::rename(moved.join("server.exe"), &server)?;
            assert!(view.verify().is_err());
            let view = inspect()?;
            fs::rename(&sig, moved.join("prior"))?;
            fs::write(&sig, b"sig")?;
            assert!(view.verify().is_err());
            let view = inspect()?;
            fs::write(&server, b"wrong size")?;
            assert!(view.verify().is_err() && inspect().is_err());
            fs::write(&server, vec![0; bytes.len()])?;
            assert!(inspect().is_err());
            fs::remove_file(&server)?;
            assert!(inspect().is_err());
            symlink(&sig, &server)?;
            assert!(inspect().is_err());
            Ok(())
        })
    }

    #[test]
    fn portable_engine_inspection_uses_the_hashed_handle_and_rechecks_it() -> Result<()> {
        trial(|drive, root| {
            let name = "windows-x64-cpu";
            let package = root.join("v1.0.0").join(name);
            let server = package.join("payload/bin/server.exe");
            fs::create_dir_all(package.join("payload/bin"))?;
            fs::write(&server, b"inert")?;
            fs::write(package.join("engine.json"), b"raw")?;
            fs::write(package.join("engine.json.sig"), b"sig")?;
            let expected =
                Expected::from([("bin/server.exe".into(), (5, records::digest(b"inert")))]);
            let inspect = |callback: &mut dyn FnMut(&str, &File)| {
                let mut view = EngineSnapshot::open(drive, version, target)?;
                view.manifest("v1.0.0", Some(name))?;
                view.inspect_payload("v1.0.0", name, &expected, callback)?;
                Ok::<_, Failure>(view)
            };
            let mut calls = Vec::new();
            let mut bytes = Vec::new();
            let view = inspect(&mut |path, mut file| {
                calls.push(path.to_owned());
                assert!(file.read_to_end(&mut bytes).is_ok());
            })?;
            view.verify()?;
            assert_eq!(calls, ["bin/server.exe"]);
            assert_eq!(bytes, b"inert");
            fs::write(&server, b"wrong")?;
            assert!(inspect(&mut |_, _| calls.push("unexpected".into())).is_err());
            assert_eq!(calls.len(), 1);
            fs::write(&server, b"inert")?;
            let displaced = drive.join("displaced");
            let swapped = inspect(&mut |_, mut file| {
                assert!(fs::rename(&server, &displaced).is_ok());
                assert!(fs::write(&server, b"inert").is_ok());
                assert!(file.read_to_end(&mut bytes).is_ok());
            });
            assert!(swapped.is_err());
            assert_eq!(bytes, b"inertinert");
            let changed = inspect(&mut |_, _| assert!(fs::write(&server, b"changed").is_ok()));
            assert!(changed.is_err());
            assert_eq!(fs::read(server)?, b"changed");
            Ok(())
        })
    }

    #[test]
    fn portable_engine_recovery_rechecks_artifacts_after_other_reads() -> Result<()> {
        trial(|drive, root| {
            let release = root.join("v1.0.0");
            let name = "windows-x64-cpu";
            let package = release.join(name);
            fs::create_dir_all(package.join("payload"))?;
            let data = b"inert";
            let digest = records::digest(data);
            fs::write(package.join("payload/server.exe"), data)?;
            fs::write(release.join("source.tar.gz"), data)?;
            for (dir, record) in [(&package, "engine.json"), (&release, "source.json")] {
                fs::write(dir.join(record), b"raw")?;
                fs::write(dir.join(format!("{record}.sig")), b"sig")?;
            }
            let mut recovery = Vec::new();
            let mut index = Vec::new();
            rlq_repair::encode(
                &[data.len() as u64],
                |_, _, out| {
                    out.copy_from_slice(data);
                    Ok(())
                },
                &mut recovery,
                &mut index,
                &mut io::Cursor::new(Vec::new()),
            )
            .map_err(scan::Error::from)?;
            for (dir, selection, path, prefix) in [
                (&package, Some(name), "server.exe", "payload/"),
                (&release, None, "source.tar.gz", ""),
            ] {
                let files =
                    Expected::from([(path.to_owned(), (data.len() as u64, digest.clone()))]);
                let check = || {
                    let mut view = EngineSnapshot::open(drive, version, target)?;
                    view.manifest("v1.0.0", selection)?;
                    if let Some(id) = selection {
                        view.payload("v1.0.0", id, &files)?;
                    } else {
                        view.source("v1.0.0")?;
                    }
                    let present = view.recovery("v1.0.0", selection, &files)?;
                    view.verify()?;
                    Ok::<_, Failure>((view, present))
                };
                assert!(!check()?.1);
                let sums = dir.join("SHA256SUMS");
                fs::write(&sums, format!("{digest}  {prefix}{path}\n"))?;
                assert!(check().is_err());
                let repair = dir.join("repair");
                fs::create_dir(&repair)?;
                let artifacts = [
                    sums,
                    repair.join("index.bin"),
                    repair.join("index.copy.bin"),
                    repair.join("recovery.bin"),
                ];
                fs::write(repair.join("index.bin"), &index)?;
                fs::write(repair.join("recovery.bin"), &recovery)?;
                assert!(check().is_err());
                fs::write(repair.join("index.copy.bin"), &index)?;
                let displaced = drive.join("old");
                for artifact in artifacts {
                    let (view, present) = check()?;
                    assert!(present);
                    fs::rename(&artifact, &displaced)?;
                    fs::copy(&displaced, &artifact)?;
                    assert!(view.verify().is_err());
                    let mut bytes = fs::read(&artifact)?;
                    *bytes.last_mut().ok_or(BAD)? ^= 1;
                    fs::write(&artifact, bytes)?;
                    assert!(check().is_err());
                    fs::rename(&displaced, &artifact)?;
                }
                let (view, _) = check()?;
                fs::rename(&repair, &displaced)?;
                fs::create_dir(&repair)?;
                for item in fs::read_dir(&displaced)? {
                    let item = item?;
                    fs::rename(item.path(), repair.join(item.file_name()))?;
                }
                fs::remove_dir(displaced)?;
                assert!(view.verify().is_err() && check()?.1);
            }
            Ok(())
        })
    }

    #[test]
    fn portable_engine_snapshot_binds_source_archive() -> Result<()> {
        trial(|drive, root| {
            let release = root.join("v2.0.0");
            fs::create_dir_all(&release)?;
            let archive = release.join("source.tar.gz");
            fs::write(&archive, b"inert")?;
            fs::write(release.join("source.json"), b"raw")?;
            fs::write(release.join("source.json.sig"), b"sig")?;
            let mut view = EngineSnapshot::open(drive, version, target)?;
            assert_eq!(
                view.manifest("v2.0.0", None)?,
                (b"raw".to_vec(), b"sig".to_vec())
            );
            let mut held = view.source("v2.0.0")?;
            view.verify()?;
            fs::rename(&archive, drive.join("old"))?;
            fs::write(&archive, b"inert")?;
            let mut bytes = Vec::new();
            held.read_to_end(&mut bytes)?;
            assert_eq!(bytes, b"inert");
            assert!(view.source("v2.0.0").is_err());
            assert!(view.verify().is_err());
            Ok(())
        })
    }

    #[test]
    fn portable_engine_folders_are_names_only() -> Result<()> {
        trial(|drive, root| {
            let list = || engine_folders(drive, version, target);
            assert!(list()?.is_empty());
            assert!(!root.exists());
            let first = root.join("v1.0.0");
            fs::create_dir_all(first.join("windows-x64-cpu"))?;
            fs::create_dir(first.join("linux-x64-cpu"))?;
            fs::create_dir(first.join("repair"))?;
            fs::write(first.join("source.json"), b"unverified")?;
            fs::create_dir(root.join("v2.0.0"))?;
            assert_eq!(
                list()?,
                BTreeMap::from([
                    (
                        "v1.0.0".into(),
                        (vec!["linux-x64-cpu".into(), "windows-x64-cpu".into()], true)
                    ),
                    ("v2.0.0".into(), (vec![], false)),
                ])
            );
            for invalid in [
                root.join("nightly"),
                first.join("unknown"),
                first.join("source.json.sig"),
            ] {
                fs::create_dir(&invalid)?;
                assert!(list().is_err());
                fs::remove_dir(invalid)?;
            }
            let file = root.join("v2.0.0/windows-x64-cpu");
            fs::write(&file, b"inert")?;
            assert!(list().is_err());
            fs::remove_file(&file)?;
            symlink(&first, &file)?;
            assert!(list().is_err());
            Ok(())
        })
    }

    #[test]
    fn portable_engine_folders_recheck_every_level() -> Result<()> {
        trial(|drive, root| {
            let engines = drive.join("engines");
            let first = root.join("v1.0.0");
            let leaf = first.join("linux-x64-cpu");
            let source = first.join("source.json");
            let missing = inspect(drive, version, target, || {
                fs::create_dir_all(&leaf)?;
                Ok(())
            });
            assert!(missing.is_err() && leaf.exists());
            fs::write(&source, b"inert")?;
            fs::create_dir(root.join("v2.0.0"))?;
            let held = drive.join("held");
            for dir in [leaf.as_path(), first.as_path(), root, engines.as_path()] {
                let result = inspect(drive, version, target, || {
                    fs::rename(dir, &held)?;
                    fs::create_dir(dir)?;
                    for item in fs::read_dir(&held)? {
                        let item = item?;
                        fs::rename(item.path(), dir.join(item.file_name()))?;
                    }
                    Ok(())
                });
                assert!(held.exists() && result.is_err());
                fs::remove_dir(&held)?;
            }
            let changed = inspect(drive, version, target, || {
                fs::rename(&source, &held)?;
                fs::write(&source, b"inert")?;
                Ok(())
            });
            assert!(held.exists() && changed.is_err());
            let writer = drive.join(".reliquary/lock");
            let changed = inspect(drive, version, target, || {
                fs::write(&writer, b"intervening")?;
                Ok(())
            });
            assert!(writer.exists() && changed.is_err());
            Ok(())
        })
    }
}
