//! Untrusted space hints for the first terminal visit. Never select a destination
//! or infer disk independence from a mount name, size or device number.
use super::Directory;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct StorageHint {
    pub mount: String,
    pub free: u64,
    pub recommended: bool,
}

fn suitable(path: &str) -> bool {
    rlq_vault::paths::valid(path.strip_prefix('/').unwrap_or_default())
        && !path.contains(['\u{2028}', '\u{2029}'])
        && path.chars().count() <= 54
}

#[cfg(any(target_os = "macos", test))]
fn apple(line: &str) -> Option<StorageHint> {
    let mut fields = line.split_whitespace();
    let disk = fields.next()?.strip_prefix("/dev/disk")?;
    if disk.is_empty() || !disk.bytes().all(|b| b.is_ascii_digit() || b == b's') {
        return None;
    }
    let _: u64 = fields.next()?.parse().ok()?;
    let _: u64 = fields.next()?.parse().ok()?;
    let free = fields.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
    let capacity = fields.next()?;
    let _: u64 = capacity.strip_suffix('%')?.parse().ok()?;
    let mount = line.split_once('%')?.1.trim_start();
    let label = mount.strip_prefix("/Volumes/")?;
    (rlq_vault::paths::component(label) && suitable(mount)).then(|| StorageHint {
        mount: mount.into(),
        free,
        recommended: false,
    })
}

#[cfg(target_os = "macos")]
fn volumes() -> Vec<StorageHint> {
    use std::process::{Command, Stdio};
    // -n uses the kernel's cached counts, -l excludes remote filesystems.
    // No mount names from this text are ever opened or passed to a command.
    let Ok(output) = Command::new("/bin/df")
        .env_clear()
        .env("LC_ALL", "C")
        .arg("-lnkP")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return vec![];
    };
    if !output.status.success() {
        return vec![];
    }
    let mut rows = output
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|row| {
            let line = std::str::from_utf8(row).ok()?;
            let id = line.split_whitespace().next()?.strip_prefix("/dev/")?;
            Some((id, apple(line)?))
        })
        .take(128)
        .collect::<Vec<_>>();
    rows.sort_by_key(|(_, hint)| std::cmp::Reverse(hint.free));
    let candidates = rows
        .iter()
        .take_while(|(_, h)| h.free > 2u64 << 30)
        .map(|(id, h)| (*id, h.mount.as_str()))
        .collect::<Vec<_>>();
    let suggestion = rlq_vault::fsx::suggested_usb_mount(&candidates);
    rows.into_iter()
        .enumerate()
        .map(|(i, (_, mut hint))| {
            hint.recommended = suggestion == Some(i);
            hint
        })
        .collect()
}

#[cfg(any(target_os = "linux", test))]
fn linux(line: &str) -> Option<String> {
    let (left, right) = line.split_once(" - ")?;
    let mut fields = left.split_ascii_whitespace();
    if fields.nth(3)? != "/" {
        return None;
    }
    let mount = fields.next()?.replace("\\040", " ");
    if !fields.next()?.split(',').any(|s| s == "rw")
        || !suitable(&mount)
        || !["/media/", "/run/media/", "/mnt/"]
            .iter()
            .any(|prefix| mount.starts_with(prefix))
    {
        return None;
    }
    let mut fs = right.split_ascii_whitespace();
    if !matches!(
        fs.next()?,
        "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" | "exfat" | "vfat" | "ntfs3" | "f2fs"
    ) || !fs.next()?.starts_with("/dev/")
    {
        return None;
    }
    Some(mount)
}

