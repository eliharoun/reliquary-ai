//! Linux kernel exFAT only. Synthetic permissions are never host-key evidence.
fn eligible(data: &str, mount_id: u64, device: &str, uid: u32) -> bool {
    if uid == 0 || mount_id == 0 || !data.ends_with('\n') || data.len() > 1 << 20 {
        return false;
    }
    let mut found = false;
    let owner = format!("uid={uid}");
    let id = mount_id.to_string();
    for line in data.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            return false;
        };
        let mut fields = left.split(' ');
        let current = fields.next();
        let Some(dev) = fields.nth(1) else {
            return false;
        };
        if current != Some(id.as_str()) && dev != device {
            continue;
        }
        // Do not accept subtrees, duplicate identifiers or a second mount
        // of the same volume with different access restrictions.
        if found || current != Some(id.as_str()) || dev != device || fields.next() != Some("/") {
            return false;
        }
        let Some(flags) = fields.nth(1) else {
            return false;
        };
        let mut parts = right.split(' ');
        if parts.next() != Some("exfat") {
            return false;
        }
        let Some(options) = parts.nth(1) else {
            return false;
        };
        if parts.next().is_some()
            || !matches_options(
                flags,
                &["rw", "nodev", "nosuid", "noexec"],
                &["dev", "exec", "suid", "ro"],
            )
            || !matches_options(
                options,
                &[
                    "rw",
                    &owner,
                    "fmask=0177",
                    "dmask=0077",
                    "iocharset=utf8",
                    "errors=remount-ro",
                ],
                &["ro", "allow_utime", "umask"],
            )
        {
            return false;
        }
        found = true;
    }
    found
}

fn matches_options(text: &str, required: &[&str], denied: &[&str]) -> bool {
    let mut keys = std::collections::BTreeSet::new();
    text.split(',').all(|item| {
        let key = item.split_once('=').map_or(item, |(key, _)| key);
        !key.is_empty() && !denied.contains(&key) && keys.insert(key)
    }) && required
        .iter()
        .all(|value| text.split(',').any(|item| item == *value))
}

#[cfg(target_os = "linux")]
use super::*;

#[cfg(target_os = "linux")]
pub(super) const MAGIC: u64 = 0x2011bab0;

#[cfg(target_os = "linux")]
pub(super) fn check(dir: &Directory) -> Result<u64> {
    let flags = fs::fstatvfs(&dir.file)?.f_flag;
    use fs::StatVfsMountFlags as Flags;
    ensure(flags.contains(Flags::NOEXEC | Flags::NOSUID | Flags::NODEV))?;
    if flags.contains(Flags::RDONLY) {
        return Err(Failure::io(io::ErrorKind::ReadOnlyFilesystem));
    }
    let meta = dir.file.metadata()?;
    ensure(meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o7777 == 0o700)?;
    mount(&dir.file)
}

#[cfg(target_os = "linux")]
pub(super) fn review(dir: &Directory) -> Result<u64> {
    ensure(fs::fstatfs(&dir.file)?.f_type as u64 == MAGIC)?;
    let id = check(dir)?;
    let dev = dir.identity.device;
    let name = format!("{}:{}", fs::major(dev), fs::minor(dev));
    let info = File::from(fs::open(
        "/proc/thread-self/mountinfo",
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        Mode::empty(),
    )?);
    ensure(fs::fstatfs(&info)?.f_type == fs::PROC_SUPER_MAGIC && info.metadata()?.is_file())?;
    let mut text = String::new();
    info.take((1 << 20) + 1).read_to_string(&mut text)?;
    ensure(eligible(
        &text,
        id,
        &name,
        rustix::process::geteuid().as_raw(),
    ))?;
    ensure(check(dir)? == id)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    const LINE: &str = "82 33 8:17 / /media/drive\\040one rw,nosuid,nodev,noexec,relatime shared:2 - exfat /dev/sdb1 rw,uid=1000,gid=1000,fmask=0177,dmask=0077,iocharset=utf8,errors=remount-ro\n";
    #[test]
    fn strict_exfat_mount_evidence() {
        let allow = |data: &str| eligible(data, 82, "8:17", 1000);
        assert!(allow(LINE));
        assert!(allow(&format!(
            "{}{}",
            LINE.replace("82 33 8:17", "81 33 8:16"),
            LINE
        )));
        for (from, to) in [
            ("82 ", "83 "),
            ("8:17", "8:18"),
            (" / ", " /subdir "),
            ("exfat", "fuseblk"),
            ("rw,", "ro,"),
            ("nosuid", "suid"),
            ("nodev", "dev"),
            ("noexec", "exec"),
            ("uid=1000", "uid=1001"),
            ("uid=1000", "uid=1000,uid=0"),
            ("0177", "0077"),
            ("0077", "0022"),
            ("utf8", "iso8859-1"),
            ("remount-ro", "continue"),
            ("remount-ro", "remount-ro,allow_utime=0022"),
            ("\n", ""),
            (" - ", "  "),
            ("noexec", "noexec,exec"),
        ] {
            assert!(!allow(&LINE.replace(from, to)), "{from} -> {to}");
        }
        assert!(!allow(&LINE.repeat(2)));
        assert!(!allow(&format!(
            "{}{}",
            LINE.replace("82 33", "83 33"),
            LINE
        )));
        assert!(!eligible(&LINE.replace("uid=1000", "uid=0"), 82, "8:17", 0));
    }
}
