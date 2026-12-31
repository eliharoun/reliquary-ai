//! Owner-only permission on one disposable program. The watcher verifies the
//! publisher, authenticated inventory and launch authority separately.
use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::FileExt;

#[cfg(target_os = "linux")]
fn server_mount(flags: fs::StatVfsMountFlags) -> Result<()> {
    use fs::StatVfsMountFlags as Flags;
    ensure(!flags.intersects(Flags::NOEXEC | Flags::RDONLY))
}

#[cfg(any(target_os = "linux", test))]
fn server_profile(home: &Directory) -> Result<()> {
    // A private profile may be readable but not writable. Creating and
    // checking session children needs all three owner permissions.
    home.require_local_write()?;
    ensure(home.file.metadata()?.mode() & 0o777 == 0o700)
}

#[cfg(target_os = "linux")]
impl Directory {
    /// Check the held profile directory where a private server would be
    /// staged. Passive cache copies and vault storage do not need execution.
    pub fn require_server_storage(&self) -> Result<()> {
        server_profile(self)?;
        server_mount(fs::fstatvfs(&self.file)?.f_flag)?;
        self.verify()
    }
}

#[test]
fn linux_server_profile_requires_owner_access() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = crate::fsx::temporary()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    server_profile(&home)?;
    for mode in [
        Mode::RUSR | Mode::XUSR,
        Mode::RUSR | Mode::WUSR,
        Mode::WUSR | Mode::XUSR,
    ] {
        fs::fchmod(&home.file, mode)?;
        home.require_local_write()?;
        assert!(server_profile(&home).is_err());
        #[cfg(target_os = "linux")]
        assert!(home.require_server_storage().is_err());
    }
    fs::fchmod(&home.file, Mode::RWXU)?;
    server_profile(&home)?;
    assert!(home.entries()?.is_empty());
    std::fs::remove_dir(tmp.join(name))?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_session_storage_rejects_either_mount_restriction() -> Result<()> {
    use fs::StatVfsMountFlags as Flags;
    for other in [Flags::empty(), Flags::NODEV | Flags::NOSUID] {
        server_mount(other)?;
        for denied in [Flags::NOEXEC, Flags::RDONLY, Flags::NOEXEC | Flags::RDONLY] {
            assert!(server_mount(other | denied).is_err());
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a private empty directory on a writable noexec mount"]
fn noexec_profile_permits_storage_only() -> Result<()> {
    let path = std::env::var_os("RLQ_TEST_NOEXEC").ok_or(INVALID)?;
    let dir = Directory::absolute(std::path::Path::new(&path))?;
    dir.require_local_write()?;
    let flags = fs::fstatvfs(&dir.file)?.f_flag;
    assert!(flags.contains(fs::StatVfsMountFlags::NOEXEC));
    assert!(!flags.contains(fs::StatVfsMountFlags::RDONLY));
    assert!(dir.require_server_storage().is_err());
    assert!(dir.entries()?.is_empty());
    dir.verify()
}

#[cfg(any(target_os = "linux", test))]
fn elf_header(header: &[u8; 32], arch: &str) -> bool {
    let machine = match arch {
        "x86_64" => 62,
        "aarch64" => 183,
        _ => return false,
    };
    header.starts_with(b"\x7fELF\x02\x01\x01")
        && matches!(header.get(7), Some(0 | 3))
        && matches!(header.get(16), Some(2 | 3))
        && header.get(17..24) == Some(&[0, machine, 0, 1, 0, 0, 0])
        && header
            .get(24..32)
            .is_some_and(|entry| entry.iter().any(|b| *b != 0))
}

#[test]
fn linux_session_requires_native_entry() -> Result<()> {
    for (arch, machine) in [("x86_64", 62), ("aarch64", 183)] {
        let mut header = [0; 32];
        header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        header[16..24].copy_from_slice(&[3, 0, machine, 0, 1, 0, 0, 0]);
        assert!(!elf_header(&header, arch));
        header[25] = 1;
        assert!(elf_header(&header, arch));
        for index in [0, 4, 5, 6, 7, 16, 18, 20] {
            let mut changed = header;
            *changed.get_mut(index).ok_or(INVALID)? = 255;
            assert!(!elf_header(&changed, arch));
        }
    }
    Ok(())
}

fn image(
    file: &File,
    stamp: Stamp,
    digest: &str,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<()> {
    ensure(Stamp::read(file)? == stamp)?;
    let mut header = [0; 32];
    file.read_exact_at(&mut header, 0)?;
    // MH_MAGIC_64, arm64, subtype ALL, MH_EXECUTE. Never arm a dylib.
    #[cfg(target_os = "macos")]
    ensure(header.starts_with(&[0xcf, 0xfa, 0xed, 0xfe, 12, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0]))?;
    #[cfg(target_os = "linux")]
    {
        ensure(elf_header(&header, std::env::consts::ARCH))?;
        server_mount(fs::fstatvfs(file)?.f_flag)?;
    }
    let mut bytes = [0; 65536];
    let mut hash = Sha256::new();
    let mut offset = 0;
    while offset < stamp.len {
        if cancelled() {
            return Err(Failure::io(io::ErrorKind::Interrupted));
        }
        let n = (stamp.len - offset).min(bytes.len() as u64) as usize;
        let part = bytes.get_mut(..n).ok_or(INVALID)?;
        file.read_exact_at(part, offset)?;
        hash.update(part);
        offset += n as u64;
    }
    ensure(
        crate::records::hex_digest(hash.finalize().into()) == digest && Stamp::read(file)? == stamp,
    )
}

enum Program {
    Server,
    #[cfg(target_os = "macos")]
    Quantizer,
}

impl SessionTree {
    /// No arbitrary mode, external path or permission change on a cache file.
    pub fn arm_session_server(
        &mut self,
        root: &std::path::Path,
        relative: &str,
        expected: Stamp,
        digest: &str,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Stamp> {
        self.arm_program(Program::Server, root, relative, expected, digest, cancelled)
    }

    /// The sizing tool has a separate permission request from a server.
    #[cfg(target_os = "macos")]
    pub fn arm_session_quantizer(
        &mut self,
        root: &std::path::Path,
        relative: &str,
        expected: Stamp,
        digest: &str,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Stamp> {
        self.arm_program(
            Program::Quantizer,
            root,
            relative,
            expected,
            digest,
            cancelled,
        )
    }

    fn arm_program(
        &mut self,
        program: Program,
        root: &std::path::Path,
        relative: &str,
        expected: Stamp,
        digest: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Stamp> {
        ensure(!self.sealed && self.files.get(relative) == Some(&expected))?;
        self.verify(root)?;
        let (parent, leaf) = self.root.parent_of(relative, false)?;
        ensure(match program {
            Program::Server => leaf == "llama-server",
            #[cfg(target_os = "macos")]
            Program::Quantizer => leaf == "llama-quantize",
        })?;
        parent.require_private_data(leaf)?;
        let file = parent.read(leaf)?;
        image(&file, expected, digest, &mut cancelled)?;
        parent.same(leaf, &file)?;
        if cancelled() {
            return Err(Failure::io(io::ErrorKind::Interrupted));
        }
        let held = file.try_clone()?;
        let name = relative.to_owned();
        fs::fchmod(&file, Mode::RUSR | Mode::XUSR)?;
        self.program = Some((name, held));
        self.sealed = true;
        let result = (|| {
            let stamp = Stamp::read(&file)?;
            ensure(
                Stamp {
                    changed: expected.changed,
                    ..stamp
                } == expected,
            )?;
            *self.files.get_mut(relative).ok_or(INVALID)? = stamp;
            image(&file, stamp, digest, &mut cancelled)?;
            self.verify(root)?;
            Ok(stamp)
        })();
        if result.is_err() {
            self.disarm_session_server()?;
        }
        result
    }

    #[cfg(target_os = "macos")]
    pub fn disarm_session_quantizer(&mut self) -> Result<Option<Stamp>> {
        self.disarm_session_server()
    }

    // Revoke on the original descriptor even if a name or ancestor moved.
    // Never adopt a changed file into the set authorised for deletion.
    pub fn disarm_session_server(&mut self) -> Result<Option<Stamp>> {
        let Some((name, file)) = &self.program else {
            return Ok(None);
        };
        let before = Stamp::read(file);
        let mode = file.metadata().map(|m| m.mode() & 0o7777);
        fs::fchmod(file, PRIVATE)?;
        let after = Stamp::read(file)?;
        let stamp = self.files.get_mut(name).ok_or(INVALID)?;
        ensure(
            mode? == 0o500
                && before? == *stamp
                && Stamp {
                    changed: stamp.changed,
                    ..after
                } == *stamp
                && file.metadata()?.mode() & 0o7777 == 0o600,
        )?;
        *stamp = after;
        self.program = None;
        Ok(Some(after))
    }
}

#[cfg(target_os = "macos")]
#[test]
fn session_quantizer_lease() -> Result<()> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = crate::fsx::temporary()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    let base = tmp.join(&name);
    // Inert arm64 Mach-O headers only, no commands or instructions.
    let mut header = vec![0xcf, 0xfa, 0xed, 0xfe, 12, 0, 0, 1, 0, 0, 0, 0];
    let tool = "bin/llama-quantize";
    let server = "bin/llama-server";
    for case in [
        "normal", "drop", "remove", "cancel", "late", "dylib", "digest",
    ] {
        header.truncate(12);
        header.push(if case == "dylib" { 6 } else { 2 });
        header.resize(32, 0);
        home.put_new(case, &header)?;
        let digest = crate::records::digest(&header);
        let source = Stamp::read(&home.read(case)?)?;
        let mut tree = SessionTree::new(&home)?;
        let path = base.join(tree.name());
        for leaf in [tool, server, "llama-quantize.dylib"] {
            tree.copy(leaf, home.read(case)?, source, &digest, || false)?;
        }
        let stamp = tree.data_stamp(tool)?;
        let other = tree.data_stamp(server)?;
        let library = tree.data_stamp("llama-quantize.dylib")?;
        let file = tree.root.read_path(tool)?;
        let mode = || file.metadata().map(|m| m.mode() & 0o7777);
        assert!(
            tree.arm_session_server(&path, tool, stamp, &digest, || false)
                .is_err()
        );
        for (leaf, expected) in [
            (server, other),
            ("llama-quantize.dylib", library),
            (tool, source),
        ] {
            assert!(
                tree.arm_session_quantizer(&path, leaf, expected, &digest, || false)
                    .is_err()
            );
        }
        let pin = if case == "digest" { "bad" } else { &digest };
        let result = tree.arm_session_quantizer(&path, tool, stamp, pin, || {
            case == "cancel" || (case == "late" && mode().ok() == Some(0o500))
        });
        if matches!(case, "cancel" | "late") {
            assert_eq!(result, Err(Failure::io(io::ErrorKind::Interrupted)));
        } else if matches!(case, "dylib" | "digest") {
            assert!(result.is_err());
        } else {
            assert_eq!(result?, Stamp::read(&file)?);
            assert_eq!(mode()?, 0o500);
            assert!(
                tree.arm_session_server(&path, server, other, &digest, || false)
                    .is_err()
            );
            tree.root
                .child("bin")?
                .require_private_data("llama-server")?;
            tree.root.require_private_data("llama-quantize.dylib")?;
            if case == "normal" {
                let post = tree.disarm_session_quantizer()?.ok_or(INVALID)?;
                assert_eq!(post, Stamp::read(&file)?);
                assert_eq!(tree.disarm_session_server()?, None);
                assert!(
                    tree.arm_session_quantizer(&path, tool, post, &digest, || false)
                        .is_err()
                );
            }
        }
        if !matches!(case, "drop" | "remove") {
            assert_eq!(mode()?, 0o600);
        }
        tree.verify(&path)?;
        if case != "drop" {
            tree.remove()?;
        }
        drop(tree);
        assert_eq!(mode()?, 0o600);
        assert!(!path.exists());
        assert_eq!(Stamp::read(&home.read(case)?)?, source);
    }
    std::fs::remove_dir_all(base)?;
    Ok(())
}

#[test]
fn session_server_lease() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let tmp = std::env::temp_dir().canonicalize()?;
    let name = crate::fsx::temporary()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    let base = tmp.join(&name);
    // Header-shaped inert data only. The filesystem layer never launches it.
    #[cfg(target_os = "linux")]
    let mut bytes = {
        let mut elf = Vec::from(b"\x7fELF\x02\x01\x01".as_slice());
        elf.resize(16, 0);
        elf.extend([
            3,
            0,
            if cfg!(target_arch = "x86_64") {
                62
            } else {
                183
            },
            0,
            1,
            0,
            0,
            0,
            0,
            1,
        ]);
        elf
    };
    #[cfg(target_os = "macos")]
    let mut bytes = vec![0xcf, 0xfa, 0xed, 0xfe, 12, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0];
    bytes.resize(64, 0);
    home.put_new("source", &bytes)?;
    home.put_new("other", b"GGUF")?;
    let source = Stamp::read(&home.read("source")?)?;
    let digest = crate::records::digest(&bytes);
    let leaf = "bin/llama-server";
    for case in [
        "normal", "health", "swap", "extra", "wrong", "cancel", "late", "alter", "link", "model",
    ] {
        let mut tree = SessionTree::new(&home)?;
        let path = base.join(tree.name());
        let file = path.join(leaf);
        if case == "model" {
            let f = home.read("other")?;
            let m = Stamp::read(&f)?;
            tree.copy(leaf, f, m, &crate::records::digest(b"GGUF"), || false)?;
        } else {
            tree.copy(leaf, home.read("source")?, source, &digest, || false)?;
        }
        tree.copy("lib.dylib", home.read("source")?, source, &digest, || false)?;
        let server = File::open(&file)?;
        let stamp = Stamp::read(&server)?;
        let mode = || server.metadata().map(|m| m.mode() & 0o7777);
        assert!(
            tree.arm_session_server(
                &path,
                "lib.dylib",
                Stamp::read(&File::open(path.join("lib.dylib"))?)?,
                &digest,
                || false
            )
            .is_err()
        );
        assert!(
            tree.arm_session_server(&path, leaf, source, &digest, || false)
                .is_err()
        );
        if case == "link" {
            std::fs::hard_link(&file, base.join("alias"))?;
        }
        let pin = match case {
            "wrong" => "bad",
            "model" => &crate::records::digest(b"GGUF"),
            _ => &digest,
        };
        let result = tree.arm_session_server(&path, leaf, stamp, pin, || {
            case == "cancel" || (case == "late" && mode().ok() == Some(0o500))
        });
        if matches!(case, "wrong" | "model" | "cancel" | "late" | "link") {
            assert!(result.is_err());
            assert_eq!(mode()?, 0o600);
            continue;
        }
        let live = result?;
        assert_eq!(mode()?, 0o500);
        assert_eq!(live, Stamp::read(&server)?);
        assert!(
            tree.arm_session_server(&path, leaf, live, &digest, || false)
                .is_err()
        );
        assert!(
            tree.copy("new", home.read("source")?, source, &digest, || false)
                .is_err()
        );
        tree.verify(&path)?;
        assert_eq!(path.join("lib.dylib").metadata()?.mode() & 0o7777, 0o600);
        assert_eq!(Stamp::read(&home.read("source")?)?, source);
        match case {
            "swap" => {
                std::fs::rename(&file, base.join("moved"))?;
                tree.root.child("bin")?.put_new("llama-server", &bytes)?;
            }
            "extra" => tree.root.put_new("extra", b"external")?,
            "alter" => std::fs::set_permissions(
                &file,
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )?,
            _ => {}
        }
        if case == "health" {
            let post = tree
                .disarm_session_server()?
                .ok_or("missing armed server")?;
            assert_eq!(post, Stamp::read(&server)?);
            assert_eq!(mode()?, 0o600);
            assert_eq!(tree.disarm_session_server()?, None);
            assert!(
                tree.arm_session_server(&path, leaf, post, &digest, || false)
                    .is_err()
            );
            assert!(
                tree.copy("after", home.read("source")?, source, &digest, || false)
                    .is_err()
            );
            tree.verify(&path)?;
        }
        if matches!(case, "normal" | "health") {
            tree.remove()?;
            assert!(!path.exists());
        } else {
            assert!(tree.verify(&path).is_err());
            assert!(tree.remove().is_err());
            assert!(file.exists());
        }
        drop(tree);
        assert_eq!(mode()?, 0o600);
    }
    std::fs::remove_dir_all(base)?;
    Ok(())
}
