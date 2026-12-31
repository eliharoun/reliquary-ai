//! One import policy for held installed files and authenticated archive members.
use super::*;

type Edges<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

pub(in crate::archive) struct Graph<'a> {
    manifest: &'a Manifest,
    parser: Option<imports::Review<'a>>,
    tool: Option<macho::Review<'a>>,
    edges: Edges<'a>,
    system: BTreeMap<&'a str, BTreeSet<&'static str>>,
    tool_edges: Edges<'a>,
    remaining: usize,
    tool_remaining: usize,
}

#[cfg(unix)]
pub(in crate::archive) struct Summary {
    pub(in crate::archive) static_dependencies: DependencyStatus,
    pub(in crate::archive) required: BTreeSet<String>,
    pub(in crate::archive) required_system: BTreeSet<String>,
    pub(in crate::archive) server_startup_bytes: Option<u64>,
    pub(in crate::archive) quantizer_imports: Option<BTreeSet<String>>,
    pub(in crate::archive) quantizer_startup_bytes: Option<u64>,
}

impl<'a> Graph<'a> {
    pub(in crate::archive) fn new(manifest: &'a Manifest) -> Result<Self, Failure> {
        let parser = imports::Review::new(manifest);
        // Mach-O resolves @executable_path separately for each process.
        let tool = if matches!(parser, Some(imports::Review::Apple(_)))
            && manifest
                .files
                .iter()
                .any(|f| matches!(f.role, Role::Quantizer))
        {
            Some(macho::Review::new(manifest, Role::Quantizer).ok_or(Payload)?)
        } else {
            None
        };
        Ok(Self {
            manifest,
            parser,
            tool,
            edges: BTreeMap::new(),
            system: BTreeMap::new(),
            tool_edges: BTreeMap::new(),
            remaining: 65536,
            tool_remaining: 65536,
        })
    }

    pub(in crate::archive) fn inspect(&mut self, path: &'a str, file: &std::fs::File) {
        self.image(path, file);
    }

    fn image(&mut self, path: &'a str, file: &dyn imports::ReadAt) {
        if self.parser.is_none() {
            return;
        }
        if let Some(tool) = self.tool.as_mut() {
            match tool.inspect(path, file) {
                Some(required) if required.len() <= self.tool_remaining => {
                    self.tool_remaining -= required.len();
                    self.tool_edges.insert(path, required);
                }
                _ => self.parser = None,
            }
        }
        if let Some(parser) = self.parser.as_mut() {
            let mut system = BTreeSet::new();
            match parser.inspect(path, file, &mut system) {
                Some(required) if required.len() <= self.remaining => {
                    self.remaining -= required.len();
                    self.edges.insert(path, required);
                    if !system.is_empty() {
                        self.system.insert(path, system);
                    }
                }
                _ => self.parser = None,
            }
        }
    }

    pub(super) fn status(&self) -> Result<DependencyStatus, Failure> {
        let target = &self.manifest.target;
        if self.parser.is_some() {
            // All images, even libraries not reachable from the server,
            // must have been inspected before claiming a complete match.
            for graph in
                std::iter::once(&self.edges).chain(self.tool.as_ref().map(|_| &self.tool_edges))
            {
                if self.manifest.files.iter().any(|f| {
                    !matches!(f.role, Role::Notice) && !graph.contains_key(f.path.as_str())
                }) || graph
                    .values()
                    .flatten()
                    .any(|name| !graph.contains_key(name))
                {
                    return Err(Payload);
                }
            }
            Ok(DependencyStatus::Matched)
        } else if target == "macos-arm64-metal"
            || target.starts_with("linux-")
            || target.starts_with("windows-")
        {
            Ok(DependencyStatus::Unresolved)
        } else {
            Ok(DependencyStatus::Unsupported)
        }
    }

