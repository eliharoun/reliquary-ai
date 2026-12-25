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
            || !relative
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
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
