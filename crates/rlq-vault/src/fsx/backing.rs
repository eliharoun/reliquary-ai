//! Disjoint device names alone never prove independence.
use super::Directory;

/// Read-only first-use suggestion. No mount names enter a command or a path lookup.
#[cfg(target_os = "macos")]
pub fn suggested_usb_mount(candidates: &[(&str, &str)]) -> Option<usize> {
    apple::suggested(candidates)
}

#[cfg(target_os = "linux")]
impl Directory {
    /// A direct USB block device is only a hint, never backup evidence.
    pub fn usb_storage_hint(&self) -> bool {
        self.verify().is_ok()
            && self.writable_hint()
            && linux::usb(self.identity().device) == Some(true)
            && self.verify().is_ok()
    }
}

/// Local observation only. Never serialize device or partition identifiers.
pub struct DiskObservation {
    roots: [super::Object; 2],
    #[cfg(target_os = "macos")]
    disks: Option<[apple::evidence::Disk; 2]>,
    #[cfg(target_os = "linux")]
    disks: Option<[linux::evidence::Disk; 2]>,
}
impl DiskObservation {
    pub fn read(a: &Directory, b: &Directory) -> Result<Self, super::Failure> {
        a.verify()?;
        b.verify()?;
        let result = Self {
            roots: [a.identity(), b.identity()],
            #[cfg(target_os = "linux")]
            disks: (a.identity().device != b.identity().device
                && a.single_device_format()
                && b.single_device_format())
            .then(|| linux::evidence::pair(a.identity().device, b.identity().device))
            .flatten(),
            #[cfg(target_os = "macos")]
            disks: (a.identity().device != b.identity().device)
                .then(|| apple::pair(a.identity().device, b.identity().device))
                .flatten(),
        };
        a.verify()?;
        b.verify()?;
        Ok(result)
    }
    pub fn confirm(self, a: &Directory, b: &Directory) -> Result<bool, super::Failure> {
        let other = Self::read(a, b)?;
        if self.roots != other.roots {
            return Ok(false);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            Ok(self.disks.is_some() && self.disks == other.disks)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = other;
            Ok(false)
        }
    }
}

pub fn shared_backing(a: &Directory, b: &Directory) -> Result<bool, super::Failure> {
    a.verify()?;
    b.verify()?;
    let (x, y) = (a.identity().device, b.identity().device);
    if x == y {
        return Ok(true);
    }
    #[cfg(target_os = "macos")]
    let shared = apple::shared(x, y);
    #[cfg(target_os = "linux")]
    let shared = linux::shared(x, y);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let shared = None;
    a.verify()?;
    b.verify()?;
    Ok(shared == Some(true))
}

