//! Unpublished NTFS staging trial for the single signed recovery-v1 payload.
//! No caller-selected paths, production writes, promotion or durability claim.
use super::*;
use crate::{
    inspect::Replacement,
    proof::Proof,
    reader::{Tree, observations},
};
use std::io::SeekFrom;

mod seal;

const IDENTITY: &str = "67d483bcd5d8f3ae394454da141a1ff2cc35392b0f84f3ad097c00f834c3db39";
const DIGEST: &str = "3266304f31be278d06c3bd3eb9aa3e00c59bedec0a890de466568b0b90b0e01f";
const PAYLOAD: &str = "files/payload";
const SIZE: u64 = 65_537;
const BLOCK: &[u8] = &[0; 65_536];

// Parity repairs can arrive after later, intact blocks. Track exact coverage:
// neither the file length nor even a matching hash proves a zero block arrived.
struct Stage<'a> {
    root: &'a Directory,
    stage: Directory,
    files: Directory,
    file: File,
    id: Id,
    mask: u8,
}

impl<'a> Stage<'a> {
    fn new(root: &'a Directory) -> Result<Self> {
        let stage = create(root, "stage", || Ok(()))?;
        let files = create(&stage, "files", || verify(root, "stage", &stage))?;
        verify(root, "stage", &stage)?;
        let file = private_create(&files, "payload")?;
        let id = Stamp::read(&file)?.id;
        let output = Self {
            root,
            stage,
            files,
            file,
            id,
            mask: 0,
        };
        output.bound()?;
        Ok(output)
    }

    fn bound(&self) -> Result<Stamp> {
        verify(self.root, "stage", &self.stage)?;
        verify(&self.stage, "files", &self.files)?;
        self.stage.check_names(&[("files".into(), true)])?;
        self.files.check_names(&[("payload".into(), false)])?;
        private_file(&self.file)?;
        let stamp = Stamp::read(&self.file)?;
        let named = self.files.read("payload")?;
        private_file(&named)?;
        if stamp.id != self.id || stamp.len > SIZE || Stamp::read(&named)? != stamp {
            return Err(BAD);
        }
        recheck(&self.files, "payload", &self.file)?;
        verify(&self.stage, "files", &self.files)?;
        verify(self.root, "stage", &self.stage)?;
        Ok(stamp)
    }

    fn put(&mut self, part: Replacement<'_>, live: impl Fn() -> Result<()>) -> Result<()> {
        self.put_with_sync(part, live, File::sync_all)
    }

    fn put_with_sync(
        &mut self,
        part: Replacement<'_>,
        live: impl Fn() -> Result<()>,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<()> {
        let bit = match (part.path, part.offset, part.bytes.len()) {
            (PAYLOAD, 0, 65_536) => 1,
            (PAYLOAD, 65_536, 1) => 2,
            _ => return Err(BAD),
        };
        if self.mask & bit != 0 {
            return Err(BAD);
        }
        let before = self.bound()?;
        self.file.seek(SeekFrom::Start(part.offset))?;
        live()?;
        if self.bound()? != before {
            return Err(BAD);
        }
        self.file.write_all(part.bytes)?;
        self.file.flush()?;
        sync(&self.file)?;
        if self.bound()?.len != before.len.max(part.offset + part.bytes.len() as u64) {
            return Err(BAD);
        }
        live()?;
        self.mask |= bit;
        Ok(())
    }

    fn finish(&self, mut live: impl FnMut() -> Result<()>) -> Result<()> {
        live()?;
        let stamp = self.bound()?;
        if self.mask != 3 || stamp.len != SIZE {
            return Err(BAD);
        }
        let readback = || -> Result<()> {
            let named = self.files.read("payload")?;
            private_file(&named)?;
            if checked_digest(named, stamp)? != DIGEST || self.bound()? != stamp {
                return Err(BAD);
            }
            Ok(())
        };
        readback()?;
        live()?;
        // Last-write time can lag while the writing handle is open.
        // Verify the bytes again after the final authority check.
        readback()
    }
}

fn prepare(path: &Path) -> Result<String> {
    let raw: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/contracts/recovery-v1.json"
    )))
    .map_err(|_| BAD)?;
    let field = |name: &str| raw.get(name).and_then(|v| v.as_str()).ok_or(BAD);
    let proof = path.join("evidence");
    let source = path.join("source");
    fs::create_dir(&proof)?;
    fs::create_dir_all(source.join("files"))?;
    fs::create_dir(source.join("repair"))?;
    for name in [
        "identity.json",
        "model.json",
        "model.json.sig",
        "SHA256SUMS",
        "README.txt",
    ] {
        fs::write(proof.join(name), field(name)?)?;
    }
    for name in ["model.json", "model.json.sig"] {
        fs::write(source.join(name), field(name)?)?;
        fs::write(
            source.join("repair").join(format!("{name}.copy")),
            field(name)?,
        )?;
    }
    let index = field("index")?
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| BAD)?, 16).map_err(|_| BAD)
        })
        .collect::<Result<Vec<_>>>()?;
    fs::write(proof.join("index.bin"), index)?;
    fs::write(source.join(PAYLOAD), BLOCK)?;
    fs::write(source.join("repair/recovery.bin"), vec![0; 131_072])?;
    Ok(field("guide")?.to_owned())
}

