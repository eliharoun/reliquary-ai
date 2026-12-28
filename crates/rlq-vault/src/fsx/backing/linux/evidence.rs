//! Ephemeral kernel evidence for the explicit two-vault scan. Never exported.
use rustix::fs::{self, Mode, OFlags};
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(PartialEq, Eq)]
pub(crate) struct Disk {
    path: PathBuf,
    disk: String,
    volume: String,
    seq: u64,
    identifier: String,
    transport: Transport,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Uas,
    UsbStorage,
    PcieNvme,
    Ahci,
}

impl Transport {
    fn is_usb(self) -> bool {
        matches!(self, Self::Uas | Self::UsbStorage)
    }
}

struct Tree(File);

#[cfg(target_os = "linux")]
pub(crate) fn pair(x: u64, y: u64) -> Option<[Disk; 2]> {
    let sys = File::from(
        fs::open(
            "/sys",
            OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY,
            Mode::empty(),
        )
        .ok()?,
    );
    if fs::fstatfs(&sys).ok()?.f_type as u64 != 0x62656572 {
        return None;
    }
    let name = |dev| format!("{}:{}", fs::major(dev), fs::minor(dev));
    Tree(sys).pair(&name(x), &name(y))
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn trial_matches(disks: &[Disk; 2], sata: bool) -> bool {
    let [internal, usb] = disks;
    let expected = if sata {
        Transport::Ahci
    } else {
        Transport::PcieNvme
    };
    internal.transport == expected && usb.transport.is_usb()
}

fn positive(s: &str) -> Option<u64> {
    let n = s.parse::<u64>().ok()?;
    (n != 0 && n.to_string() == s).then_some(n)
}

fn identifier(raw: &str) -> Option<String> {
    let (kind, value) = raw.split_once('.')?;
    let id = match kind {
        "eui" | "naa"
            if matches!(value.len(), 16 | 32) && value.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            value.to_ascii_lowercase()
        }
        "uuid" => uuid::Uuid::parse_str(value).ok()?.simple().to_string(),
        _ => return None,
    };
    let first = id.as_bytes().first()?;
    id.as_bytes().iter().any(|b| b != first).then_some(id)
}

// A concurrent rename can leave openat2 unable to prove BENEATH while
// following a relative sysfs link. Repeat the identical constrained lookup
// only on EAGAIN. Never substitute an unconstrained open.
#[cfg(any(target_os = "linux", test))]
fn constrained_lookup<T>(mut open: impl FnMut() -> rustix::io::Result<T>) -> Option<T> {
    for _ in 0..4 {
        match open() {
            Ok(value) => return Some(value),
            Err(rustix::io::Errno::AGAIN) => continue,
            Err(_) => return None,
        }
    }
    None
}

