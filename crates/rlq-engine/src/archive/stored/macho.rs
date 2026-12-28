//! Inspect declared load names without invoking a loader. Even a match does
//! not authenticate system libraries or constrain dynamic runtime loading.
mod layout;
use super::{Manifest, Role};
use std::collections::BTreeSet;

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn name(command: &[u8], start: u32) -> Option<&str> {
    if word(command, 8)? != start {
        return None;
    }
    let bytes = command.get(start as usize..)?;
    let end = bytes.iter().position(|b| *b == 0)?;
    if !(1..=512).contains(&end) || bytes.get(end..)?.iter().any(|b| *b != 0) {
        return None;
    }
    let text = std::str::from_utf8(bytes.get(..end)?).ok()?;
    text.bytes().all(|c| c.is_ascii_graphic()).then_some(text)
}

fn version(minimum: &str) -> Option<u32> {
    let mut fields = minimum.split('.');
    let major = fields.next()?.parse::<u16>().ok()?;
    let minor = fields.next().unwrap_or("0").parse::<u8>().ok()?;
    let patch = fields.next().unwrap_or("0").parse::<u8>().ok()?;
    fields
        .next()
        .is_none()
        .then_some((u32::from(major) << 16) | (u32::from(minor) << 8) | u32::from(patch))
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub(super) fn local(base: &str, suffix: &str) -> Option<String> {
    let mut parts = base
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if !suffix.is_empty() {
        for part in suffix.split('/') {
            match part {
                ".." => {
                    parts.pop()?;
                }
                s if rlq_vault::paths::component(s) => parts.push(s),
                _ => return None,
            }
        }
    }
    Some(parts.join("/"))
}

fn expand(token: &str, image: &str, exe: &str) -> Option<String> {
    let (head, tail) = token.split_once('/').unwrap_or((token, ""));
    match head {
        "@loader_path" => local(folder(image), tail),
        "@executable_path" => local(folder(exe), tail),
        _ => None,
    }
}

fn system(reference: &str) -> bool {
    if matches!(
        reference,
        "/usr/lib/libSystem.B.dylib"
            | "/usr/lib/libc++.1.dylib"
            | "/usr/lib/libobjc.A.dylib"
            | "/usr/lib/libz.1.dylib"
    ) {
        return true;
    }
    let Some(rest) = reference.strip_prefix("/System/Library/Frameworks/") else {
        return false;
    };
    let Some((framework, tail)) = rest.split_once(".framework/") else {
        return false;
    };
    matches!(
        framework,
        "Accelerate"
            | "Foundation"
            | "Metal"
            | "MetalKit"
            | "CoreFoundation"
            | "CoreGraphics"
            | "Security"
    ) && (tail == framework
        || tail.strip_prefix("Versions/A/") == Some(framework)
        || tail.strip_prefix("Versions/C/") == Some(framework))
}

pub(super) struct Review<'a> {
    libraries: BTreeSet<&'a str>,
    programs: Vec<&'a str>,
    entry_program: Option<&'a str>,
    minimum: u32,
    remaining: usize,
}

impl<'a> Review<'a> {
    pub(super) fn new(manifest: &'a Manifest, entry: Role) -> Option<Self> {
        let mut review = Self {
            libraries: BTreeSet::new(),
            programs: Vec::new(),
            entry_program: None,
            minimum: version(&manifest.minimum_os)?,
            remaining: 16 << 20,
        };
        let mut names = BTreeSet::new();
        for f in &manifest.files {
            match f.role {
                Role::Library => {
                    if !names.insert(f.path.rsplit('/').next()?.to_ascii_lowercase()) {
                        return None;
                    }
                    review.libraries.insert(&f.path);
                }
                Role::Server | Role::Cli | Role::Quantizer => {
                    if matches!(
                        (&entry, &f.role),
                        (Role::Server, Role::Server) | (Role::Quantizer, Role::Quantizer)
                    ) {
                        review.entry_program = Some(&f.path);
                    }
                    review.programs.push(&f.path);
                }
                Role::Notice => {}
            }
        }
        Some(review)
    }