#[cfg(any(target_os = "linux", test))]
fn unstacked(rows: &[&str], mount: &str) -> bool {
    let mut found = false;
    for row in rows {
        let Some(path) = row.split_ascii_whitespace().nth(4) else {
            continue;
        };
        let p = path.replace("\\040", " ");
        if p == mount {
            if found {
                return false;
            }
            found = true;
        } else if p != "/"
            && Path::new(mount).starts_with(&p)
            && !row
                .split_once(" - ")
                .is_some_and(|(_, fs)| fs.starts_with("tmpfs "))
        {
            return false;
        }
    }
    found
}
#[cfg(target_os = "linux")]
fn volumes() -> Vec<StorageHint> {
    use std::io::Read;
    let mut data = Vec::new();
    let Ok(file) = std::fs::File::open("/proc/self/mountinfo") else {
        return vec![];
    };
    if file.take(1_048_577).read_to_end(&mut data).is_err() || data.len() > 1_048_576 {
        return vec![];
    }
    let rows = data
        .split(|&b| b == b'\n')
        .filter_map(|r| std::str::from_utf8(r).ok())
        .collect::<Vec<_>>();
    rows.iter()
        .filter_map(|row| linux(row))
        .take(32)
        .filter(|mount| unstacked(&rows, mount))
        .filter_map(|mount| {
            let dir = Directory::absolute(Path::new(&mount)).ok()?;
            let (_, free) = dir.available().ok()?;
            Some(StorageHint {
                mount,
                free,
                recommended: free > 2u64 << 30 && dir.usb_storage_hint(),
            })
        })
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn volumes() -> Vec<StorageHint> {
    vec![]
}

fn rank(hints: &mut Vec<StorageHint>) {
    hints.sort_by_key(|v| std::cmp::Reverse(v.free));
    let mut selected = false;
    for hint in hints.iter_mut() {
        hint.recommended = !selected && hint.recommended && hint.free > 2u64 << 30;
        selected |= hint.recommended;
    }
    hints.sort_by_key(|v| !v.recommended);
    hints.truncate(12);
}

pub fn storage_hints() -> Vec<StorageHint> {
    let mut hints = volumes();
    rank(&mut hints);
    if let Ok((_, free)) = Directory::absolute(Path::new("/")).and_then(|dir| dir.available()) {
        hints.push(StorageHint {
            mount: "/".into(),
            recommended: false,
            free,
        });
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pick_only_one_supported_drive_above_reserve() {
        let hint = |free: u64, recommended| StorageHint {
            mount: free.to_string(),
            free: free << 30,
            recommended,
        };
        let mut rows = vec![
            hint(2, true),
            hint(9, true),
            hint(500, false),
            hint(4, true),
        ];
        rank(&mut rows);
        assert_eq!(
            rows,
            [
                hint(9, true),
                hint(500, false),
                hint(4, false),
                hint(2, false)
            ]
        );
        let mut none = vec![hint(2, true), hint(10, false)];
        rank(&mut none);
        assert!(!none.iter().any(|h| h.recommended));
    }

    #[test]
    fn filter_mounts() {
        let row = "/dev/disk4s1 123456 10 23456 10%   /Volumes/Travel Data";
        let Some(hint) = apple(row) else { panic!() };
        assert_eq!(hint.mount, "/Volumes/Travel Data");
        assert_eq!(hint.free, 23456 * 1024);
        for bad in [
            "../External",
            "sub/path",
            "bad\x1b",
            "bad\u{202e}",
            "bad\u{2028}",
        ] {
            assert!(apple(&row.replace("Travel Data", bad)).is_none());
        }
        assert!(apple(&row.replace("23456 ", "18446744073709551615 ")).is_none());
        let mount = "34 25 8:2 / /run/media/user/My\\040Drive rw,nosuid - ext4 /dev/sdb2 rw";
        assert_eq!(linux(mount).as_deref(), Some("/run/media/user/My Drive"));
        let tmp = "1 0 0:1 / /run rw - tmpfs tmpfs rw";
        let name = "/run/media/user/My Drive";
        assert!(unstacked(&[tmp, mount], name));
        assert!(!unstacked(&[mount, mount], name));
        assert!(!unstacked(&[mount, &tmp.replace("tmpfs", "autofs")], name));
        for (from, to) in [
            ("ext4", "nfs"),
            ("ext4", "autofs"),
            ("rw", "ro"),
            ("/dev/", "host:/"),
            ("/run/media/", "/home/"),
            (" / ", " /sub "),
        ] {
            assert!(linux(&mount.replace(from, to)).is_none());
        }
    }
}