impl Tree {
    fn open(&self, path: &Path, dir: bool) -> Option<File> {
        if path.is_absolute() || path.as_os_str().len() > 2048 {
            return None;
        }
        let mut flags = OFlags::CLOEXEC | OFlags::RDONLY | OFlags::NONBLOCK;
        flags |= if dir {
            OFlags::DIRECTORY
        } else {
            OFlags::NOFOLLOW
        };
        #[cfg(target_os = "linux")]
        let fd = {
            use fs::ResolveFlags as R;
            constrained_lookup(|| {
                fs::openat2(
                    &self.0,
                    path,
                    flags,
                    Mode::empty(),
                    R::BENEATH | R::NO_XDEV | R::NO_MAGICLINKS,
                )
            })?
        };
        // Only synthetic directory fixtures exercise this branch.
        #[cfg(not(target_os = "linux"))]
        let fd = fs::openat(&self.0, path, flags, Mode::empty()).ok()?;
        Some(File::from(fd))
    }
    fn field(&self, dir: &Path, name: &str) -> Option<String> {
        let mut data = String::new();
        self.open(&dir.join(name), false)?
            .take(257)
            .read_to_string(&mut data)
            .ok()?;
        let s = data.strip_suffix('\n')?;
        (!s.is_empty() && s.len() <= 255 && s.bytes().all(|c| c.is_ascii_graphic()))
            .then(|| s.to_owned())
    }
    fn same(&self, path: &Path, target: &Path) -> bool {
        let inode = |p| {
            self.open(p, true)?
                .metadata()
                .ok()
                .map(|m| (m.dev(), m.ino()))
        };
        inode(path).is_some_and(|a| Some(a) == inode(target))
    }
    fn block(&self, dev: &str) -> Option<PathBuf> {
        let (major, minor) = dev.split_once(':')?;
        positive(major)?;
        if minor.parse::<u32>().ok()?.to_string() != minor {
            return None;
        }
        let links = self.open(Path::new("dev/block"), true)?;
        let link = fs::readlinkat(&links, dev, Vec::new()).ok()?;
        let path = link.to_str().ok()?.strip_prefix("../../")?;
        if !path.starts_with("devices/pci")
            || path.split('/').count() > 32
            || !path.split('/').all(|s| {
                !matches!(s, "" | "." | "..")
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".:-_".contains(&c))
            })
        {
            return None;
        }
        let path = Path::new(path);
        (self.same(&Path::new("dev/block").join(dev), path) && self.field(path, "dev")? == dev)
            .then(|| path.to_owned())
    }
    fn scsi_transport(&self, scsi: &Path) -> Option<Transport> {
        if self.field(scsi, "type")? != "0" {
            return None;
        }
        let target = scsi.parent()?;
        let host = target.parent()?;
        let port = host.parent()?;
        let port_name = port.file_name()?.to_str()?;
        if let Some(number) = port_name.strip_prefix("ata") {
            // Direct SATA port with exactly the conventional target and LUN.
            // RAID controllers, other drivers and non-disk units stay unknown.
            positive(number)?;
            let pci = port.parent()?;
            let n = host
                .file_name()?
                .to_str()?
                .strip_prefix("host")?
                .parse::<u32>()
                .ok()?;
            if host.file_name()?.to_str()? != format!("host{n}")
                || target.file_name()?.to_str()? != format!("target{n}:0:0")
                || scsi.file_name()?.to_str()? != format!("{n}:0:0:0")
                || self.field(pci, "class")? != "0x010601"
                || !self.same(&pci.join("driver"), Path::new("bus/pci/drivers/ahci"))
            {
                return None;
            }
            return Some(Transport::Ahci);
        }
        if self.field(port, "bInterfaceClass")? != "08" {
            return None;
        }
        let driver = port.join("driver");
        if self.same(&driver, Path::new("bus/usb/drivers/uas")) {
            Some(Transport::Uas)
        } else if self.same(&driver, Path::new("bus/usb/drivers/usb-storage")) {
            Some(Transport::UsbStorage)
        } else {
            None
        }
    }
    fn observe(&self, volume: &str) -> Option<Disk> {
        let node = self.block(volume)?;
        let (root, disk) = if let Some(n) = self.field(&node, "partition") {
            positive(&n)?;
            let parent = node.parent()?;
            let disk = self.field(parent, "dev")?;
            let base = parent.file_name()?.to_str()?;
            let separator = if base.starts_with("nvme") { "p" } else { "" };
            if node.file_name()?.to_str()? != format!("{base}{separator}{n}")
                || self.block(&disk)? != parent
            {
                return None;
            }
            (parent, disk)
        } else {
            (node.as_path(), volume.to_owned())
        };
        let seq = positive(&self.field(root, "diskseq")?)?;
        let slaves = self.open(&root.join("slaves"), true)?;
        for item in fs::Dir::read_from(&slaves).ok()? {
            if !matches!(item.ok()?.file_name().to_bytes(), b"." | b"..") {
                return None;
            }
        }
        let parent = root.parent()?;
        let (transport, key) = if parent.file_name()? == "block" {
            let scsi = parent.parent()?;
            let suffix = root.file_name()?.to_str()?.strip_prefix("sd")?;
            if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_lowercase()) {
                return None;
            }
            let transport = self.scsi_transport(scsi)?;
            let key = self.field(scsi, "wwid")?;
            if transport == Transport::Ahci && (!key.starts_with("naa.5") || key.len() != 20) {
                return None;
            }
            (transport, key)
        } else {
            let subsystem = parent.parent()?;
            let pci = subsystem.parent()?;
            if subsystem.file_name()? != "nvme"
                || self.field(parent, "transport")? != "pcie"
                || self.field(pci, "class")? != "0x010802"
                || !self.same(&pci.join("driver"), Path::new("bus/pci/drivers/nvme"))
            {
                return None;
            }
            (Transport::PcieNvme, self.field(root, "wwid")?)
        };
        if self.block(volume)? != node
            || self.block(&disk)? != root
            || positive(&self.field(root, "diskseq")?)? != seq
        {
            return None;
        }
        Some(Disk {
            path: node,
            disk,
            volume: volume.into(),
            seq,
            identifier: identifier(&key)?,
            transport,
        })
    }
    fn pair(&self, x: &str, y: &str) -> Option<[Disk; 2]> {
        let a = self.observe(x)?;
        let b = self.observe(y)?;
        (a.transport.is_usb() != b.transport.is_usb()
            && a.disk != b.disk
            && a.seq != b.seq
            && !a.identifier.contains(&b.identifier)
            && !b.identifier.contains(&a.identifier))
        .then_some([a, b])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs as disk, io, os::unix::fs::symlink};

    #[test]
    fn only_transient_lookup_uncertainty_is_retried() {
        use rustix::io::Errno;
        let mut calls = 0;
        assert_eq!(
            constrained_lookup(|| {
                calls += 1;
                if calls < 4 { Err(Errno::AGAIN) } else { Ok(42) }
            }),
            Some(42)
        );
        assert_eq!(calls, 4);
        for (error, attempts) in [
            (Errno::AGAIN, 4),
            (Errno::XDEV, 1),
            (Errno::LOOP, 1),
            (Errno::ACCESS, 1),
            (Errno::IO, 1),
            (Errno::NOENT, 1),
        ] {
            let mut calls = 0;
            assert_eq!(
                constrained_lookup(|| {
                    calls += 1;
                    Err::<(), _>(error)
                }),
                None
            );
            assert_eq!(calls, attempts);
        }
    }

    #[test]
    fn direct_disks_require_stable_distinct_kernel_evidence() -> io::Result<()> {
        let base = std::env::temp_dir()
            .canonicalize()?
            .join(uuid::Uuid::now_v7().to_string());
        let pci = "devices/pci0000:00/0000:01:00.0";
        let host = format!("{pci}/nvme/nvme0");
        let ssd = format!("{host}/nvme0n1");
        let usb = "devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0";
        let scsi = format!("{usb}/host3/target3:0:0/3:0:0:0");
        let drive = format!("{scsi}/block/sdb");
        let ahci = "devices/pci0000:00/0000:00:17.0";
        let sata = format!("{ahci}/ata1/host0/target0:0:0/0:0:0:0");
        let hdd = format!("{sata}/block/sda");
        for folder in [
            "dev/block",
            "bus/pci/drivers/nvme",
            "bus/usb/drivers/uas",
            "bus/pci/drivers/ahci",
        ] {
            disk::create_dir_all(base.join(folder))?;
        }
        for (path, part, whole, num, seq) in [
            (&ssd, "nvme0n1p1", "259:0", "259:1", "41"),
            (&hdd, "sda1", "8:0", "8:1", "48"),
            (&drive, "sdb1", "8:16", "8:17", "56"),
        ] {
            let root = base.join(path);
            disk::create_dir_all(root.join(part))?;
            disk::create_dir(root.join("slaves"))?;
            disk::write(root.join("dev"), format!("{whole}\n"))?;
            disk::write(root.join("diskseq"), format!("{seq}\n"))?;
            disk::write(root.join(part).join("partition"), "1\n")?;
            disk::write(root.join(part).join("dev"), format!("{num}\n"))?;
            symlink(format!("../../{path}"), base.join("dev/block").join(whole))?;
            symlink(
                format!("../../{path}/{part}"),
                base.join("dev/block").join(num),
            )?;
        }
        for (path, target) in [
            (pci, "pci/drivers/nvme"),
            (usb, "usb/drivers/uas"),
            (ahci, "pci/drivers/ahci"),
        ] {
            let up = "../".repeat(path.split('/').count());
            symlink(format!("{up}bus/{target}"), base.join(path).join("driver"))?;
        }
        disk::write(base.join(pci).join("class"), "0x010802\n")?;
        disk::write(base.join(&host).join("transport"), "pcie\n")?;
        disk::write(base.join(usb).join("bInterfaceClass"), "08\n")?;
        disk::write(base.join(&ssd).join("wwid"), "eui.1234567890abcdef\n")?;
        let usb_type = base.join(&scsi).join("type");
        disk::write(&usb_type, "0\n")?;
        let id = base.join(&scsi).join("wwid");
        disk::write(&id, "naa.5abcdef012345678\n")?;
        disk::write(base.join(ahci).join("class"), "0x010601\n")?;
        let sata_id = base.join(&sata).join("wwid");
        disk::write(&sata_id, "naa.5123456789abcdff\n")?;
        disk::write(base.join(&sata).join("type"), "0\n")?;
        let tree = Tree(File::open(&base)?);
        let sata_pair = || tree.pair("8:1", "8:17");
        let original = sata_pair().ok_or(io::ErrorKind::InvalidData)?;
        assert!(tree.pair("8:1", "259:1").is_none());
        assert!(tree.pair("8:1", "8:0").is_none());
        assert!(
            tree.scsi_transport(Path::new(&sata.replace("target0:0:0", "target0:1:0")))
                .is_none()
        );
        assert!(
            tree.scsi_transport(Path::new(&sata.replace("ata1/", "ata01/")))
                .is_none()
        );
        assert!(tree.pair("8:16", "8:0").is_some());
        for (field, bad) in [
            (format!("{ahci}/class"), "0x010400\n"),
            (format!("{sata}/type"), "5\n"),
            (format!("{sata}/wwid"), "naa.5ABCDEF012345678\n"),
            (format!("{sata}/wwid"), "t10.ATA_model\n"),
            (format!("{sata}/wwid"), "naa.3123456789abcdff\n"),
            (
                format!("{sata}/wwid"),
                "naa.5123456789abcdef0123456789abcdef\n",
            ),
            (format!("{hdd}/diskseq"), "56\n"),
            (format!("{hdd}/sda1/partition"), "2\n"),
        ] {
            let f = base.join(field);
            let saved = disk::read(&f)?;
            disk::write(&f, bad)?;
            assert!(sata_pair().is_none());
            disk::write(&f, saved)?;
        }
        disk::write(&sata_id, "naa.5123456789abcdf0\n")?;
        assert!(sata_pair().is_some_and(|changed| changed != original));
        disk::remove_file(base.join(ahci).join("driver"))?;
        assert!(sata_pair().is_none());
        let up = "../".repeat(ahci.split('/').count());
        symlink(
            format!("{up}bus/pci/drivers/nvme"),
            base.join(ahci).join("driver"),
        )?;
        assert!(sata_pair().is_none());
        let pair = || tree.pair("259:1", "8:17");
        let initial = pair().ok_or(io::ErrorKind::InvalidData)?;
        assert!(pair().as_ref() == Some(&initial));
        assert!(tree.pair("8:17", "259:1").is_some());
        assert!(tree.pair("259:0", "8:16").is_some());
        assert!(tree.pair("259:0", "259:1").is_none());
        for value in [
            "naa.1234567890abcdef\n",
            "eui.0000000000000000\n",
            "naa.ffffffffffffffff\n",
            "unknown\n",
            "eui.1234\n",
        ] {
            disk::write(&id, value)?;
            assert!(pair().is_none());
        }
        disk::write(&id, "naa.5abcdef012345678\n")?;
        for (path, bad) in [
            (format!("{drive}/diskseq"), "41\n"),
            (format!("{drive}/sdb1/dev"), "8:18\n"),
            (format!("{drive}/sdb1/partition"), "2\n"),
            (format!("{usb}/bInterfaceClass"), "03\n"),
            (format!("{host}/transport"), "tcp\n"),
            (format!("{pci}/class"), "0x020000\n"),
        ] {
            let p = base.join(path);
            let saved = disk::read(&p)?;
            disk::write(&p, bad)?;
            assert!(pair().is_none());
            disk::write(&p, saved)?;
        }
        disk::remove_file(&usb_type)?;
        assert!(pair().is_none());
        for kind in ["5", "14", "00"] {
            disk::write(&usb_type, format!("{kind}\n"))?;
            assert!(pair().is_none());
        }
        disk::write(&usb_type, "0\n")?;
        let driver = base.join(usb).join("driver");
        disk::remove_file(&driver)?;
        assert!(pair().is_none());
        disk::create_dir_all(base.join("bus/usb/drivers/usb-storage"))?;
        let up = "../".repeat(usb.split('/').count());
        symlink(format!("{up}bus/usb/drivers/usb-storage"), driver)?;
        let legacy = pair().ok_or(io::ErrorKind::InvalidData)?;
        assert!(legacy != initial);
        disk::write(base.join(&drive).join("diskseq"), "57\n")?;
        assert!(pair().is_some_and(|other| other != legacy));
        symlink(
            "../../../../outside",
            base.join(&drive).join("slaves/hidden"),
        )?;
        assert!(pair().is_none());
        disk::remove_dir_all(base)
    }
}
