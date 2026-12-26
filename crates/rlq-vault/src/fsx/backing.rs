//! Negative evidence only. Disjoint device names never prove independence.
use super::Directory;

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

    fn parse(doc: &Value) -> Option<BTreeMap<&str, BTreeSet<&str>>> {
        let rows = doc.get("AllDisksAndPartitions")?.as_array()?;
        let mut disks = BTreeMap::new();
        let mut volumes = BTreeMap::new();
        for row in rows {
            let whole = device(row)?;
            if disks.insert(whole, whole).is_some() {
                return None;
            }
            if let Some(parts) = row.get("Partitions") {
                for partition in parts.as_array()? {
                    if disks.insert(device(partition)?, whole).is_some() {
                        return None;
                    }
                }
            }
        }
        for row in rows {
            let Some(items) = row.get("APFSVolumes") else {
                continue;
            };
            let mut roots = BTreeSet::new();
            for store in row.get("APFSPhysicalStores")?.as_array()? {
                roots.insert(*disks.get(device(store)?)?);
            }
            if roots.is_empty() || roots.len() > 32 {
                return None;
            }
            for item in items.as_array()? {
                let id = device(item)?;
                if volumes.len() >= 1024
                    || disks.contains_key(id)
                    || volumes.insert(id, roots.clone()).is_some()
                {
                    return None;
                }
            }
        }
        Some(volumes)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn shared(x: u64, y: u64) -> Option<bool> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let doc = inventory()?;
        let map = parse(&doc)?;
        let find = |wanted| {
            let mut matches = map.iter().filter_map(|(id, roots)| {
                let meta = std::fs::symlink_metadata(format!("/dev/{id}")).ok()?;
                (meta.file_type().is_block_device() && meta.rdev() == wanted).then_some(roots)
            });
            let item = matches.next()?;
            matches.next().is_none().then_some(item)
        };
        Some(!find(x)?.is_disjoint(find(y)?))
    }

    #[cfg(target_os = "macos")]
    fn inventory() -> Option<Value> {
        use rustix::fs::{OFlags, fcntl_setfl};
        use std::{
            io::{ErrorKind, Read},
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let mut list = Command::new("/usr/sbin/diskutil")
            .env_clear()
            .current_dir("/")
            .args(["list", "-plist"])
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
            let deadline = Instant::now() + Duration::from_secs(2);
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
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
    };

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
