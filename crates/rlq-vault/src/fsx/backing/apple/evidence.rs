//! Conservative, ephemeral evidence for one direct APFS partition per disk.
use super::{Value, device, parse};
use uuid::Uuid;

#[derive(PartialEq, Eq)]
pub(crate) struct Disk {
    whole: String,
    partition: String,
    volume: String,
    partition_id: Uuid,
    volume_id: Uuid,
    internal: bool,
}

fn identifier(row: &Value) -> Option<Uuid> {
    let id = Uuid::parse_str(row.get("DiskUUID")?.as_str()?).ok()?;
    (!id.is_nil() && !id.is_max()).then_some(id)
}

fn inspect(doc: &Value, physical: &Value, info: &Value, volume: &str) -> Option<Disk> {
    let map = parse(doc)?;
    let roots = map.get(volume)?;
    let whole = *roots.first()?;
    if roots.len() != 1
        || device(info)? != whole
        || info.get("ParentWholeDisk")? != whole
        || info.get("WholeDisk")? != true
    {
        return None;
    }
    let internal = match (
        info.get("Internal")?.as_bool()?,
        info.get("BusProtocol")?.as_str()?,
        info.get("VirtualOrPhysical")?.as_str()?,
    ) {
        (true, "Apple Fabric", "Unknown" | "Physical") => true,
        (false, "USB", "Physical") => false,
        _ => return None,
    };
    let rows = doc.get("AllDisksAndPartitions")?.as_array()?;
    let (container, item) = rows.iter().find_map(|row| {
        let item = row
            .get("APFSVolumes")?
            .as_array()?
            .iter()
            .find(|v| device(v) == Some(volume))?;
        Some((row, item))
    })?;
    if container.get("Content")? != "Apple_APFS_Container"
        || !super::child_of(volume, device(container)?)
    {
        return None;
    }
    let [store] = container.get("APFSPhysicalStores")?.as_array()?.as_slice() else {
        return None;
    };
    let partition = device(store)?;
    if !super::child_of(partition, whole) || parse(physical)?.get(partition)? != roots {
        return None;
    }
    let disk = rows.iter().find(|r| device(r) == Some(whole))?;
    if disk.get("Content")? != "GUID_partition_scheme"
        || !physical
            .get("AllDisksAndPartitions")?
            .as_array()?
            .contains(disk)
    {
        return None;
    }
    let part = disk
        .get("Partitions")?
        .as_array()?
        .iter()
        .find(|p| device(p) == Some(partition))?;
    if part.get("Content")? != "Apple_APFS" {
        return None;
    }
    let partition_id = identifier(part)?;
    let volume_id = identifier(item)?;
    if partition_id == volume_id {
        return None;
    }
    Some(Disk {
        whole: whole.into(),
        partition: partition.into(),
        volume: volume.into(),
        partition_id,
        volume_id,
        internal,
    })
}

pub(super) fn distinct(a: &Disk, b: &Disk) -> bool {
    a.internal != b.internal
        && a.whole != b.whole
        && a.volume != b.volume
        && a.partition != b.partition
        && [a.volume_id, a.partition_id]
            .iter()
            .all(|id| ![b.volume_id, b.partition_id].contains(id))
}

#[cfg(target_os = "macos")]
pub(super) fn observe(doc: &Value, physical: &Value, volume: &str) -> Option<Disk> {
    let map = parse(doc)?;
    let roots = map.get(volume)?;
    let whole = *roots.first()?;
    if roots.len() != 1 || !parse(physical)?.contains_key(whole) {
        return None;
    }
    inspect(
        doc,
        physical,
        &super::query(&["info", "-plist", whole])?,
        volume,
    )
}