#[cfg(any(target_os = "macos", test))]
mod apple {
    pub(super) mod evidence;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    fn valid(s: &str) -> bool {
        s.len() <= 48
            && s.strip_prefix("disk").is_some_and(|tail| {
                tail.split('s')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
    }

    fn device(row: &Value) -> Option<&str> {
        row.get("DeviceIdentifier")?
            .as_str()
            .filter(|name| valid(name))
    }

    fn child_of(id: &str, parent: &str) -> bool {
        id.strip_prefix(parent)
            .and_then(|suffix| suffix.strip_prefix('s'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    const MAX_DEVICES: usize = 1024;

    fn parse(doc: &Value) -> Option<BTreeMap<&str, BTreeSet<&str>>> {
        let rows = doc.get("AllDisksAndPartitions")?.as_array()?;
        let mut disks = BTreeMap::new();
        let mut containers = BTreeSet::new();
        for row in rows {
            let whole = device(row)?;
            if whole.strip_prefix("disk")?.contains('s')
                || disks.len() >= MAX_DEVICES
                || disks.insert(whole, whole).is_some()
            {
                return None;
            }
            if row.get("APFSVolumes").is_some() {
                containers.insert(whole);
            }
            if let Some(parts) = row.get("Partitions") {
                for partition in parts.as_array()? {
                    let id = device(partition)?;
                    if disks.len() >= MAX_DEVICES
                        || !child_of(id, whole)
                        || disks.insert(id, whole).is_some()
                    {
                        return None;
                    }
                }
            }
        }
        // Keep conventional partitions and unpartitioned media in the same
        // namespace as APFS stores. A synthesized container is not a disk.
        let mut volumes = BTreeMap::new();
        for (&id, &whole) in &disks {
            if !containers.contains(whole) {
                volumes.insert(id, BTreeSet::from([whole]));
            }
        }
        for row in rows {
            let Some(items) = row.get("APFSVolumes") else {
                continue;
            };
            let container = device(row)?;
            let mut roots = BTreeSet::new();
            for store in row.get("APFSPhysicalStores")?.as_array()? {
                let whole = *disks.get(device(store)?)?;
                if containers.contains(whole) {
                    return None;
                }
                roots.insert(whole);
            }
            if roots.is_empty() || roots.len() > 32 {
                return None;
            }
            let mut add = |id, parent| {
                if volumes.len() >= MAX_DEVICES
                    || !child_of(id, parent)
                    || disks.contains_key(id)
                    || volumes.insert(id, roots.clone()).is_some()
                {
                    return None;
                }
                Some(())
            };
            // diskutil can list a mounted snapshot both as a sibling
            // and under its parent, in either order. Require the parent
            // declaration for every such sibling.
            let mut siblings = BTreeSet::new();
            let mut declared = BTreeSet::new();
            for item in items.as_array()? {
                let id = device(item)?;
                if !child_of(id, container) {
                    if siblings.len() >= MAX_DEVICES
                        || !siblings.insert(id)
                        || item.get("MountedSnapshots").is_some()
                    {
                        return None;
                    }
                    continue;
                }
                add(id, container)?;
                if let Some(snapshots) = item.get("MountedSnapshots") {
                    for snapshot in snapshots.as_array()? {
                        let alias = snapshot.get("SnapshotBSD")?.as_str().filter(|s| valid(s))?;
                        add(alias, id)?;
                        declared.insert(alias);
                    }
                }
            }
            if !siblings.is_subset(&declared) {
                return None;
            }
        }
        Some(volumes)
    }

    #[cfg(target_os = "macos")]
    fn resolve<'a>(map: &BTreeMap<&'a str, BTreeSet<&str>>, wanted: u64) -> Option<&'a str> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let mut matches = map.keys().copied().filter(|id| {
            std::fs::symlink_metadata(format!("/dev/{id}"))
                .is_ok_and(|meta| meta.file_type().is_block_device() && meta.rdev() == wanted)
        });
        let item = matches.next()?;
        matches.next().is_none().then_some(item)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn shared(x: u64, y: u64) -> Option<bool> {
        let doc = inventory()?;
        let map = parse(&doc)?;
        Some(
            !map.get(resolve(&map, x)?)?
                .is_disjoint(map.get(resolve(&map, y)?)?),
        )
    }

    #[cfg(target_os = "macos")]
    pub(super) fn pair(x: u64, y: u64) -> Option<[evidence::Disk; 2]> {
        let doc = inventory()?;
        let map = parse(&doc)?;
        let (a, b) = (resolve(&map, x)?, resolve(&map, y)?);
        if !map.get(a)?.is_disjoint(map.get(b)?) {
            return None;
        }
        let physical = query(&["list", "-plist", "physical"])?;
        let first = evidence::observe(&doc, &physical, a)?;
        let second = evidence::observe(&doc, &physical, b)?;
        (evidence::distinct(&first, &second) && resolve(&map, x)? == a && resolve(&map, y)? == b)
            .then_some([first, second])
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires Apple Fabric internal APFS workspace and DiskManagement"]
    fn internal_disk_evidence() -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let bad = std::io::ErrorKind::InvalidData;
        let dev = std::fs::metadata(".")?.dev();
        let doc = inventory().ok_or(bad)?;
        let physical = query(&["list", "-plist", "physical"]).ok_or(bad)?;
        let volume = resolve(&parse(&doc).ok_or(bad)?, dev).ok_or(bad)?;
        assert!(evidence::observe(&doc, &physical, volume).is_some());
        assert!(pair(dev, dev).is_none());
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn inventory() -> Option<Value> {
        query(&["list", "-plist"])
    }

    #[cfg(target_os = "macos")]
    fn query(args: &[&str]) -> Option<Value> {
        query_until(
            args,
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        )
    }

    #[cfg(target_os = "macos")]
    pub(super) fn suggested(candidates: &[(&str, &str)]) -> Option<usize> {
        use std::time::{Duration, Instant};
        if candidates.is_empty() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let doc = query_until(&["list", "-plist"], deadline)?;
        let physical = query_until(&["list", "-plist", "physical"], deadline)?;
        let map = parse(&doc)?;
        let disks = parse(&physical)?;
        candidates.iter().take(32).position(|&(id, mount)| {
            let Some(roots) = map.get(id) else {
                return false;
            };
            let Some(&whole) = roots.first() else {
                return false;
            };
            if roots.len() != 1 || !disks.contains_key(whole) || !mount.starts_with("/Volumes/") {
                return false;
            }
            let Some(volume) = query_until(&["info", "-plist", id], deadline) else {
                return false;
            };
            if volume.get("Internal") != Some(&Value::Bool(false)) {
                return false;
            }
            let Some(info) = query_until(&["info", "-plist", whole], deadline) else {
                return false;
            };
            evidence::suitable(&doc, &physical, &info, &volume, id, mount) == Some(true)
        })
    }

    #[cfg(target_os = "macos")]
    fn query_until(args: &[&str], deadline: std::time::Instant) -> Option<Value> {
        if std::time::Instant::now() >= deadline {
            return None;
        }
        use rustix::fs::{OFlags, fcntl_setfl};
        use std::{
            io::{ErrorKind, Read},
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let mut list = Command::new("/usr/sbin/diskutil")
            .env_clear()
            .current_dir("/")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut decode = list.stdout.take().and_then(|pipe| {
            Command::new("/usr/bin/plutil")
                .env_clear()
                .current_dir("/")
                .args(["-convert", "json", "-o", "-", "-"])
                .stdin(pipe)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });
        let result = (|| {
            let child = decode.as_mut()?;
            let mut pipe = child.stdout.take()?;
            fcntl_setfl(&pipe, OFlags::NONBLOCK).ok()?;
            let mut data = Vec::new();

            let mut buf = [0; 8192];
            while Instant::now() < deadline && data.len() <= 4 << 20 {
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        if let (Some(a), Some(b)) = (list.try_wait().ok()?, child.try_wait().ok()?)
                        {
                            if a.success() && b.success() {
                                return crate::records::parse(&data).ok();
                            }
                            return None;
                        }
                    }
                    Ok(n) => {
                        data.extend_from_slice(buf.get(..n)?);
                        continue;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => return None,
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        })();
        for child in std::iter::once(&mut list).chain(decode.iter_mut()) {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "development contract probe requires a local APFS workspace and DiskManagement"]
    fn local_apfs_metadata() -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata(".")?.dev();
        assert_eq!(shared(dev, dev), Some(true));
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a sealed system snapshot and Data on the same APFS disk"]
    fn local_snapshot_and_data() -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        // stat("/") and stat("/System/Volumes/Data") can report the same
        // device on a unified volume group. Exercise distinct BSD nodes.
        let bad = std::io::ErrorKind::InvalidData;
        let doc = inventory().ok_or(bad)?;
        let rows = doc
            .get("AllDisksAndPartitions")
            .and_then(Value::as_array)
            .ok_or(bad)?;
        let lookup = |path: &str| -> std::io::Result<u64> {
            let mut items = rows
                .iter()
                .filter_map(|row| row.get("APFSVolumes")?.as_array())
                .flatten()
                .filter(|item| item.get("MountPoint").and_then(Value::as_str) == Some(path));
            let id = device(items.next().ok_or(bad)?).ok_or(bad)?;
            assert!(items.next().is_none());
            Ok(std::fs::symlink_metadata(format!("/dev/{id}"))?.rdev())
        };
        let system = lookup("/")?;
        let data = lookup("/System/Volumes/Data")?;
        assert!(system != data);
        assert_eq!(shared(system, data), Some(true));
        Ok(())
    }

    #[test]
    fn mixed_partitions_snapshots_and_whole_disks() -> std::io::Result<()> {
        use serde_json::json;
        let mut doc = json!({"AllDisksAndPartitions":[
            {"DeviceIdentifier":"disk4","Partitions":[
                {"DeviceIdentifier":"disk4s1","Content":"Microsoft Basic Data"},
                {"DeviceIdentifier":"disk4s2","Content":"Apple_APFS"},
                {"DeviceIdentifier":"disk4s3","Content":"Apple_HFS"}]},
            {"DeviceIdentifier":"disk7","Partitions":[],
             "APFSPhysicalStores":[{"DeviceIdentifier":"disk4s2"}],
             "APFSVolumes":[{"DeviceIdentifier":"disk7s1s1"},{"DeviceIdentifier":"disk7s1","MountedSnapshots":[
                 {"SnapshotBSD":"disk7s1s1"}]}]},
            {"DeviceIdentifier":"disk8","Partitions":[]}
        ]});
        let bad = std::io::ErrorKind::InvalidData;
        let map = parse(&doc).ok_or(bad)?;
        let volume = map.get("disk7s1").ok_or(bad)?;
        for alias in ["disk4", "disk4s1", "disk4s2", "disk4s3", "disk7s1s1"] {
            assert_eq!(map.get(alias), Some(volume), "{alias}");
        }
        assert!(map.get("disk8").ok_or(bad)?.is_disjoint(volume));
        for value in [
            "disk4s1",
            "disk7s1",
            "disk7s1s1/../foo",
            "disk9s2s1",
            "disk7s1s2",
            "disk7s1s",
        ] {
            *doc.pointer_mut(
                "/AllDisksAndPartitions/1/APFSVolumes/1/MountedSnapshots/0/SnapshotBSD",
            )
            .ok_or(bad)? = json!(value);
            assert!(parse(&doc).is_none());
        }
        Ok(())
    }

    #[test]
    fn apfs_partitions_and_spanning_stores() -> Result<(), super::super::Failure> {
        use serde_json::json;
        let mut doc = json!({"AllDisksAndPartitions":[
            {"DeviceIdentifier":"disk0","Partitions":[{"DeviceIdentifier":"disk0s2"},{"DeviceIdentifier":"disk0s3"}]},
            {"DeviceIdentifier":"disk2","APFSPhysicalStores":[{"DeviceIdentifier":"disk0s2"}],"APFSVolumes":[{"DeviceIdentifier":"disk2s1"}]},
            {"DeviceIdentifier":"disk3","APFSPhysicalStores":[{"DeviceIdentifier":"disk1"},{"DeviceIdentifier":"disk0s3"}],"APFSVolumes":[{"DeviceIdentifier":"disk3s1"}]},
            {"DeviceIdentifier":"disk1"}
        ]});
        let bad = super::super::Failure::io(std::io::ErrorKind::InvalidData);
        let map = parse(&doc).ok_or(bad)?;
        assert!(
            !map.get("disk2s1")
                .ok_or(bad)?
                .is_disjoint(map.get("disk3s1").ok_or(bad)?)
        );
        for value in ["disk2s1", "disk1", "disk1/../bad", "disk1s", "disk\n1"] {
            *doc.pointer_mut("/AllDisksAndPartitions/2/APFSVolumes/0/DeviceIdentifier")
                .ok_or(bad)? = json!(value);
            assert!(parse(&doc).is_none());
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", test))]
mod linux {
    pub(super) mod evidence;
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
    };

    fn direct_usb(devices: &Path, bus: &Path, link: &Path) -> Option<bool> {
        let device = link.canonicalize().ok()?;
        if !device.starts_with(devices) || device == devices || !device.is_dir() {
            return None;
        }
        let disk = if device.join("partition").try_exists().ok()? {
            device.parent()?
        } else {
            &device
        };
        let parent = disk.parent()?;
        if parent.file_name()? != "block" || disk.join("slaves").read_dir().ok()?.next().is_some() {
            return None;
        }
        for ancestor in parent.ancestors().take(32) {
            if ancestor == devices {
                break;
            }
            let subsystem = ancestor.join("subsystem");
            if subsystem.try_exists().ok()? && subsystem.canonicalize().ok()? == bus {
                return Some(true);
            }
        }
        Some(false)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn usb(dev: u64) -> Option<bool> {
        let name = format!("{}:{}", rustix::fs::major(dev), rustix::fs::minor(dev));
        direct_usb(
            Path::new("/sys/devices"),
            Path::new("/sys/bus/usb"),
            &Path::new("/sys/dev/block").join(name),
        )
    }

    #[test]
    fn usb_hint_requires_a_direct_disk_and_usb_subsystem() -> std::io::Result<()> {
        use std::{fs, os::unix::fs::symlink};
        let tmp = std::env::temp_dir()
            .canonicalize()?
            .join(uuid::Uuid::now_v7().to_string());
        let devices = tmp.join("devices");
        let bus = tmp.join("usb");
        let disk = devices.join("drive/block/sdb");
        let part = disk.join("sdb1");
        fs::create_dir_all(disk.join("slaves"))?;
        fs::create_dir(&part)?;
        fs::write(part.join("partition"), b"1")?;
        fs::create_dir(&bus)?;
        assert_eq!(direct_usb(&devices, &bus, &part), Some(false));
        symlink(&bus, devices.join("drive/subsystem"))?;
        assert_eq!(direct_usb(&devices, &bus, &part), Some(true));
        assert_eq!(direct_usb(&devices, &bus, &disk), Some(true));
        symlink(&part, disk.join("slaves/stacked"))?;
        assert_eq!(direct_usb(&devices, &bus, &part), None);
        assert_eq!(direct_usb(&devices, &bus, &tmp), None);
        fs::remove_dir_all(tmp)
    }

    // Follow kernel block mappings, including partitions of stacked devices.
    // Bound both the graph size and the symlink destinations.
    fn roots(devices: &Path, start: PathBuf) -> Option<BTreeSet<PathBuf>> {
        let mut pending = vec![start];
        let mut seen = BTreeSet::new();
        let mut budget = 128usize;
        while let Some(link) = pending.pop() {
            budget = budget.checked_sub(1)?;
            let node = link.canonicalize().ok()?;
            if !node.starts_with(devices) || node == devices || !node.is_dir() {
                return None;
            }
            if !seen.insert(node.clone()) {
                continue;
            }
            if node.join("partition").try_exists().ok()? {
                pending.push(node.parent()?.to_owned());
            } else {
                for entry in node.join("slaves").read_dir().ok()? {
                    if pending.len() >= budget {
                        return None;
                    }
                    pending.push(entry.ok()?.path());
                }
            }
        }
        Some(seen)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn shared(x: u64, y: u64) -> Option<bool> {
        let read = |dev| {
            let name = format!("{}:{}", rustix::fs::major(dev), rustix::fs::minor(dev));
            roots(
                Path::new("/sys/devices"),
                Path::new("/sys/dev/block").join(name),
            )
        };
        let (a, b) = (read(x)?, read(y)?);
        Some(!a.is_disjoint(&b) && a == read(x)? && b == read(y)?)
    }

    #[test]
    fn partition_and_stacked_aliases() -> std::io::Result<()> {
        use std::{fs, os::unix::fs::symlink};
        let tmp = std::env::temp_dir()
            .canonicalize()?
            .join(uuid::Uuid::now_v7().to_string());
        let devices = tmp.join("devices");
        let disk = devices.join("disk");
        let stack = devices.join("stack/slaves");
        fs::create_dir_all(&stack)?;
        fs::create_dir_all(disk.join("slaves"))?;
        for part in ["p1", "p2"] {
            fs::create_dir(disk.join(part))?;
            fs::write(disk.join(part).join("partition"), b"1")?;
        }
        symlink(disk.join("p1"), stack.join("member"))?;
        let a = roots(&devices, devices.join("stack")).ok_or(std::io::ErrorKind::InvalidData)?;
        let b = roots(&devices, disk.join("p2")).ok_or(std::io::ErrorKind::InvalidData)?;
        assert!(!a.is_disjoint(&b));
        symlink(&tmp, stack.join("outside"))?;
        assert!(roots(&devices, devices.join("stack")).is_none());
        fs::remove_dir_all(tmp)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires separate direct Linux NVMe and USB test volumes"]
fn direct_linux_pair() -> Result<(), super::Failure> {
    linux_pair_trial("RLQ_TEST_NVME")
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires separate direct Linux AHCI and USB test volumes"]
fn direct_linux_sata_pair() -> Result<(), super::Failure> {
    linux_pair_trial("RLQ_TEST_SATA")
}

#[cfg(all(test, target_os = "linux"))]
fn linux_pair_trial(internal: &str) -> Result<(), super::Failure> {
    let select = |key: &str| {
        let path =
            std::env::var_os(key).ok_or(super::Failure::io(std::io::ErrorKind::InvalidInput))?;
        Directory::absolute(std::path::Path::new(&path))
    };
    let a = select(internal)?;
    let b = select("RLQ_TEST_USB")?;
    let observed = DiskObservation::read(&a, &b)?;
    assert!(
        observed
            .disks
            .as_ref()
            .is_some_and(|pair| linux::evidence::trial_matches(pair, internal == "RLQ_TEST_SATA"))
    );
    assert!(!shared_backing(&a, &b)?);
    assert!(DiskObservation::read(&a, &b)?.confirm(&a, &b)?);
    assert!(DiskObservation::read(&b, &a)?.confirm(&b, &a)?);
    assert!(!DiskObservation::read(&a, &b)?.confirm(&b, &a)?);
    assert!(!DiskObservation::read(&b, &b)?.confirm(&b, &b)?);
    Ok(())
}