#[test]
fn windows_stage_reconstructed_payload() -> Result<()> {
    use seal::Trial::*;
    for trial in [Clean, CorruptParity, SwapRecord, ShortWrite, SyncFailure] {
        reconstructed(trial)?;
    }
    Ok(())
}

fn reconstructed(trial: seal::Trial) -> Result<()> {
    fixture(|path, root| {
        let guide = prepare(path)?;
        let evidence = root.child("evidence")?;
        let source = root.child("source")?;
        evidence.separate(&source)?;
        let proof = Proof::read(&evidence)?;
        let files = proof
            .reference
            .manifest()
            .data
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or(BAD)?;
        let [entry] = files.as_slice() else {
            return Err(BAD);
        };
        if proof.identity_sha256 != IDENTITY
            || entry.get("path").and_then(|v| v.as_str()) != Some(PAYLOAD)
            || entry.get("size").and_then(|v| v.as_u64()) != Some(SIZE)
            || entry.get("sha256").and_then(|v| v.as_str()) != Some(DIGEST)
        {
            return Err(BAD);
        }
        let metadata = observations(&source)?;
        let tree = Tree::open(&source)?;
        let (check, external) = proof.scan_with_evidence(&source, &evidence)?;
        assert!(external && !check.intact());
        let index = proof
            .restore_reader(&evidence, &source, &check, &[])?
            .ok_or(BAD)?;
        let mut output = Stage::new(&root)?;
        output.stage.separate(&source)?;
        output.stage.separate(&evidence)?;
        let active = || {
            tree.stable()?;
            if observations(&source)? != metadata
                || root.child("source")?.identity() != source.identity()
                || root.child("evidence")?.identity() != evidence.identity()
            {
                return Err(BAD);
            }
            proof.recheck_files(&evidence)
        };
        let rescue = proof.reference.rescue(&tree, &[], index, |part| {
            output.put(part, active).map_err(Into::into)
        })?;
        assert_eq!(rescue.reconstructed, 1);
        assert_eq!(rescue.donor_bytes, 0);
        output.finish(active)?;
        seal::exercise(&output, &proof, &evidence, &guide, trial, path, active)?;
        active()?;
        readback(&mut source.read_path(PAYLOAD)?, BLOCK)?;
        let mut names = vec![("evidence".into(), true)];
        if trial == seal::Trial::SwapRecord {
            names.push(("held".into(), true));
        }
        names.extend([("source".into(), true), ("stage".into(), true)]);
        root.check_names(&names)
    })
}

fn part(offset: u64, bytes: &[u8]) -> Replacement<'_> {
    Replacement {
        path: PAYLOAD,
        offset,
        bytes,
    }
}

#[test]
fn windows_stage_bad_ranges() -> Result<()> {
    fixture(|_, root| {
        let mut output = Stage::new(&root)?;
        for bad in [
            part(1, BLOCK),
            part(0, &[0]),
            part(u64::MAX, &[0]),
            part(65_536, &[0, 0]),
            Replacement {
                path: "files/../payload",
                ..part(0, BLOCK)
            },
        ] {
            assert_eq!(output.put(bad, || Ok(())), Err(BAD));
        }
        assert_eq!(output.bound()?.len, 0);
        output.put(part(65_536, &[0]), || Ok(()))?;
        assert_eq!(output.put(part(65_536, &[1]), || Ok(())), Err(BAD));
        output.put(part(0, BLOCK), || Ok(()))?;
        output.finish(|| Ok(()))
    })
}

