//! Import previews only. Execution requires installed-version qualification,
//! an approved destination outside the vault and fresh checked file handles.

use std::io::Read;

#[derive(Clone, Copy)]
pub enum Mode {
    Ollama,
    LmCopy,
    LmConnected,
}
pub struct Preview {
    pub arguments: Vec<String>,
    pub modelfile: Option<String>,
    pub weight_copy_bytes: u64,
    pub requires_drive: bool,
    digest: String,
    size: u64,
}
fn atom(s: &str) -> bool {
    s.len() <= 96
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl Preview {
    pub fn new(
        mode: Mode,
        path: &str,
        publisher: &str,
        model: &str,
        size: u64,
        digest: &str,
    ) -> Option<Self> {
        if !atom(publisher)
            || !atom(model)
            || size == 0
            || size == u64::MAX
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return None;
        }
        let relative = path.strip_prefix('/')?;
        if !rlq_vault::paths::valid(relative)
            || !relative.ends_with(".gguf")
            // LM Studio receives one path argument. Ollama embeds it in a Modelfile.
            || !relative.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c)
                || (!matches!(mode, Mode::Ollama) && (c == ' ' || c.is_alphanumeric())))
        {
            return None;
        }
        let link = matches!(mode, Mode::LmConnected);
        let repo = format!("{publisher}/{model}");
        let (arguments, modelfile) = match mode {
            Mode::Ollama => (
                vec!["create".into(), repo, "-f".into(), "Modelfile".into()],
                Some(format!("FROM {path}\n")),
            ),
            Mode::LmCopy | Mode::LmConnected => (
                vec![
                    "import".into(),
                    path.into(),
                    if link { "--symbolic-link" } else { "--copy" }.into(),
                    "--user-repo".into(),
                    repo,
                ],
                None,
            ),
        };
        Some(Self {
            arguments,
            modelfile,
            weight_copy_bytes: if link { 0 } else { size },
            requires_drive: link,
            digest: digest.into(),
            size,
        })
    }
    /// Reopen the original independently before and after an import.
    pub fn matches(&self, source: impl Read) -> bool {
        crate::archive::readback(source, self.size, Some(&self.digest)).is_ok()
    }
}
#[test]
fn lmstudio_preserves_a_spaced_drive_as_one_argument() {
    let digest = rlq_vault::records::digest(b"payload");
    let plan = |mode, path| Preview::new(mode, path, "reliquary", "m", 7, &digest);
    let path = "/Volumes/Travel Drive/資料/chat Model.gguf";
    assert!(plan(Mode::Ollama, path).is_none());
    for (mode, flag) in [
        (Mode::LmCopy, "--copy"),
        (Mode::LmConnected, "--symbolic-link"),
    ] {
        let Some(review) = plan(mode, path) else {
            panic!()
        };
        assert_eq!(
            review.arguments,
            ["import", path, flag, "--user-repo", "reliquary/m"]
        );
        assert!(review.modelfile.is_none());
        for bad in [
            "/tmp/x\ny.gguf",
            "/tmp/x;rm.gguf",
            "/tmp/../x.gguf",
            "/tmp/a\u{202e}.gguf",
            "/tmp/x$USER.gguf",
            "/tmp/a /x.gguf",
            "--copy",
        ] {
            assert!(plan(mode, bad).is_none());
        }
    }
}

#[test]
fn f23_controlled_import() {
    let digest = rlq_vault::records::digest(b"payload");
    let plan = |mode, path| Preview::new(mode, path, "publisher", "model", 7, &digest);
    for p in [
        "/tmp/a\nSYSTEM bad.gguf",
        "/tmp/../x.gguf",
        "/tmp/f.pkl",
        "/tmp/a;ls.gguf",
        "relative.gguf",
    ] {
        assert!(plan(Mode::Ollama, p).is_none())
    }
    let p = "/tmp/a.gguf";
    let Some(o) = plan(Mode::Ollama, p) else {
        panic!()
    };
    assert_eq!(o.modelfile.as_deref(), Some("FROM /tmp/a.gguf\n"));
    assert!(o.matches(&b"payload"[..]));
    assert!(!o.matches(&b"Payload"[..]));
    assert!(!o.matches(&b"payload!"[..]));
    for (mode, flag, n) in [
        (Mode::LmCopy, "--copy", 7),
        (Mode::LmConnected, "--symbolic-link", 0),
    ] {
        let Some(l) = plan(mode, p) else { panic!() };
        assert_eq!(
            l.arguments,
            ["import", p, flag, "--user-repo", "publisher/model"]
        );
        assert_eq!(l.weight_copy_bytes, n);
    }
}

/// Identify an exact build from a disposable import trial. No PATH search,
/// subprocess, reliance on bundle metadata or authority to execute code.
pub fn tested_cli(mode: Mode) -> Option<&'static str> {
    if !matches!(mode, Mode::Ollama) {
        return None;
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        OllamaInstallation::capture()?;
        Some("0.35.1")
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    None
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(test, target_os = "linux")
))]
mod installation;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use installation::OllamaInstallation;
