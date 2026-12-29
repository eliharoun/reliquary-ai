//! Structural evidence for a supervised writer's staged file. The caller
//! must separately establish the producer, invocation, fit and model trust.
use super::*;
use crate::fsx::QuantizerOutput;

/// Digest the same bytes used in the structural comparison. The GGUF reader
/// checks the length and rewinds before consuming every byte in order.
struct Stream<'a> {
    file: &'a File,
    check: &'a mut dyn FnMut() -> Result<()>,
    hash: Sha256,
    bytes: u64,
    remaining: usize,
    stamp: Stamp,
    started: bool,
}

impl Read for Stream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.started {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if self.remaining == 0 {
            // read_exact retries Interrupted. A cancelled operation must stop.
            (self.check)().map_err(|_| io::ErrorKind::PermissionDenied)?;
            self.remaining = 8 << 20;
        }
        let count = self.remaining.min(buf.len()).min(65536);
        let part = buf.get_mut(..count).ok_or(io::ErrorKind::InvalidInput)?;
        let n = self.file.read(part)?;
        self.bytes = self
            .bytes
            .checked_add(n as u64)
            .filter(|&b| b <= self.stamp.len)
            .ok_or(io::ErrorKind::InvalidData)?;
        self.hash
            .update(part.get(..n).ok_or(io::ErrorKind::InvalidData)?);
        self.remaining -= n;
        Ok(n)
    }
}