    pub(super) fn inspect(
        &mut self,
        path: &str,
        file: &std::fs::File,
    ) -> Option<BTreeSet<&'a str>> {
        use std::os::unix::fs::FileExt;
        let library = self.libraries.contains(path);
        if !library && !self.programs.contains(&path) {
            return Some(BTreeSet::new());
        }
        let mut header = [0; 32];
        file.read_exact_at(&mut header, 0).ok()?;
        // Thin, little-endian arm64 for macOS. Reject arm64e and fat images.
        if word(&header, 0)? != 0xfeed_facf
            || word(&header, 4)? != 0x0100_000c
            || word(&header, 8)? != 0
            || word(&header, 12)? != if library { 6 } else { 2 }
            || word(&header, 28)? != 0
        {
            return None;
        }
        let count = word(&header, 16)?;
        let size = word(&header, 20)? as usize;
        if !(1..=4096).contains(&count) || size > 1 << 20 {
            return None;
        }
        self.remaining = self.remaining.checked_sub(size)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).ok()?;
        bytes.resize(size, 0);
        file.read_exact_at(&mut bytes, 32).ok()?;
        let dependencies = self.commands(path, library, count, &bytes)?;
        layout::verify(
            word(&header, 24)?,
            library,
            &bytes,
            file.metadata().ok()?.len(),
        )?;
        Some(dependencies)
    }

    fn commands(
        &self,
        path: &str,
        library: bool,
        count: u32,
        mut bytes: &[u8],
    ) -> Option<BTreeSet<&'a str>> {
        let mut imports = std::collections::BTreeMap::new();
        let mut required = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let (mut id, mut entry, mut linker, mut build) = (false, false, false, false);
        for _ in 0..count {
            let kind = word(bytes, 0)?;
            let size = word(bytes, 4)? as usize;
            if size < 8 || !size.is_multiple_of(8) {
                return None;
            }
            let cmd = bytes.get(..size)?;
            bytes = bytes.get(size..)?;
            match kind {
                0xc | 0x80000018 | 0x8000001f | 0x20 | 0x80000023 => {
                    if imports.len() >= 512
                        || imports
                            .insert(name(cmd, 24)?, !matches!(kind, 0x80000018 | 0x20))
                            .is_some()
                    {
                        return None;
                    }
                }
                0xd if library && !id => {
                    let leaf = path.rsplit('/').next()?;
                    let install = name(cmd, 24)?;
                    if install.strip_prefix("@rpath/") != Some(leaf)
                        && install.strip_prefix("@loader_path/") != Some(leaf)
                    {
                        return None;
                    }
                    id = true;
                }
                0xe if !library && !linker && name(cmd, 12)? == "/usr/lib/dyld" => linker = true,
                0x8000001c => {
                    if paths.len() >= 16 || !paths.insert(name(cmd, 12)?) {
                        return None;
                    }
                }
                0x80000028 if !library && !entry && size == 24 => entry = true,
                0x32 if !build && word(cmd, 8)? == 1 && size >= 24 => {
                    let os = word(cmd, 12)?;
                    if os == 0 || os > self.minimum || (size - 24) / 8 != word(cmd, 20)? as usize {
                        return None;
                    }
                    build = true;
                }
                // The layout pass checks segment placement and permissions.
                0x19 if size >= 72
                    && (size - 72).is_multiple_of(80)
                    && (size - 72) / 80 == word(cmd, 64)? as usize => {}
                0x2 if size == 24 => {}
                0xb if size == 80 => {}
                0x1b if size == 24 => {}
                0x22 | 0x80000022 if size == 48 => {}
                0x1d | 0x1e | 0x26 | 0x29 | 0x2a | 0x2b | 0x80000033 | 0x80000034 | 0x36
                    if size == 16 => {}
                _ => return None,
            }
        }
        if !bytes.is_empty()
            || !build
            || id != library
            || entry == library
            || linker == library
            || imports.is_empty()
        {
            return None;
        }
        for exe in &self.programs {
            if !library && *exe != path {
                continue;
            }
            let mut roots = BTreeSet::new();
            for p in &paths {
                roots.insert(expand(p, path, exe)?);
            }
            for (import, mandatory) in &imports {
                if system(import) {
                    continue;
                }
                let target = if let Some(leaf) = import.strip_prefix("@rpath/") {
                    if !rlq_vault::paths::component(leaf) {
                        return None;
                    }
                    let mut hits = roots
                        .iter()
                        .filter_map(|root| local(root, leaf))
                        .filter(|s| self.libraries.contains(s.as_str()));
                    let found = hits.next()?;
                    if hits.next().is_some() {
                        return None;
                    }
                    found
                } else {
                    expand(import, path, exe)?
                };
                let resolved = *self.libraries.get(target.as_str())?;
                if target == path {
                    return None;
                }
                // Validate every load name, including weak and lazy edges.
                // Only required loads in the chosen executable's context must appear.
                if *mandatory && Some(*exe) == self.entry_program {
                    required.insert(resolved);
                }
            }
        }
        Some(required)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_names_stay_in_the_signed_tree() {
        let expand_from_lib = |s| expand(s, "lib/a.dylib", "bin/llama-server");
        assert_eq!(
            expand_from_lib("@loader_path/b.dylib").as_deref(),
            Some("lib/b.dylib")
        );
        assert_eq!(
            expand_from_lib("@executable_path/../lib").as_deref(),
            Some("lib")
        );
        for bad in [
            "/tmp",
            "@loader_path/../../drop",
            "@rpath/drop",
            "@loader_path//tmp",
            "@loader_path/../..",
            "@executable_path/../lib/./evil",
        ] {
            assert!(expand_from_lib(bad).is_none());
        }
        assert!(system(
            "/System/Library/Frameworks/Metal.framework/Versions/A/Metal"
        ));
        assert!(!system(
            "/System/Library/Frameworks/Metal.framework/../../tmp"
        ));
        assert!(!system("/usr/lib/unsigned.dylib"));
        assert_eq!(version("13.3"), Some(0x000d0300));
        assert_eq!(version("13.256"), None);
    }

    #[test]
    fn bounded_load_commands() {
        let mut review = Review {
            libraries: BTreeSet::new(),
            programs: vec!["app"],
            entry_program: Some("app"),
            minimum: 0x000d0300,
            remaining: 1024,
        };
        let mut commands = Vec::new();
        let cmd = |kind: u32, size: u32| {
            let mut bytes = kind.to_le_bytes().to_vec();
            bytes.extend(size.to_le_bytes());
            bytes.resize(size as usize, 0);
            bytes
        };
        let text = |kind, size, start: u32, value: &[u8]| {
            let mut bytes = cmd(kind, size);
            bytes.splice(8..12, start.to_le_bytes());
            bytes.splice(
                start as usize..start as usize + value.len(),
                value.iter().copied(),
            );
            bytes
        };
        let mut build = cmd(0x32, 24);
        build.splice(8..12, 1u32.to_le_bytes());
        build.splice(12..16, 0xd0300u32.to_le_bytes());
        commands.extend(build);
        commands.extend(cmd(0x80000028, 24));
        commands.extend(text(0xe, 32, 12, b"/usr/lib/dyld"));
        commands.extend(text(0xc, 56, 24, b"/usr/lib/libSystem.B.dylib"));
        let matches = |bytes: &[u8], count| review.commands("app", false, count, bytes).is_some();
        assert!(matches(&commands, 4));
        for end in 0..commands.len() {
            assert!(!matches(commands.get(..end).unwrap_or_default(), 4));
        }
        for extra in [
            cmd(0x27, 16),
            cmd(0x80000028, 24),
            text(0x8000001c, 32, 12, b"/tmp"),
            text(0x80000018, 48, 24, b"missing.dylib"),
        ] {
            assert!(!matches(&[commands.clone(), extra].concat(), 5));
        }
        review.libraries.insert("leaf.dylib");
        for (kind, mandatory) in [
            (0xc, true),
            (0x8000001f, true),
            (0x80000023, true),
            (0x80000018, false),
            (0x20, false),
        ] {
            let extra = text(kind, 56, 24, b"@loader_path/leaf.dylib");
            let combined = [commands.clone(), extra].concat();
            assert_eq!(
                review.commands("app", false, 5, &combined),
                Some(if mandatory {
                    BTreeSet::from(["leaf.dylib"])
                } else {
                    BTreeSet::new()
                })
            );
        }
    }
}