#[test]
fn windows_stage_interrupted() -> Result<()> {
    fixture(|_, root| {
        let mut output = Stage::new(&root)?;
        output.put(part(0, BLOCK), || Ok(()))?;
        let mut attempted = false;
        let result = output.put_with_sync(
            part(65_536, &[0]),
            || Ok(()),
            |file| {
                attempted = true;
                assert_eq!(file.metadata()?.len(), SIZE);
                Err(io::ErrorKind::StorageFull.into())
            },
        );
        assert!(attempted);
        assert_eq!(result, Err(Failure::io(io::ErrorKind::StorageFull)));
        assert_eq!(output.mask, 1);
        assert_eq!(output.finish(|| Ok(())), Err(BAD));
        Ok(())
    })?;
    fixture(|_, root| {
        let mut output = Stage::new(&root)?;
        output.put(part(0, BLOCK), || Ok(()))?;
        output.put(part(65_536, &[0]), || Ok(()))?;
        let mut writer = output.file.try_clone()?;
        let mut checks = 0;
        let result = output.finish(|| {
            checks += 1;
            if checks == 2 {
                writer.seek(SeekFrom::Start(SIZE - 1))?;
                writer.write_all(&[1])?;
                writer.sync_all()?;
            }
            Ok(())
        });
        assert_eq!(checks, 2);
        assert_eq!(result, Err(BAD));
        let mut changed = BLOCK.to_vec();
        changed.push(1);
        readback(&mut writer, &changed)
    })?;
    fixture(|_, root| {
        let mut output = Stage::new(&root)?;
        output.put(part(65_536, &[0]), || Ok(()))?;
        let interrupted = Failure::io(io::ErrorKind::Interrupted);
        assert_eq!(
            output.put(part(0, BLOCK), || Err(interrupted)),
            Err(interrupted)
        );
        assert_eq!(output.bound()?.len, SIZE);
        assert_eq!(output.finish(|| Ok(())), Err(BAD));
        Ok(())
    })?;
    for truncate in [true, false] {
        fixture(|_, root| {
            let mut output = Stage::new(&root)?;
            output.put(part(0, BLOCK), || Ok(()))?;
            output.put(part(65_536, &[0]), || Ok(()))?;
            if truncate {
                output.file.set_len(SIZE - 1)?;
            } else {
                output.file.rewind()?;
                output.file.write_all(&[1])?;
            }
            output.file.sync_all()?;
            assert_eq!(output.finish(|| Ok(())), Err(BAD));
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn windows_stage_wrong_identity() -> Result<()> {
    fixture(|path, root| {
        let mut output = Stage::new(&root)?;
        output.put(part(0, BLOCK), || Ok(()))?;
        let original = path.join("stage/files/payload");
        // Use a second link outside the stage to isolate the link-count check.
        let link = path.join("linked");
        fs::hard_link(&original, &link)?;
        assert_eq!(output.put(part(65_536, &[0]), || Ok(())), Err(BAD));
        assert_eq!(fs::read(link)?, BLOCK);
        Ok(())
    })?;
    fixture(|path, root| {
        let mut output = Stage::new(&root)?;
        output.put(part(0, BLOCK), || Ok(()))?;
        let held = create(&root, "held", || Ok(()))?;
        // Keep the original handle while a byte-identical private sibling
        // takes its name. Both files must survive without the final byte.
        fs::rename(path.join("stage/files/payload"), path.join("held/payload"))?;
        recheck(&held, "payload", &output.file)?;
        let mut replacement = private_create(&output.files, "payload")?;
        replacement.write_all(BLOCK)?;
        replacement.sync_all()?;
        assert_ne!(Stamp::read(&replacement)?.id, output.id);
        assert_eq!(output.put(part(65_536, &[0]), || Ok(())), Err(BAD));
        readback(&mut replacement, BLOCK)?;
        readback(&mut output.file, BLOCK)
    })
}

#[test]
fn windows_stage_changed_permissions() -> Result<()> {
    use fs_at::os::windows::OpenOptionsExt as _;
    use windows_permissions::{
        LocalBox, SecurityDescriptor,
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Security},
        utilities::current_process_sid,
        wrappers::{ConvertSidToStringSid, GetSecurityDescriptorDacl, SetSecurityInfo},
    };
    use windows_sys::Win32::Storage::FileSystem::WRITE_DAC;

    fixture(|_, root| {
        let mut output = Stage::new(&root)?;
        let mut control = fs_at::OpenOptions::default()
            .desired_access(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
            .follow(false)
            .open_at(&output.files.file, "payload")?;
        assert_eq!(Stamp::read(&control)?.id, output.id);
        private_file(&control)?;
        // Narrow to an explicit owner-only rule on this empty trial file.
        let current = current_process_sid()?;
        let sid = ConvertSidToStringSid(&current)?
            .into_string()
            .map_err(|_| BAD)?;
        let descriptor: LocalBox<SecurityDescriptor> = format!("D:P(A;;FRFWSD;;;{sid})").parse()?;
        let dacl = GetSecurityDescriptorDacl(&descriptor)?.ok_or(BAD)?;
        SetSecurityInfo(
            &mut control,
            SE_FILE_OBJECT,
            Security::Dacl | Security::ProtectedDacl,
            None,
            None,
            Some(dacl),
            None,
        )?;
        let denied = Failure::io(io::ErrorKind::PermissionDenied);
        assert_eq!(private_file(&control), Err(denied));
        assert_eq!(output.put(part(0, BLOCK), || Ok(())), Err(denied));
        assert_eq!(Stamp::read(&output.file)?.len, 0);
        recheck(&output.files, "payload", &output.file)
    })
}