impl Seek for Stream<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        if self.started {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        match pos {
            SeekFrom::End(0) => Ok(self.stamp.len),
            SeekFrom::Start(0) => {
                self.file.rewind()?;
                self.started = true;
                Ok(0)
            }
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
}

impl<'a> Stream<'a> {
    fn new(file: &'a File, stamp: Stamp, check: &'a mut dyn FnMut() -> Result<()>) -> Result<Self> {
        ensure(Stamp::read(file)? == stamp)?;
        Ok(Self {
            file,
            stamp,
            check,
            bytes: 0,
            remaining: 0,
            hash: Sha256::new(),
            started: false,
        })
    }
    fn finish(self) -> Result<String> {
        ensure(
            self.started && self.bytes == self.stamp.len && Stamp::read(self.file)? == self.stamp,
        )?;
        (self.check)()?;
        Ok(hex_digest(self.hash.finalize().into()))
    }
}

/// Held, disposable candidate only. This object never authorizes publication.
pub struct CalibratedOutput {
    output: QuantizerOutput,
    parent: Directory,
    input: SizingInput,
    stamp: Stamp,
    facts: rlq_model::Facts,
    tensor_bytes: u64,
    digest: String,
}

impl CalibratedOutput {
    pub fn verify(&self) -> Result<()> {
        self.parent.verify()?;
        ensure(Stamp::read(&self.parent.read_path(&self.input.path)?)? == self.input.stamp)?;
        self.output.verify()
    }
    /// Reopen only for the same reviewed source, private profile and target.
    /// The caller still checks the vault generation and rehashes the copy.
    pub(in crate::disk) fn sealed_input(
        &self,
        home: &Directory,
        parent: &Directory,
        input: &SizingInput,
        target: u64,
    ) -> Result<File> {
        ensure(
            parent.identity() == self.parent.identity()
                && target == self.output.limit()
                && input.path == self.input.path
                && input.digest == self.input.digest
                && input.stamp == self.input.stamp
                && input.size == self.input.size
                && input.minimum_layout_bytes == self.input.minimum_layout_bytes
                && input.requantize == self.input.requantize,
        )?;
        let check_parent = || {
            parent.verify()?;
            ensure(Stamp::read(&parent.read_path(&input.path)?)? == input.stamp)?;
            self.verify()
        };
        check_parent()?;
        let reader = self.output.reopen_frozen(home, self.stamp)?;
        check_parent()?;
        Ok(reader)
    }
    pub fn bytes(&self) -> u64 {
        self.stamp.len
    }
    /// Only the tensor payload, excluding the GGUF header and padding.
    pub fn tensor_bytes(&self) -> u64 {
        self.tensor_bytes
    }
    pub fn sha256(&self) -> &str {
        &self.digest
    }
    pub fn facts(&self) -> &rlq_model::Facts {
        &self.facts
    }
    pub fn remove(mut self) -> Result<()> {
        self.output.remove()
    }
}

impl SizingMatrix {
    /// Call only after the writer has exited and lost its execution grant.
    pub fn check_calibrated(
        &self,
        dir: &Directory,
        input: &SizingInput,
        mut output: QuantizerOutput,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<CalibratedOutput> {
        ensure(
            !cancelled()
                && input.digest == self.model
                && input.size == input.stamp.len
                && output.limit() < input.size,
        )?;
        self.verify()?;
        let (file, stamp) = output.finish()?;
        ensure(
            input
                .minimum_layout_bytes
                .is_some_and(|min| stamp.len >= min)
                && stamp.len <= output.limit()
                && stamp.len < input.size,
        )?;
        let parent = dir.read_path(&input.path)?;
        let mut check = || {
            ensure(!cancelled() && Stamp::read(&dir.read_path(&input.path)?)? == input.stamp)?;
            self.verify_held()?;
            output.verify()
        };
        let mut source = Stream::new(&parent, input.stamp, &mut check)?;
        let (layout, original) = rlq_model::QuantizationLayout::default()
            .add_parent(io::BufReader::with_capacity(65536, &mut source))
            .map_err(model_error)?;
        ensure(source.finish()? == input.digest && original.split.is_none())?;
        let mut candidate = Stream::new(&file, stamp, &mut check)?;
        let (facts, tensor_bytes) = layout
            .check_calibrated_output_bytes(
                io::BufReader::with_capacity(65536, &mut candidate),
                self.summary(),
            )
            .map_err(model_error)?;
        let digest = candidate.finish()?;
        ensure(role("model.gguf", Some(&facts)) == Role::Weights && digest != input.digest)?;
        self.verify()?;
        let checked = CalibratedOutput {
            output,
            parent: dir.copy_handle()?,
            input: SizingInput {
                path: input.path.clone(),
                size: input.size,
                digest: input.digest.clone(),
                stamp: input.stamp,
                minimum_layout_bytes: input.minimum_layout_bytes,
                requantize: input.requantize,
            },
            stamp,
            facts,
            tensor_bytes,
            digest,
        };
        checked.verify()?;
        Ok(checked)
    }
}

#[test]
fn sealed_input_requires_original_parent_and_review() -> Result<()> {
    use crate::fsx::DiagnosticSession;
    let mut session = DiagnosticSession::create()?;
    let base = session.path().join("work");
    let home = Directory::absolute(&base)?;
    let root = session.path().join("keys");
    let parent = Directory::absolute(&root)?;
    parent.put_new("original", b"original")?;
    let stamp = Stamp::read(&parent.read("original")?)?;
    let original = || SizingInput {
        path: "original".to_owned(),
        size: stamp.len,
        digest: records::digest(b"original"),
        stamp,
        minimum_layout_bytes: Some(3),
        requantize: false,
    };
    // Exercise the handoff independently of GGUF parsing using inert bytes.
    let mut output = QuantizerOutput::new(&home, &base, 5)?;
    std::fs::write(output.path(), b"test")?;
    let (_, frozen) = output.finish()?;
    let checked = CalibratedOutput {
        output,
        parent: parent.copy_handle()?,
        input: original(),
        stamp: frozen,
        facts: rlq_model::Facts::default(),
        tensor_bytes: 1,
        digest: records::digest(b"test"),
    };
    let reopen = |input: &SizingInput| checked.sealed_input(&home, &parent, input, 5);
    assert!(
        checked
            .sealed_input(&home, &parent, &original(), 4)
            .is_err()
    );
    assert!(checked.sealed_input(&home, &home, &original(), 5).is_err());
    assert!(
        checked
            .sealed_input(&parent, &parent, &original(), 5)
            .is_err()
    );
    let mut altered = original();
    altered.digest = "0".repeat(64);
    assert!(reopen(&altered).is_err());
    let mut altered = original();
    altered.stamp.modified.0 = altered.stamp.modified.0.saturating_sub(1);
    assert!(reopen(&altered).is_err());
    let mut bytes = Vec::new();
    reopen(&original())?.read_to_end(&mut bytes)?;
    assert_eq!(bytes, b"test");
    std::fs::rename(root.join("original"), root.join("old"))?;
    parent.put_new("original", b"original")?;
    assert!(reopen(&original()).is_err());
    checked.remove()?;
    std::fs::remove_file(root.join("old"))?;
    std::fs::remove_file(root.join("original"))?;
    session.remove()
}

#[test]
fn calibrated_stream_hashes_once_and_stops_on_cancellation() -> Result<()> {
    use crate::fsx::DiagnosticSession;
    let mut session = DiagnosticSession::create()?;
    let dir = Directory::absolute(&session.path().join("work"))?;
    let data = vec![11; (8 << 20) + 1];
    dir.put_new("payload", &data)?;
    let file = dir.read("payload")?;
    let stamp = Stamp::read(&file)?;
    let mut allow = || Ok(());
    let mut partial = Stream::new(&file, stamp, &mut allow)?;
    partial.rewind()?;
    partial.read_exact(&mut [0; 1])?;
    assert!(partial.rewind().is_err());
    assert!(partial.finish().is_err());
    let mut calls = 0;
    let mut stop = || {
        calls += 1;
        ensure(calls == 1)
    };
    let mut stopped = Stream::new(&file, stamp, &mut stop)?;
    stopped.rewind()?;
    assert!(io::copy(&mut stopped, &mut io::sink()).is_err());
    assert_eq!(stopped.bytes, 8 << 20);
    let mut all = Stream::new(&file, stamp, &mut allow)?;
    assert_eq!(all.seek(SeekFrom::End(0))?, stamp.len);
    all.rewind()?;
    assert_eq!(io::copy(&mut all, &mut io::sink())?, stamp.len);
    assert_eq!(all.finish()?, records::digest(&data));
    std::fs::remove_file(session.path().join("work/payload"))?;
    session.remove()
}
