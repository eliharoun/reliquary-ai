//! Bounded Linux executable mapping snapshots. The authenticated child stays
//! unreaped during inspection. Never put a raw map or path in an error.
use std::collections::{BTreeMap, BTreeSet};

const MAX: usize = 2 << 20;
type Identity = (u32, u32, u64);

// A single read avoids combining different address-space observations.
// A second read may confirm EOF only.
fn snapshot(mut maps: impl std::io::Read) -> Option<Vec<u8>> {
    let mut bytes = vec![0; MAX + 1];
    let n = maps.read(&mut bytes).ok()?;
    if n == 0 || n > MAX || maps.read(&mut [0]).ok()? != 0 {
        return None;
    }
    bytes.truncate(n);
    Some(bytes)
}

#[test]
fn reject_split_maps() {
    use std::io::Read;
    let one = &b"first\n"[..];
    let two = &b"second\n"[..];
    assert_eq!(snapshot(one).as_deref(), Some(one));
    assert!(snapshot(one.chain(two)).is_none());
    assert!(snapshot(std::io::empty()).is_none());
    assert!(snapshot(std::io::repeat(1)).is_none());
}

fn hex(s: &str) -> Option<u64> {
    if s.len() > 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(s, 16).ok()
}

fn review(
    bytes: &[u8],
    program: &str,
    loader: &str,
    allowed: &BTreeMap<String, Identity>,
    required: &BTreeSet<String>,
    x64: bool,
) -> Option<()> {
    if bytes.len() > MAX || !bytes.ends_with(b"\n") || bytes.contains(&0) {
        return None;
    }
    let mut end = 0;
    let mut images = BTreeSet::new();
    let mut vdso = false;
    let mut vsyscall = false;
    for (i, line) in std::str::from_utf8(bytes)
        .ok()?
        .split_terminator('\n')
        .enumerate()
    {
        if i >= 16384 || line.len() > 8192 || line.chars().any(char::is_control) {
            return None;
        }
        let mut cols = line.splitn(6, ' ');
        let (lo, hi) = cols.next()?.split_once('-')?;
        let start = hex(lo)?;
        let stop = hex(hi)?;
        if start >= stop || start < end {
            return None;
        }
        end = stop;
        let [
            b'r' | b'-',
            write @ (b'w' | b'-'),
            exec @ (b'x' | b'-'),
            kind @ (b'p' | b's'),
        ] = cols.next()?.as_bytes()
        else {
            return None;
        };
        let offset = hex(cols.next()?)?;
        let (major, minor) = cols.next()?.split_once(':')?;
        let inode = cols.next()?;
        if inode.len() > 20 || !inode.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id: Identity = (
            hex(major)?.try_into().ok()?,
            hex(minor)?.try_into().ok()?,
            inode.parse().ok()?,
        );
        if *exec != b'x' {
            continue;
        }
        if *write == b'w' || *kind != b'p' {
            return None;
        }
        let name = cols.next()?.trim_start_matches(' ');
        match name {
            "[vdso]" if !vdso && id == (0, 0, 0) && offset == 0 => vdso = true,
            "[vsyscall]"
                if x64
                    && !vsyscall
                    && id == (0, 0, 0)
                    && offset == 0
                    && start == 0xffffffffff600000
                    && stop == 0xffffffffff601000 =>
            {
                vsyscall = true
            }
            _ if name.starts_with('/') && id.2 != 0 && allowed.get(name) == Some(&id) => {
                images.insert(name);
            }
            _ => return None,
        }
    }
    (images.contains(program)
        && images.contains(loader)
        && required.iter().all(|p| images.contains(p.as_str())))
    .then_some(())
}