    #[cfg(unix)]
    pub(in crate::archive) fn finish(self, inv: &Inventory) -> Result<Summary, Failure> {
        let target = &self.manifest.target;
        let static_dependencies = self.status()?;
        let bytes = |image: &File, names: &BTreeSet<String>| {
            names
                .iter()
                .try_fold(image.size, |total, path| {
                    total.checked_add(*inv.files.get(path)?)
                })
                .ok_or(Payload)
        };
        let server = self
            .manifest
            .files
            .iter()
            .find(|f| matches!(f.role, Role::Server));
        // A CUDA server can need imports supplied by a separate archive.
        let standalone = !target.ends_with("-cuda") && !target.ends_with("-cudart");
        let mut required_system = BTreeSet::new();
        let (required, server_startup_bytes) = match server {
            Some(image) if self.parser.is_some() => {
                let names = startup_imports(&image.path, &self.edges).ok_or(Payload)?;
                // Only the server and its eager bundled dependency closure
                // contribute system names. A tool may have a different closure.
                for name in std::iter::once(&image.path).chain(&names) {
                    if let Some(imports) = self.system.get(name.as_str()) {
                        required_system.extend(imports.iter().map(|&leaf| leaf.to_owned()));
                    }
                }
                let size = standalone.then(|| bytes(image, &names)).transpose()?;
                (names, size)
            }
            _ => (BTreeSet::new(), None),
        };
        let quantizer = self
            .manifest
            .files
            .iter()
            .find(|f| matches!(f.role, Role::Quantizer));
        let (quantizer_imports, quantizer_startup_bytes) = match quantizer {
            Some(tool) if self.parser.is_some() && standalone => {
                let graph = if self.tool.is_some() {
                    &self.tool_edges
                } else {
                    &self.edges
                };
                let names = startup_imports(&tool.path, graph).ok_or(Payload)?;
                let size = bytes(tool, &names)?;
                (Some(names), Some(size))
            }
            _ => (None, None),
        };
        Ok(Summary {
            static_dependencies,
            required,
            required_system,
            server_startup_bytes,
            quantizer_imports,
            quantizer_startup_bytes,
        })
    }
}

#[cfg(any(unix, test))]
// Follow only eager imports reachable from one executable. Other
// signed payloads are verified but cannot add requirements to this process.
fn startup_imports(
    executable: &str,
    edges: &BTreeMap<&str, BTreeSet<&str>>,
) -> Option<BTreeSet<String>> {
    let mut pending = BTreeSet::from([executable]);
    let mut seen = BTreeSet::new();
    while let Some(image) = pending.pop_first() {
        if seen.insert(image) {
            pending.extend(edges.get(image)?.iter().copied());
        }
    }
    seen.remove(executable);
    Some(seen.into_iter().map(str::to_owned).collect())
}
#[test]
fn startup_imports_are_transitive_and_cycle_safe() {
    let mut edges = BTreeMap::from([
        ("server", BTreeSet::from(["a", "b"])),
        ("a", BTreeSet::from(["b"])),
        ("b", BTreeSet::from(["a", "leaf"])),
        ("cli", BTreeSet::from(["tool"])),
        ("tool", BTreeSet::new()),
    ]);
    assert!(startup_imports("server", &edges).is_none());
    edges.insert("leaf", BTreeSet::new());
    assert_eq!(
        startup_imports("server", &edges),
        Some(BTreeSet::from(["a".into(), "b".into(), "leaf".into()]))
    );
}

// The installer can read at arbitrary offsets from disk. In a compressed
// stream, hold at most one image and defer larger images to installed review.
#[cfg(unix)]
const IMAGE_LIMIT: usize = 64 << 20;

#[cfg(unix)]
pub(in crate::archive) struct Stream<'a> {
    graph: Graph<'a>,
    pending: BTreeMap<&'a str, &'a File>,
    current: Option<&'a File>,
    buffer: Vec<u8>,
}

#[cfg(unix)]
impl<'a> Stream<'a> {
    pub(in crate::archive) fn new(manifest: &'a Manifest) -> Result<Self, Failure> {
        let mut graph = Graph::new(manifest)?;
        let pending: BTreeMap<_, _> = manifest
            .files
            .iter()
            .filter(|file| !matches!(file.role, Role::Notice))
            .map(|file| (file.path.as_str(), file))
            .collect();
        if pending.values().any(|file| file.size > IMAGE_LIMIT as u64) {
            graph.parser = None;
        }
        Ok(Self {
            graph,
            pending,
            current: None,
            buffer: Vec::new(),
        })
    }

