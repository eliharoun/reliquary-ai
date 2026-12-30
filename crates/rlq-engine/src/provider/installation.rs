use rlq_vault::fsx::{Directory, Object, Stamp};
use std::{fs::File, os::unix::fs::MetadataExt, path::Path};

/// Local files from the tested Ollama installation. This does not establish
/// which process is listening on the service port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OllamaInstallation {
    directory: Object,
    command: Stamp,
    runner: Stamp,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl OllamaInstallation {
    const ROOT: &str = "/Applications/Ollama.app/Contents/Resources";

    pub fn capture() -> Option<Self> {
        Self::inspect(
            Path::new(Self::ROOT),
            (
                49_959_984,
                "5f0e245e8369a66b7b24654c51c8ec95f3eab9a1e263f6e95e20d2d4374b8e26",
            ),
            (
                17_871_808,
                "3976db37fb4495d2523223e4d67129ddb240473a91c14a8fc0d31b2820cde2d5",
            ),
        )
    }

    pub fn unchanged(&self) -> bool {
        self.matches_folder(Path::new(Self::ROOT))
    }
}

fn executable(file: &File) -> Option<Stamp> {
    let stamp = Stamp::read(file).ok()?;
    let mode = file.metadata().ok()?.mode();
    (mode & 0o100 != 0 && mode & 0o6022 == 0).then_some(stamp)
}

impl OllamaInstallation {
    fn open(folder: &Path) -> Option<(Self, File, File)> {
        let dir = Directory::absolute(folder).ok()?;
        let command = dir.read("ollama").ok()?;
        let runner = dir.read("llama-server").ok()?;
        let pair = Self {
            directory: dir.identity(),
            command: executable(&command)?,
            runner: executable(&runner)?,
        };
        Some((pair, command, runner))
    }

    fn matches_folder(&self, folder: &Path) -> bool {
        Self::open(folder).is_some_and(|(current, _, _)| current == *self)
    }

    fn inspect(folder: &Path, cli: (u64, &str), server: (u64, &str)) -> Option<Self> {
        let (pair, command, runner) = Self::open(folder)?;
        if pair.command.len != cli.0 || pair.runner.len != server.0 {
            return None;
        }
        crate::archive::readback(&command, cli.0, Some(cli.1)).ok()?;
        crate::archive::readback(&runner, server.0, Some(server.1)).ok()?;
        // Compare both held files and both freshly resolved names after the
        // slower hash checks, even if one was replaced with identical bytes.
        (executable(&command)? == pair.command
            && executable(&runner)? == pair.runner
            && pair.matches_folder(folder))
        .then_some(pair)
    }
}

#[test]
fn installed_cli_needs_exact_regular_executable() -> std::io::Result<()> {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| std::io::ErrorKind::Other)?;
    let root = std::env::temp_dir()
        .canonicalize()?
        .join(rlq_vault::records::digest(&nonce));
    let dir = root.join("Resources");
    fs::create_dir(&root)?;
    fs::create_dir(&dir)?;
    let command = rlq_vault::records::digest(b"inert");
    let runner = rlq_vault::records::digest(b"engine");
    let inspect = || OllamaInstallation::inspect(&dir, (5, &command), (6, &runner));
    let files = [
        (dir.join("ollama"), "inert"),
        (dir.join("llama-server"), "engine"),
    ];
    let install = || -> std::io::Result<()> {
        for (path, bytes) in &files {
            assert!(inspect().is_none());
            fs::write(path, bytes)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    };
    install()?;
    for (path, bytes) in &files {
        let approved = inspect().ok_or(std::io::ErrorKind::InvalidData)?;
        assert!(approved.matches_folder(&dir));
        fs::rename(path, dir.join("old"))?;
        fs::write(path, bytes)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        assert!(inspect().is_some());
        assert!(!approved.matches_folder(&dir));
        for mode in [0o600, 0o777] {
            let approved = inspect().ok_or(std::io::ErrorKind::InvalidData)?;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
            assert!(!approved.matches_folder(&dir));
            assert!(inspect().is_none());
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
        fs::write(path, vec![0; bytes.len()])?;
        assert!(inspect().is_none());
        fs::remove_file(path)?;
        symlink("old", path)?;
        assert!(inspect().is_none());
        fs::remove_file(path)?;
        fs::hard_link(dir.join("old"), path)?;
        assert!(inspect().is_none());
        fs::remove_file(dir.join("old"))?;
    }
    let approved = inspect().ok_or(std::io::ErrorKind::InvalidData)?;
    fs::rename(&dir, root.join("previous"))?;
    fs::create_dir(&dir)?;
    install()?;
    assert!(inspect().is_some());
    assert!(!approved.matches_folder(&dir));
    fs::remove_dir_all(root)?;
    Ok(())
}