#[test]
fn executable_map_contract() {
    let app = "/private/session one/server";
    let lib = "/private/session one/leaf.so";
    let ld = "/usr/lib/ld-linux-x86-64.so.2";
    let allowed = BTreeMap::from([
        (app.into(), (8, 16, 21)),
        (lib.into(), (8, 16, 22)),
        (ld.into(), (8, 1, 23)),
    ]);
    let program = format!("1000-2000 r-xp 0000 08:10 21    {app}\n");
    let library = format!("2000-3000 r-xp 1000 08:10 22    {lib}\n");
    let loader = format!("4000-5000 r-xp 0000 08:01 23    {ld}\n");
    let base = format!("{program}{library}3000-4000 rw-p 0000 00:00 0\n{loader}");
    let valid = format!(
        "{base}5000-6000 r--p 0000 08:10 24   /model.gguf\n6000-7000 r-xp 0000 00:00 0 [vdso]\nffffffffff600000-ffffffffff601000 --xp 0000 00:00 0 [vsyscall]\n"
    );
    let required = BTreeSet::from([lib.to_owned()]);
    let accepts = |s: &str| review(s.as_bytes(), app, ld, &allowed, &required, true).is_some();
    assert!(accepts(&valid));
    assert!(review(base.as_bytes(), app, ld, &allowed, &required, false).is_some());
    assert!(review(valid.as_bytes(), app, ld, &allowed, &required, false).is_none());
    for bad in [
        valid.replace(&library, ""),
        base.replace(&loader, ""),
        base.replace(&program, ""),
        base.replace("08:10", "08:11"),
        base.replace(" 22 ", " 21 "),
        base.replace("leaf.so", "leaf.so (deleted)"),
        base.replace("leaf.so", "./leaf.so"),
        base.replace("r-xp", "rwxp"),
        base.replace("r-xp", "r-xs"),
        base.replace("rw-p", "r-xp"),
        valid.replace("r--p", "r-xp"),
        valid.replace("[vdso]", "[anon]"),
        base.replace("2000-3000", "1fff-3000"),
        base.replace("08:01", "100000000:01"),
        base.replace("08:01", "08:01\\n"),
        base.trim_end().into(),
        base.replace("leaf.so", "leaf\0.so"),
    ] {
        assert!(!accepts(&bad));
    }
    assert!(review(&vec![0; MAX + 1], app, ld, &allowed, &required, true).is_none());
}

#[cfg(target_os = "linux")]
mod native {
    use super::super::{Job, Reason};
    use super::*;
    use rustix::fs::{self, AtFlags, Mode, OFlags};
    use std::{fs::File, os::unix::ffi::OsStrExt};

    fn identity(dev: u64, ino: u64) -> Identity {
        (fs::major(dev), fs::minor(dev), ino)
    }

    impl Job {
        pub(in crate::supervision::assets) async fn inspect_images(&self) -> Result<(), Reason> {
            self.alive()?;
            self.linux_snapshot().ok_or(Reason::Identity)?;
            self.alive()
        }

        fn linux_snapshot(&self) -> Option<()> {
            let files = &self.assets.files;
            let program = files.first()?;
            let (system, loader) = crate::supervision::linux_files::Policy::system().ok()?;
            let loader = loader.to_str()?;
            let mut allowed = BTreeMap::new();
            for (path, grant) in system.entries() {
                allowed.insert(
                    path.to_str()?.to_owned(),
                    identity(grant.id.device, grant.id.inode),
                );
            }
            for held in files.iter().filter(|f| f.code) {
                let id = identity(held.stamp.device, held.stamp.inode);
                if allowed.insert(held.path.to_str()?.to_owned(), id).is_some() {
                    return None;
                }
            }

            let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
            let proc = fs::open("/proc", flags | OFlags::DIRECTORY, Mode::empty()).ok()?;
            if fs::fstatfs(&proc).ok()?.f_type != fs::PROC_SUPER_MAGIC {
                return None;
            }
            let child = fs::openat(
                &proc,
                self.pid().to_string(),
                flags | OFlags::DIRECTORY,
                Mode::empty(),
            )
            .ok()?;
            if fs::fstatfs(&child).ok()?.f_type != fs::PROC_SUPER_MAGIC {
                return None;
            }
            let executable = || {
                let name = fs::readlinkat(&child, "exe", Vec::new()).ok()?;
                let meta = fs::statat(&child, "exe", AtFlags::empty()).ok()?;
                (name.as_bytes() == program.path.as_os_str().as_bytes()
                    && meta.st_dev == program.stamp.device
                    && meta.st_ino == program.stamp.inode)
                    .then_some(())
            };
            executable()?;
            let maps = File::from(fs::openat(&child, "maps", flags, Mode::empty()).ok()?);
            if fs::fstatfs(&maps).ok()?.f_type != fs::PROC_SUPER_MAGIC {
                return None;
            }
            review(
                &snapshot(maps)?,
                program.path.to_str()?,
                loader,
                &allowed,
                &self.assets.required,
                cfg!(target_arch = "x86_64"),
            )?;
            executable()
        }
    }
}