    pub(in crate::archive) fn block(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        // audit_asset still authenticates every member on an unresolved scan.
        if self.graph.parser.is_none() {
            return Ok(());
        }
        let image = match self.current {
            Some(file) if file.path == path => file,
            Some(_) => return Err(Error::Content),
            None => {
                let Some(file) = self.pending.remove(path) else {
                    return Ok(());
                };
                self.current = Some(file);
                self.buffer.clear();
                self.buffer
                    .try_reserve_exact(usize::try_from(file.size).map_err(|_| Error::Limit)?)
                    .map_err(|_| Error::Limit)?;
                file
            }
        };
        let size = self
            .buffer
            .len()
            .checked_add(bytes.len())
            .ok_or(Error::Limit)?;
        if size as u64 > image.size {
            return Err(Error::Content);
        }
        self.buffer.extend_from_slice(bytes);
        if size as u64 == image.size {
            if records::digest(&self.buffer) != image.sha256 {
                return Err(Error::Content);
            }
            self.graph.image(&image.path, &self.buffer);
            self.current = None;
        }
        Ok(())
    }

    pub(in crate::archive) fn finish(self, inv: &Inventory) -> Result<Summary, Failure> {
        if self.graph.parser.is_some() && (self.current.is_some() || !self.pending.is_empty()) {
            return Err(Payload);
        }
        self.graph.finish(inv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_graph_cannot_report_a_match() -> Result<(), Failure> {
        let m: Manifest =
            serde_json::from_slice(include_bytes!("stage/zip.json")).map_err(|_| Payload)?;
        let mut graph = Graph::new(&m)?;
        assert_eq!(graph.status(), Err(Payload));
        graph
            .edges
            .insert("bin/llama-server.exe", BTreeSet::from(["missing.dll"]));
        assert_eq!(graph.status(), Err(Payload));
        graph.image("bin/llama-server.exe", &Vec::new());
        assert_eq!(graph.status(), Ok(DependencyStatus::Unresolved));
        Ok(())
    }

    // Synthetic ELF headers and dynamic strings only. No code or loader.
    #[cfg(unix)]
    fn elf(program: bool, imports: &[&str]) -> Vec<u8> {
        let mut names = b"\0$ORIGIN\0".to_vec();
        let mut table = vec![(29_u64, 1_u64)];
        for name in imports {
            table.push((1, names.len() as u64));
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
        table.extend([(5, 768), (10, names.len() as u64), (0, 0)]);
        let dynamic = table.len() as u64 * 16;
        let loader = b"/lib64/ld-linux-x86-64.so.2\0";
        let mut data = b"\x7fELF\x02\x01\x01".to_vec();
        data.resize(16, 0);
        data.extend(3u16.to_le_bytes());
        data.extend(62u16.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(896u64.to_le_bytes());
        data.extend(64u64.to_le_bytes());
        data.resize(52, 0);
        for value in [64u16, 56, if program { 4 } else { 3 }] {
            data.extend(value.to_le_bytes());
        }
        data.resize(64, 0);
        let mut header = |kind: u32, flags: u32, offset: u64, size: u64, alignment: u64| {
            data.extend(kind.to_le_bytes());
            data.extend(flags.to_le_bytes());
            for value in [offset, offset, 0, size, size, alignment] {
                data.extend(value.to_le_bytes());
            }
        };
        header(1, 5, 0, 1024, 4096);
        header(2, 4, 512, dynamic, 8);
        header(0x6474_e551, 6, 0, 0, 16);
        if program {
            header(3, 4, 320, loader.len() as u64, 1);
            data.resize(320, 0);
            data.extend(loader);
        }
        data.resize(512, 0);
        for (tag, value) in table {
            data.extend(tag.to_le_bytes());
            data.extend(value.to_le_bytes());
        }
        data.resize(768, 0);
        data.extend(names);
        data.resize(1024, 0);
        data
    }

    #[cfg(unix)]
    #[test]
    fn elf_system_imports_follow_only_the_server_closure() -> Result<(), Failure> {
        for last in ["libm.so.6", "undeclared.so"] {
            let mut m: Manifest =
                serde_json::from_slice(include_bytes!("stage/tar.json")).map_err(|_| Payload)?;
            m.target = "linux-x64-cpu".into();
            m.asset = "llama-v1.2.3-bin-ubuntu-x64.tar.gz".into();
            m.files.retain(|file| matches!(file.role, Role::Notice));
            let mut blobs = BTreeMap::new();
            for (path, role, content) in [
                (
                    "llama-server",
                    Role::Server,
                    elf(true, &["first.so", "libc.so.6"]),
                ),
                (
                    "first.so",
                    Role::Library,
                    elf(false, &["last.so", "libdl.so.2"]),
                ),
                ("last.so", Role::Library, elf(false, &[last, "libc.so.6"])),
                ("llama-cli", Role::Cli, elf(true, &["libpthread.so.0"])),
                ("llama-quantize", Role::Quantizer, elf(true, &["tool.so"])),
                ("tool.so", Role::Library, elf(false, &["librt.so.1"])),
            ] {
                m.files.push(File {
                    path: path.into(),
                    role,
                    size: content.len() as u64,
                    sha256: records::digest(&content),
                });
                blobs.insert(path, content);
            }
            let inv = m.inventory(&m.release, &m.target)?;
            let mut graph = Graph::new(&m)?;
            for (path, bytes) in blobs {
                graph.image(path, &bytes);
            }
            let checked = graph.finish(&inv)?;
            if last == "undeclared.so" {
                assert_eq!(checked.static_dependencies, DependencyStatus::Unresolved);
                assert!(checked.required_system.is_empty());
            } else {
                assert_eq!(checked.static_dependencies, DependencyStatus::Matched);
                assert_eq!(
                    checked.required_system,
                    BTreeSet::from(["libc.so.6".into(), "libdl.so.2".into(), "libm.so.6".into()])
                );
                assert_eq!(checked.server_startup_bytes, Some(3 * 1024));
                assert_eq!(checked.quantizer_startup_bytes, Some(2 * 1024));
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn image_limit_defers_parsing_without_allocating_an_unbounded_member() -> Result<(), Failure> {
        let mut m: Manifest =
            serde_json::from_slice(include_bytes!("stage/tar.json")).map_err(|_| Payload)?;
        let file = m
            .files
            .iter_mut()
            .find(|f| matches!(f.role, Role::Server))
            .ok_or(Payload)?;
        file.size = IMAGE_LIMIT as u64 + 1;
        let inv = m.inventory(&m.release, &m.target)?;
        let mut stream = Stream::new(&m)?;
        stream
            .block("bin/llama-server", b"ignored")
            .map_err(|_| Payload)?;
        assert_eq!(stream.buffer.capacity(), 0);
        let report = stream.finish(&inv)?;
        assert!(matches!(
            report.static_dependencies,
            DependencyStatus::Unresolved
        ));
        assert!(report.server_startup_bytes.is_none() && report.quantizer_startup_bytes.is_none());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn partial_and_mixed_members_never_supply_imports() -> Result<(), Failure> {
        let m: Manifest =
            serde_json::from_slice(include_bytes!("stage/tar.json")).map_err(|_| Payload)?;
        let inv = m.inventory(&m.release, &m.target)?;
        let image = m
            .files
            .iter()
            .find(|f| matches!(f.role, Role::Server))
            .ok_or(Payload)?;
        let mut stream = Stream::new(&m)?;
        stream.block(&image.path, b"x").map_err(|_| Payload)?;
        assert!(matches!(stream.block("LICENSE", b"y"), Err(Error::Content)));
        assert!(stream.finish(&inv).is_err());
        let mut stream = Stream::new(&m)?;
        let wrong = vec![0; usize::try_from(image.size).map_err(|_| Payload)?];
        assert!(matches!(
            stream.block(&image.path, &wrong),
            Err(Error::Content)
        ));
        Ok(())
    }
}
