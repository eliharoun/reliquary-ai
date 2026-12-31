//! Build the sealed layout inside disposable staging. No promotion or
//! directory durability assumption, even when all file checks succeed.
use super::*;
use crate::{
    proof::{limited, metadata::Location},
    records,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Trial {
    Clean,
    CorruptParity,
    SwapRecord,
    ShortWrite,
    SyncFailure,
}

struct Member<'a> {
    dir: &'a Directory,
    name: &'static str,
    file: File,
    stamp: Stamp,
    digest: String,
}

impl<'a> Member<'a> {
    fn finish(
        dir: &'a Directory,
        name: &'static str,
        mut file: File,
        digest: String,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<Self> {
        file.flush()?;
        sync(&file)?;
        let stamp = Stamp::read(&file)?;
        let member = Self {
            dir,
            name,
            file,
            stamp,
            digest,
        };
        member.check()?;
        Ok(member)
    }

    fn check(&self) -> Result<()> {
        private_file(&self.file)?;
        recheck(self.dir, self.name, &self.file)?;
        let named = self.dir.read(self.name)?;
        private_file(&named)?;
        if Stamp::read(&self.file)? != self.stamp
            || checked_digest(named, self.stamp)? != self.digest
        {
            return Err(BAD);
        }
        recheck(self.dir, self.name, &self.file)
    }
}

pub(super) fn exercise(
    output: &Stage<'_>,
    proof: &Proof,
    evidence: &Directory,
    guide: &str,
    trial: Trial,
    path: &Path,
    active: impl Fn() -> Result<()>,
) -> Result<()> {
    let stage = &output.stage;
    let payload = output.bound()?;
    let repair = create(stage, "repair", &active)?;
    let guard = || {
        active()?;
        verify(output.root, "stage", stage)?;
        verify(stage, "repair", &repair)?;
        verify(stage, "files", &output.files)?;
        output.files.check_names(&[("payload".into(), false)])?;
        private_file(&output.file)?;
        if Stamp::read(&output.file)? != payload {
            return Err(BAD);
        }
        recheck(&output.files, "payload", &output.file)
    };

    guard()?;
    let tree = Tree::open(stage)?;
    let mut parity = private_create(&repair, "recovery.bin")?;
    guard()?;
    let mut index = private_create(&repair, "index.bin")?;
    guard()?;
    // Only two parity hashes for the pinned one-file fixture.
    let mut scratch = io::Cursor::new(Vec::new());
    proof
        .reference
        .rebuild(&tree, &mut parity, &mut index, &mut scratch)?;
    assert_eq!(scratch.into_inner().len(), 64);
    guard()?;
    let digest = |key: &str| {
        proof
            .reference
            .manifest()
            .data
            .pointer(key)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .ok_or(BAD)
    };
    let parity = Member::finish(
        &repair,
        "recovery.bin",
        parity,
        digest("/repair/recovery_sha256")?,
        File::sync_all,
    )?;
    let index = Member::finish(
        &repair,
        "index.bin",
        index,
        digest("/repair/index_sha256")?,
        File::sync_all,
    )?;
    let copy = limited(&repair, "index.bin", 200)?.ok_or(BAD)?;
    if records::digest(&copy) != index.digest {
        return Err(BAD);
    }
    guard()?;
    let mut duplicate = private_create(&repair, "index.copy.bin")?;
    duplicate.write_all(&copy)?;
    let duplicate = Member::finish(
        &repair,
        "index.copy.bin",
        duplicate,
        index.digest.clone(),
        File::sync_all,
    )?;
    let mut members = vec![parity, index, duplicate];
    let seal = proof.restore_metadata(evidence)?;
    let mut injected = None;
    let result = seal.emit(&proof.reference, |location, name, bytes| {
        guard()?;
        let dir = match location {
            Location::Root => stage,
            Location::Repair => &repair,
        };
        if name == "README.txt" {
            assert_eq!(bytes, guide.as_bytes());
        }
        let mut file = private_create(dir, name)?;
        if name == "SHA256SUMS" && trial == Trial::ShortWrite {
            file.write_all(bytes.get(..1).ok_or(BAD)?)?;
            injected = Some((BAD, 1));
        } else {
            file.write_all(bytes)?;
        }
        members.push(Member::finish(
            dir,
            name,
            file,
            records::digest(bytes),
            |file| {
                if name == "SHA256SUMS" && trial == Trial::SyncFailure {
                    injected = Some((Failure::io(io::ErrorKind::StorageFull), bytes.len() as u64));
                    return Err(io::ErrorKind::StorageFull.into());
                }
                file.sync_all()
            },
        )?);
        Ok(())
    });
    if let Some((expected, size)) = injected {
        assert_eq!(result, Err(expected));
        assert_eq!(stage.read("SHA256SUMS")?.metadata()?.len(), size);
        assert!(!stage.present("README.txt")?);
        return guard();
    }
    result?;
    let check_members = || {
        guard()?;
        stage.check_names(&[
            ("README.txt".into(), false),
            ("SHA256SUMS".into(), false),
            ("files".into(), true),
            ("model.json".into(), false),
            ("model.json.sig".into(), false),
            ("repair".into(), true),
        ])?;
        repair.check_names(&[
            ("index.bin".into(), false),
            ("index.copy.bin".into(), false),
            ("model.json.copy".into(), false),
            ("model.json.sig.copy".into(), false),
            ("recovery.bin".into(), false),
        ])?;
        for member in &members {
            member.check()?;
        }
        guard()
    };
    let inspect = |after_scan: &mut dyn FnMut() -> Result<()>| {
        check_members()?;
        if !proof.scan(stage)?.intact() {
            return Err(BAD);
        }
        // A digest alone cannot bind a freshly reopened file to the
        // original private handle, even after a successful scan.
        after_scan()?;
        check_members()
    };
    inspect(&mut || Ok(()))?;
    match trial {
        Trial::CorruptParity => {
            let mut file = members
                .iter()
                .find(|m| m.name == "recovery.bin")
                .ok_or(BAD)?
                .file
                .try_clone()?;
            file.rewind()?;
            let mut byte = [0];
            std::io::Read::read_exact(&mut file, &mut byte)?;
            let [first] = byte;
            file.rewind()?;
            file.write_all(&[first ^ 1])?;
            file.sync_all()?;
            assert!(!proof.scan(stage)?.intact());
            assert_eq!(inspect(&mut || Ok(())), Err(BAD));
        }
        Trial::SwapRecord => {
            let original = members.iter().find(|m| m.name == "model.json").ok_or(BAD)?;
            let record = limited(evidence, "model.json", 16 << 20)?.ok_or(BAD)?;
            assert_eq!(records::digest(&record), proof.pin.record);
            let mut swapped = false;
            let result = inspect(&mut || {
                let held = create(output.root, "held", guard)?;
                fs::rename(path.join("stage/model.json"), path.join("held/model.json"))?;
                recheck(&held, "model.json", &original.file)?;
                let mut replacement = private_create(stage, "model.json")?;
                replacement.write_all(&record)?;
                replacement.sync_all()?;
                assert_ne!(Stamp::read(&replacement)?.id, original.stamp.id);
                swapped = true;
                Ok(())
            });
            assert!(swapped);
            assert!(proof.scan(stage)?.intact());
            assert_eq!(original.check(), Err(BAD));
            assert_eq!(result, Err(BAD));
            assert_eq!(inspect(&mut || Ok(())), Err(BAD));
        }
        Trial::Clean => inspect(&mut || Ok(()))?,
        Trial::ShortWrite | Trial::SyncFailure => return Err(BAD),
    }
    Ok(())
}
