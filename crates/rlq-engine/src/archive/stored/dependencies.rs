//! One import policy for held installed files and authenticated archive members.
use super::*;

type Edges<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

pub(super) struct Graph<'a> {
    manifest: &'a Manifest,
    parser: Option<imports::Review<'a>>,
    tool: Option<macho::Review<'a>>,
    edges: Edges<'a>,
    tool_edges: Edges<'a>,
    remaining: usize,
    tool_remaining: usize,
}

pub(super) struct Summary {
    pub(super) static_dependencies: DependencyStatus,
    pub(super) required: BTreeSet<String>,
    pub(super) server_startup_bytes: Option<u64>,
    pub(super) quantizer_imports: Option<BTreeSet<String>>,
    pub(super) quantizer_startup_bytes: Option<u64>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(manifest: &'a Manifest) -> Result<Self, Failure> {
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
            tool_edges: BTreeMap::new(),
            remaining: 65536,
            tool_remaining: 65536,
        })
    }

    pub(super) fn inspect(&mut self, path: &'a str, file: &dyn imports::ReadAt) {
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
            match parser.inspect(path, file) {
                Some(required) if required.len() <= self.remaining => {
                    self.remaining -= required.len();
                    self.edges.insert(path, required);
                }
                _ => self.parser = None,
            }
        }
    }

    pub(super) fn finish(self, inv: &Inventory) -> Result<Summary, Failure> {
        let target = &self.manifest.target;
        let static_dependencies = if self.parser.is_some() {
            DependencyStatus::Matched
        } else if target == "macos-arm64-metal"
            || target.starts_with("linux-")
            || target.starts_with("windows-")
        {
            DependencyStatus::Unresolved
        } else {
            DependencyStatus::Unsupported
        };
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
        let (required, server_startup_bytes) = match server {
            Some(image) if self.parser.is_some() => {
                let names = startup_imports(&image.path, &self.edges).ok_or(Payload)?;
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
            server_startup_bytes,
            quantizer_imports,
            quantizer_startup_bytes,
        })
    }
}

// The installer can read at arbitrary offsets from disk. In a compressed
// stream, hold at most one image and defer larger images to installed review.
const IMAGE_LIMIT: usize = 64 << 20;

pub(super) struct Stream<'a> {
    graph: Graph<'a>,
    pending: BTreeMap<&'a str, &'a File>,
    current: Option<&'a File>,
    buffer: Vec<u8>,
}

impl<'a> Stream<'a> {
    pub(super) fn new(manifest: &'a Manifest) -> Result<Self, Failure> {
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

    pub(super) fn block(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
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
            self.graph.inspect(&image.path, &self.buffer);
            self.current = None;
        }
        Ok(())
    }

    pub(super) fn finish(self, inv: &Inventory) -> Result<Summary, Failure> {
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