pub(super) fn suitable(
    doc: &Value,
    physical: &Value,
    info: &Value,
    volume: &Value,
    id: &str,
    mount: &str,
) -> Option<bool> {
    let disk = inspect(doc, physical, info, id)?;
    Some(
        !disk.internal
            && device(volume)? == id
            && identifier(volume)? == disk.volume_id
            && volume.get("Internal")? == false
            && volume.get("FilesystemType")? == "apfs"
            && volume.get("MountPoint")? == mount
            && [
                "Writable",
                "WritableVolume",
                "WritableMedia",
                "GlobalPermissionsEnabled",
            ]
            .iter()
            .all(|key| volume.get(key).and_then(Value::as_bool) == Some(true)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(usb: bool) -> (Value, Value, Value) {
        let (whole, part, vol, container, bus, kind) = if usb {
            ("disk4", "disk4s2", "disk5s5", "disk5", "USB", "Physical")
        } else {
            (
                "disk0",
                "disk0s2",
                "disk3s5",
                "disk3",
                "Apple Fabric",
                "Unknown",
            )
        };
        let row = json!({"DeviceIdentifier":whole,"Content":"GUID_partition_scheme",
            "Partitions":[{"DeviceIdentifier":part,"Content":"Apple_APFS","DiskUUID":Uuid::now_v7()}]});
        let doc = json!({"AllDisksAndPartitions":[row,{"DeviceIdentifier":container,"Content":"Apple_APFS_Container",
            "APFSPhysicalStores":[{"DeviceIdentifier":part}],
            "APFSVolumes":[{"DeviceIdentifier":vol,"DiskUUID":Uuid::now_v7()}]}]});
        let physical = json!({"AllDisksAndPartitions":[row]});
        let info = json!({"DeviceIdentifier":whole,"ParentWholeDisk":whole,"WholeDisk":true,
            "Internal":!usb,"BusProtocol":bus,"VirtualOrPhysical":kind});
        (doc, physical, info)
    }

    #[test]
    fn suggestion_requires_permissions_and_matching_volume() -> std::io::Result<()> {
        let (doc, physical, info) = sample(true);
        let id = doc
            .pointer("/AllDisksAndPartitions/1/APFSVolumes/0/DiskUUID")
            .ok_or(std::io::ErrorKind::InvalidData)?;
        let mount = "/Volumes/Travel";
        let volume = json!({"DiskUUID":id,"DeviceIdentifier":"disk5s5","Internal":false,"FilesystemType":"apfs","MountPoint":mount,"GlobalPermissionsEnabled":true,"Writable":true,"WritableVolume":true,"WritableMedia":true});
        let check = |v: &Value| suitable(&doc, &physical, &info, v, "disk5s5", mount) == Some(true);
        assert!(check(&volume));
        for (key, value) in [
            ("Internal", json!(true)),
            ("DiskUUID", json!(Uuid::now_v7())),
            ("FilesystemType", json!("exfat")),
            ("MountPoint", json!("/Volumes/Other")),
            ("GlobalPermissionsEnabled", json!(false)),
            ("Writable", Value::Null),
            ("WritableMedia", json!(false)),
            ("WritableVolume", json!(false)),
        ] {
            let mut other = volume.clone();
            *other.get_mut(key).ok_or(std::io::ErrorKind::InvalidData)? = value;
            assert!(!check(&other));
        }
        Ok(())
    }

    #[test]
    fn refuse_ambiguous_topology() -> std::io::Result<()> {
        let (doc, physical, info) = sample(false);
        let bad = std::io::ErrorKind::InvalidData;
        let disk = inspect(&doc, &physical, &info, "disk3s5").ok_or(bad)?;
        assert!(disk.internal);
        assert!(!distinct(&disk, &disk));
        for (path, value) in [
            (
                "/AllDisksAndPartitions/1/APFSPhysicalStores",
                json!([{"DeviceIdentifier":"disk0s2"},{"DeviceIdentifier":"disk0s2"}]),
            ),
            (
                "/AllDisksAndPartitions/1/APFSVolumes/0/DiskUUID",
                json!(Uuid::nil()),
            ),
            (
                "/AllDisksAndPartitions/0/Partitions/0/DiskUUID",
                json!(Uuid::now_v7()),
            ),
            (
                "/AllDisksAndPartitions/0/Partitions/0/Content",
                json!("Apple_RAID"),
            ),
        ] {
            let mut altered = doc.clone();
            *altered.pointer_mut(path).ok_or(bad)? = value;
            assert!(inspect(&altered, &physical, &info, "disk3s5").is_none());
        }
        for (key, value) in [
            ("Internal", json!(false)),
            ("BusProtocol", json!("USB")),
            ("VirtualOrPhysical", json!("Virtual")),
            ("WholeDisk", json!(false)),
            ("ParentWholeDisk", json!("disk9")),
        ] {
            let mut altered = info.clone();
            *altered.get_mut(key).ok_or(bad)? = value;
            assert!(inspect(&doc, &physical, &altered, "disk3s5").is_none());
        }
        let (second, second_physical, other) = sample(true);
        let mut usb = inspect(&second, &second_physical, &other, "disk5s5").ok_or(bad)?;
        assert!(distinct(&disk, &usb) && distinct(&usb, &disk));
        usb.volume_id = disk.volume_id;
        assert!(!distinct(&disk, &usb));
        Ok(())
    }
}
