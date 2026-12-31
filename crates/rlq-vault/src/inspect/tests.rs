static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
use super::*;
use crate::records::{Identity, digest};
use rlq_repair::encode;
use serde_json::json;
use std::io::Cursor;

const FILE: &str = "files/model.gguf";
struct Fixture {
    reads: std::cell::Cell<u64>,
    reference: Reference,
    parity: Vec<u8>,
    index: Vec<u8>,
    length: Option<u64>,
    bad: BTreeSet<u64>,
    fault: bool,
    change_after: Option<u64>,
    extra: bool,
    seeds: Vec<u64>,
    wipe: Option<std::ops::Range<u64>>,
}
fn generate(state: &mut u64, out: &mut [u8]) {
    for word in out.chunks_exact_mut(8) {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        word.copy_from_slice(&state.to_le_bytes());
    }
}
impl Snapshot for Fixture {
    fn payload_names(&self) -> Result<BTreeSet<String>> {
        let mut paths = BTreeSet::new();
        if self.length.is_some() {
            paths.insert(FILE.into());
        }
        if self.extra {
            paths.insert("files/other".into());
        }
        Ok(paths)
    }
    fn length(&self, path: &str) -> Result<Option<u64>> {
        match path {
            FILE => Ok(self.length),
            RECOVERY => Ok(Some(self.parity.len() as u64)),
            _ => Err(Error::Conflict),
        }
    }
    fn read_exact(&self, path: &str, offset: u64, out: &mut [u8]) -> Result<()> {
        self.reads.set(self.reads.get() + out.len() as u64);
        let changed = self
            .change_after
            .is_some_and(|limit| self.reads.get() > limit);
        if self.fault && (self.change_after.is_none() || changed) {
            return Err(Error::Io(io::ErrorKind::PermissionDenied));
        }
        if path == FILE {
            let block = offset / BLOCK as u64;
            let mut state = *self.seeds.get(block as usize).ok_or(Error::Conflict)?;
            generate(&mut state, out);
            if let Some(range) = &self.wipe {
                let a = range.start.saturating_sub(offset).min(out.len() as u64);
                let b = range.end.saturating_sub(offset).min(out.len() as u64);
                out.get_mut(a as usize..b as usize)
                    .ok_or(Error::Conflict)?
                    .fill(0);
            }
            if self.bad.contains(&block) {
                out.fill(0);
            }
        } else {
            let start = offset as usize;
            out.copy_from_slice(
                self.parity
                    .get(start..start + out.len())
                    .ok_or(Error::Conflict)?,
            );
        }
        if changed {
            out.fill(0);
        }
        Ok(())
    }
}
fn hex(bytes: &Hash) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for byte in bytes {
        let _ = write!(s, "{byte:02x}");
    }
    s
}
fn fixture(size: u64) -> Result<Fixture> {
    let mut parity = Vec::new();
    let mut index = Vec::new();
    let mut seeds = Vec::new();
    let mut state = 5;
    let mut sha = Sha256::new();
    let seal = encode(
        &[size],
        |_, _, buf| {
            seeds.push(state);
            generate(&mut state, buf);
            sha.update(buf);
            Ok(())
        },
        &mut parity,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    let hash = hex(&sha.finalize().into());
    let sums = format!("{hash}  {FILE}\n");
    let mut data = records::parse(include_bytes!("../../../../fuzz/seeds/record"))?;
    let object = data.as_object_mut().ok_or(Error::Conflict)?;
    object.insert("files".into(),json!([{"path":FILE,"size":size,"sha256":hash,"matched_publisher":false,"publisher_hash":null,"role":"weights"}]));
    object.insert("content_id".into(), digest(sums.as_bytes()).into());
    object.insert("total_bytes".into(), size.into());
    object.insert("repair".into(),json!({"format":"rlq-rs-1","index_sha256":hex(&seal.index_hash),"recovery_sha256":hex(&seal.recovery_hash)}));
    object.insert(
        "variant".into(),
        json!({"purpose":"archive","label":"synthetic","entry":null,"projector":null}),
    );
    object.insert(
        "licence".into(),
        json!({"file":null,"id":null,"gated":false,"allows_sharing":false}),
    );
    let key = Identity(ed25519_dalek::SigningKey::from_bytes(&[7; 32]));
    let bytes = data.to_string();
    let sig = key.sign(bytes.as_bytes())?;
    let vault = Uuid::now_v7();
    let public = key.public_key();
    let unknown = Reference::new(vault, &public, bytes.as_bytes(), &sig, None)?;
    let reference = Reference::new(vault, &public, bytes.as_bytes(), &sig, Some(unknown.pin()))?;
    Ok(Fixture {
        reads: Default::default(),
        reference,
        parity,
        index,
        seeds,
        wipe: None,
        length: Some(size),
        bad: BTreeSet::new(),
        fault: false,
        change_after: None,
        extra: false,
    })
}
impl Fixture {
    fn scan(&self) -> Result<Assessment> {
        let reader = Cursor::new(&self.index);
        self.reference.check(
            self,
            Some(self.reference.manifest.sums.as_bytes()),
            [Some(reader.clone()), Some(reader)],
            |_| Ok(()),
        )
    }
}

#[test]
fn f12_v07_last_window_refusal() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(314572800)?;
    assert_eq!(sample.reference.pin().content, expected_id(1)?);
    sample.bad.insert(0);
    sample.bad.extend(4096..4133);
    let before = sample.bad.clone();
    let mut deficits = Vec::new();
    let index = Cursor::new(&sample.index);
    let report = sample
        .reference
        .check(&sample, None, [Some(index), None], |d| {
            deficits.push(d.deficit());
            Ok(())
        })?;
    assert_eq!(deficits, [0, 1]);
    assert_eq!(report.damaged_blocks, 38);
    assert_eq!(report.deficit, 1);
    assert_eq!(
        report.deficit_windows,
        [WindowDeficit {
            window: 1,
            blocks: 1
        }]
    );
    assert_eq!(
        sample.reference.reconstruct(
            &sample,
            sample.reference.manifest.sums.as_bytes(),
            Cursor::new(&sample.index),
            |_| panic!("unexpected output")
        ),
        Err(Error::Insufficient(1))
    );
    assert_eq!(sample.bad, before);
    assert_eq!(report.index_valid, [true, false]);
    assert!(!report.sums_match);
    Ok(())
}
#[test]
fn bounded_damage_list() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(131072)?;
    sample.bad.extend([0, 1]);
    let mut report = sample.scan()?;
    assert_eq!(report.damaged_blocks, 2);
    assert_eq!(report.affected_files.len(), 1);
    for i in 0..40 {
        report.note_file(&format!("files/{i}"), 0, None);
    }
    assert_eq!(report.affected_files.len(), 32);
    assert_eq!(report.omitted_files, 9);
    Ok(())
}
#[test]
fn f12_v09_v10_v13() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(65536)?;
    let healthy = sample.scan()?;
    assert!(
        healthy.identity_confirmed && healthy.sums_match && healthy.index_valid == [true, true]
    );
    assert_eq!(healthy.damaged_blocks, 0);
    sample.length = Some(65537);
    assert_eq!(sample.scan()?.long_files, 1);
    sample.length = Some(65535);
    assert_eq!(sample.scan()?.damaged_blocks, 1);
    sample.length = None;
    assert_eq!(sample.scan()?.lengths_changed, 1);
    sample.length = Some(65536);
    sample.extra = true;
    assert!(sample.scan()?.extra);
    assert!(sample.scan()?.affected_files.is_empty());
    sample.fault = true;
    assert_eq!(
        sample.scan(),
        Err(Error::Io(io::ErrorKind::PermissionDenied))
    );
    sample.fault = false;
    sample.parity.pop();
    assert_eq!(sample.scan()?.damaged_recovery, 1);
    sample.index.push(0);
    let report = sample.scan()?;
    assert_eq!(report.index_valid, [false, false]);
    assert_eq!(report.differing_files, 0);
    sample.bad.insert(0);
    assert_eq!(sample.scan()?.differing_files, 1);
    let mut empty = fixture(0)?;
    empty.length = None;
    assert_eq!(empty.scan()?.lengths_changed, 1);
    assert_eq!(empty.scan()?.affected_files.len(), 1);
    Ok(())
}

#[test]
fn f11_v06_mixed_parity_and_data() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(64 << 20)?;
    sample
        .parity
        .get_mut(..40 * BLOCK)
        .ok_or(Error::Conflict)?
        .fill(0);
    sample.bad.extend(0..12);
    let sums = sample.reference.manifest.sums.as_bytes();
    let mut count = 0;
    let report =
        sample
            .reference
            .reconstruct(&sample, sums, Cursor::new(&sample.index), |range| {
                assert_eq!(range.path, FILE);
                let mut state = *sample
                    .seeds
                    .get(range.offset as usize / BLOCK)
                    .ok_or(Error::Conflict)?;
                let mut expected = vec![0; range.bytes.len()];
                generate(&mut state, &mut expected);
                assert_eq!(range.bytes, expected);
                count += 1;
                Ok(())
            })?;
    assert_eq!(count, 12);
    assert_eq!(report.damaged_recovery, 40);
    sample.bad.insert(12);
    assert_eq!(
        sample
            .reference
            .reconstruct(&sample, sums, Cursor::new(&sample.index), |_| panic!(
                "unexpected output"
            )),
        Err(Error::Insufficient(1))
    );
    Ok(())
}

fn verify_restored(sample: &Fixture, count: usize) -> Result<()> {
    let mut actual = 0;
    sample.reference.reconstruct(
        sample,
        sample.reference.manifest.sums.as_bytes(),
        Cursor::new(&sample.index),
        |range| {
            let mut seed = *sample
                .seeds
                .get(range.offset as usize / BLOCK)
                .ok_or(Error::Conflict)?;
            let mut expected = vec![0; range.bytes.len()];
            generate(&mut seed, &mut expected);
            assert_eq!(range.bytes, expected);
            actual += 1;
            Ok(())
        },
    )?;
    assert_eq!(actual, count);
    Ok(())
}
fn refuse(sample: &Fixture, short: u64) {
    assert_eq!(
        sample.reference.reconstruct(
            sample,
            sample.reference.manifest.sums.as_bytes(),
            Cursor::new(&sample.index),
            |_| panic!("unexpected output")
        ),
        Err(Error::Insufficient(short))
    );
}
#[test]
fn f11_v03_v04_ranges() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(300 << 20)?;
    sample.wipe = Some(7340035..7340035 + (12 << 20));
    verify_restored(&sample, 193)?;
    sample.wipe = Some(7340032..7340032 + (13 << 20));
    refuse(&sample, 3);
    Ok(())
}
#[test]
fn f11_v05_short_tail() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture(280 << 20)?;
    sample.length = Some(279 << 20);
    verify_restored(&sample, 16)
}
#[test]
fn f11_v08_final_budget() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut sample = fixture((1 << 30) + (1 << 20))?;
    sample.bad.extend(16384..16386);
    verify_restored(&sample, 2)?;
    sample.bad.insert(16386);
    refuse(&sample, 1);
    Ok(())
}

#[test]
fn v16_changed_staging_and_v12_recheck() -> Result<()> {
    let mut sample = fixture(65536)?;
    let first = sample.reference.files.first().ok_or(Error::Conflict)?;
    let expected = [Incoming {
        path: FILE,
        length: 65536,
        sha256: first.hash,
    }];
    let mut parity = Vec::new();
    let mut index = Vec::new();
    protect(
        &sample,
        &expected,
        &mut parity,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    assert_eq!(index, sample.index);
    assert_eq!(parity, sample.parity);
    sample.bad.insert(0);
    assert!(matches!(
        protect(
            &sample,
            &expected,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Cursor::new(Vec::new())
        ),
        Err(Error::Conflict)
    ));
    assert_eq!(sample.scan()?.damaged_blocks, 1);
    Ok(())
}
#[test]
fn v11_backup_never_clears_auth_failure() -> Result<()> {
    let key = Identity(ed25519_dalek::SigningKey::from_bytes(&[12; 32]));
    let record = include_bytes!("../../../../fuzz/seeds/record");
    let signature = key.sign(record)?;
    let vault = Uuid::now_v7();
    let public = key.public_key();
    let reference = Reference::new(vault, &public, record, &signature, None)?;
    let evidence = Evidence {
        record: Some(b"bad"),
        signature: Some(&signature),
        record_copy: Some(record),
        signature_copy: None,
    };
    let (diagnosis, status) = evidence.diagnose(vault, &public, Some(reference.pin()))?;
    assert_eq!(
        status,
        [
            Replica::Altered,
            Replica::Valid,
            Replica::Valid,
            Replica::Absent
        ]
    );
    assert!(!diagnosis.confirmed);
    Ok(())
}

#[test]
fn v10_rebuild_only_from_verified_files() -> Result<()> {
    let mut sample = fixture(8192)?;
    let original = sample.parity.clone();
    let original_index = sample.index.clone();
    sample.parity.clear();
    sample.index.clear();
    let mut parity = Vec::new();
    let mut index = Vec::new();
    sample.reference.rebuild(
        &sample,
        &mut parity,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    assert_eq!(original, parity);
    assert_eq!(original_index, index);
    sample.bad.insert(0);
    assert_eq!(
        sample.reference.rebuild(
            &sample,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Cursor::new(Vec::new())
        ),
        Err(Error::Conflict)
    );
    Ok(())
}

#[test]
fn f11_v02_missing_and_flipped() -> Result<()> {
    use std::collections::BTreeMap;
    struct Files(BTreeMap<String, Vec<u8>>);
    impl Snapshot for Files {
        fn payload_names(&self) -> Result<BTreeSet<String>> {
            Ok(self
                .0
                .keys()
                .filter(|p| p.starts_with("files/"))
                .cloned()
                .collect())
        }
        fn length(&self, path: &str) -> Result<Option<u64>> {
            Ok(self.0.get(path).map(|v| v.len() as u64))
        }
        fn read_exact(&self, path: &str, offset: u64, out: &mut [u8]) -> Result<()> {
            let n = offset as usize;
            out.copy_from_slice(
                self.0
                    .get(path)
                    .and_then(|v| v.get(n..n + out.len()))
                    .ok_or(Error::Conflict)?,
            );
            Ok(())
        }
    }
    let mut files = Files(BTreeMap::new());
    let mut metadata = Vec::new();
    let mut sums = String::new();
    let mut total = 0u64;
    for (path, mut seed, size) in [
        ("files/a.bin", 1, 200000usize),
        ("files/b.json", 2, 17),
        ("files/c.empty", 3, 0),
        ("files/d.bin", 4, 196608),
    ] {
        let mut bytes = vec![0; size.next_multiple_of(8)];
        generate(&mut seed, &mut bytes);
        bytes.truncate(size);
        let hash = digest(&bytes);
        sums.push_str(&format!("{hash}  {path}\n"));
        total += size as u64;
        metadata.push(json!({"path":path,"size":size,"sha256":hash,"role":"weights","publisher_hash":null,"matched_publisher":false}));
        files.0.insert(path.to_owned(), bytes);
    }
    assert_eq!(digest(sums.as_bytes()), expected_id(0)?);
    let expected = files
        .0
        .iter()
        .map(|(path, v)| Incoming {
            path,
            length: v.len() as u64,
            sha256: Sha256::digest(v).into(),
        })
        .collect::<Vec<_>>();
    let mut parity = Vec::new();
    let mut index = Vec::new();
    let seal = protect(
        &files,
        &expected,
        &mut parity,
        &mut index,
        &mut Cursor::new(Vec::new()),
    )?;
    let mut data = records::parse(include_bytes!("../../../../fuzz/seeds/record"))?;
    let object = data.as_object_mut().ok_or(Error::Conflict)?;
    object.insert("files".into(), json!(metadata));
    object.insert("content_id".into(), digest(sums.as_bytes()).into());
    object.insert("total_bytes".into(), total.into());
    object.insert("repair".into(),json!({"format":"rlq-rs-1","index_sha256":hex(&seal.index_hash),"recovery_sha256":hex(&seal.recovery_hash)}));
    object.insert(
        "variant".into(),
        json!({"purpose":"archive","label":"synthetic","entry":null,"projector":null}),
    );
    object.insert(
        "licence".into(),
        json!({"file":null,"id":null,"gated":false,"allows_sharing":false}),
    );
    let key = Identity(ed25519_dalek::SigningKey::from_bytes(&[7; 32]));
    let bytes = data.to_string();
    let sig = key.sign(bytes.as_bytes())?;
    let id = Uuid::now_v7();
    let public = key.public_key();
    let pin = records::authenticate(id, &records::public(&public)?, bytes.as_bytes(), &sig)?;
    let reference = Reference::new(id, &public, bytes.as_bytes(), &sig, Some(&pin))?;
    files.0.insert(RECOVERY.into(), parity);
    let mut repaired = Files(files.0.clone());
    repaired.0.remove("files/b.json");
    *repaired
        .0
        .get_mut("files/d.bin")
        .and_then(|v| v.first_mut())
        .ok_or(Error::Conflict)? ^= 1;
    let tested = reference.verify_rescue(&repaired, &[], Cursor::new(&index))?;
    assert_eq!(tested.reconstructed, 2);
    // A valid signature and consistent index do not prove that the original
    // file hashes in the signed manifest agree with those block hashes.
    for (path, bad_padding) in [
        ("files/a.bin", false),
        ("files/b.json", false),
        ("files/c.empty", false),
        ("files/d.bin", false),
        ("files/b.json", true),
    ] {
        let mut inconsistent = data.clone();
        let item = inconsistent
            .get_mut("files")
            .and_then(|v| v.as_array_mut())
            .and_then(|items| {
                items
                    .iter_mut()
                    .find(|item| item.get("path").and_then(|p| p.as_str()) == Some(path))
            })
            .ok_or(Error::Conflict)?;
        let original = files.0.get(path).ok_or(Error::Conflict)?;
        let signed_hash = if bad_padding {
            // The signed one-byte prefix is correct, but the same index and
            // parity reconstruct 16 non-padding bytes after the signed end.
            assert!(original.iter().skip(1).any(|&b| b != 0));
            *item.get_mut("size").ok_or(Error::Conflict)? = 1.into();
            digest(original.first_chunk::<1>().ok_or(Error::Conflict)?)
        } else {
            "0".repeat(64)
        };
        let other_sums = sums.replace(&digest(original), &signed_hash);
        *item.get_mut("sha256").ok_or(Error::Conflict)? = signed_hash.into();
        if bad_padding {
            *inconsistent.get_mut("total_bytes").ok_or(Error::Conflict)? = (total - 16).into();
        }
        *inconsistent.get_mut("content_id").ok_or(Error::Conflict)? =
            digest(other_sums.as_bytes()).into();
        let bytes = inconsistent.to_string();
        let sig = key.sign(bytes.as_bytes())?;
        let pin = records::authenticate(id, &records::public(&public)?, bytes.as_bytes(), &sig)?;
        let other = Reference::new(id, &public, bytes.as_bytes(), &sig, Some(&pin))?;
        assert_eq!(
            other
                .verify_rescue(&repaired, &[], Cursor::new(&index))
                .err(),
            Some(Error::Conflict),
            "{path}, bad_padding = {bad_padding}"
        );
    }
    let mut output = repaired.0.clone();
    let report = reference.reconstruct(&repaired, sums.as_bytes(), Cursor::new(&index), |r| {
        let v = output.entry(r.path.to_owned()).or_default();
        let start = r.offset as usize;
        let end = start + r.bytes.len();
        v.resize(v.len().max(end), 0);
        v.get_mut(start..end)
            .ok_or(Error::Conflict)?
            .copy_from_slice(r.bytes);
        Ok(())
    })?;
    assert_eq!(report.damaged_blocks, 2);
    assert_eq!(files.0, output);
    Ok(())
}

fn expected_id(index: usize) -> Result<String> {
    let vectors: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../../../docs/repair-vectors.json"))
            .map_err(|_| Error::Conflict)?;
    vectors
        .get(index)
        .and_then(|v| v.get("content_id"))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or(Error::Conflict)
}

#[test]
fn f11_f13_two_damaged_copies() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut src = fixture(300 << 20)?;
    let mut donor = fixture(300 << 20)?;
    src.bad.extend(112..320);
    donor.bad.extend(512..720);
    assert_eq!(src.scan()?.deficit, 3);
    assert_eq!(donor.scan()?.deficit, 3);
    src.reads.set(0);
    donor.reads.set(0);
    let mut seen = BTreeSet::new();
    let report = src
        .reference
        .rescue(&src, &[&donor], Cursor::new(&src.index), |part| {
            let i = part.offset / BLOCK as u64;
            let mut state = *src.seeds.get(i as usize).ok_or(Error::Conflict)?;
            let mut expected = [0; BLOCK];
            generate(&mut state, &mut expected);
            assert_eq!(part.bytes, expected.as_slice());
            assert!(seen.insert(i));
            Ok(())
        })?;
    assert_eq!(donor.reads.get(), 196608);
    assert_eq!(seen.len(), 4800);
    assert_eq!(report.donor_bytes, 196608);
    assert_eq!(report.source_bytes, src.reads.get());
    assert_eq!(report.reconstructed, 205);
    donor.reads.set(0);
    src.reads.set(0);
    let verified = src
        .reference
        .verify_rescue(&src, &[&donor], Cursor::new(&src.index))?;
    assert_eq!(verified.reconstructed, 205);
    assert_eq!(verified.donor_bytes, 196608);
    assert_eq!(verified.donor_bytes, donor.reads.get());
    assert_eq!(verified.source_bytes, src.reads.get());
    donor.bad = (114..322).collect();
    assert_eq!(
        src.reference
            .rescue(&src, &[&donor], Cursor::new(&src.index), |_| Ok(()))
            .err(),
        Some(Error::Insufficient(1))
    );
    assert_eq!(src.bad, (112..320).collect());
    assert_eq!(donor.bad, (114..322).collect());
    #[cfg(unix)]
    {
        // Add two more missing positions beyond the second window's 36
        // recovery blocks. Reusing a donor must never count it twice.
        src.bad.extend(4096..4134);
        donor.bad.extend(4096..4134);
        assert_eq!(
            src.reference
                .deficit(&src, &[&donor, &donor], Cursor::new(&src.index))?,
            [
                WindowDeficit {
                    window: 0,
                    blocks: 1
                },
                WindowDeficit {
                    window: 1,
                    blocks: 2
                }
            ]
        );
    }
    Ok(())
}

#[test]
fn rescue_beyond_donor_cache() -> Result<()> {
    let _guard = SERIAL.lock().map_err(|_| Error::Conflict)?;
    let mut src = fixture(18 << 20)?;
    let mut donor = fixture(18 << 20)?;
    // 288 originals and 15 parity positions. The last donor block must
    // remain available to the decoder after the 16 MiB cache fills.
    src.bad.extend(0..272);
    assert_eq!(src.scan()?.deficit, 257);
    let mut seen = BTreeSet::new();
    let report = src
        .reference
        .rescue(&src, &[&donor], Cursor::new(&src.index), |part| {
            let i = part.offset / BLOCK as u64;
            let mut state = *src.seeds.get(i as usize).ok_or(Error::Conflict)?;
            let mut expected = [0; BLOCK];
            generate(&mut state, &mut expected);
            assert_eq!(part.bytes, expected.as_slice());
            assert!(seen.insert(i));
            Ok(())
        })?;
    assert_eq!(report.reconstructed, 15);
    assert_eq!(seen.len(), 288);
    assert_eq!(report.donor_bytes, donor.reads.get());
    assert_eq!(report.donor_bytes, (257 + 8) * BLOCK as u64);
    // Change the overflow block after one successful decoder pass.
    donor.change_after = Some(258 * BLOCK as u64);
    for (fault, expected) in [
        (false, Error::Index),
        (true, Error::Io(io::ErrorKind::PermissionDenied)),
    ] {
        donor.reads.set(0);
        donor.fault = fault;
        let result = src
            .reference
            .rescue(&src, &[&donor], Cursor::new(&src.index), |_| Ok(()));
        assert_eq!(result.err(), Some(expected));
    }
    donor.fault = false;
    donor.change_after = None;
    // Force the overflow position to come from donor parity.
    src.parity.get_mut(..BLOCK).ok_or(Error::Conflict)?.fill(0);
    src.bad.remove(&271);
    donor.bad.extend(256..271);
    donor.reads.set(0);
    let report = src
        .reference
        .rescue(&src, &[&donor], Cursor::new(&src.index), |_| Ok(()))?;
    assert_eq!(report.reconstructed, 15);
    assert_eq!(report.donor_bytes, donor.reads.get());
    assert_eq!(report.donor_bytes, (271 + 1 + 8) * BLOCK as u64);
    donor.bad.clear();
    // With no usable parity, all bytes can come straight from the donor.
    src.parity.clear();
    src.length = None;
    donor.reads.set(0);
    let report = src
        .reference
        .rescue(&src, &[&donor], Cursor::new(&src.index), |_| Ok(()))?;
    assert_eq!(report.reconstructed, 0);
    assert_eq!(report.donor_bytes, 18 << 20);
    assert_eq!(donor.reads.get(), report.donor_bytes);
    donor.reads.set(0);
    let tested = src
        .reference
        .verify_rescue(&src, &[&donor], Cursor::new(&src.index))?;
    assert_eq!(tested.reconstructed, 0);
    assert_eq!(tested.donor_bytes, 20 << 20);
    assert_eq!(tested.donor_bytes, donor.reads.get());
    // Only the 2 MiB beyond the bounded donor cache needs to be re-read.
    donor.reads.set(0);
    donor.change_after = Some(18 << 20);
    assert_eq!(
        src.reference
            .verify_rescue(&src, &[&donor], Cursor::new(&src.index))
            .err(),
        Some(Error::Conflict)
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn device_fault_during_index_validation_aborts_scan() -> Result<()> {
    struct Broken(Cursor<Vec<u8>>, rustix::io::Errno);
    impl Seek for Broken {
        fn seek(&mut self, from: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(from)
        }
    }
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(self.1.into())
        }
    }
    let sample = fixture(65536)?;
    for code in [
        rustix::io::Errno::IO,
        rustix::io::Errno::NODEV,
        rustix::io::Errno::NXIO,
    ] {
        let scan = sample.reference.check(
            &sample,
            Some(sample.reference.manifest.sums.as_bytes()),
            [Some(Broken(Cursor::new(sample.index.clone()), code)), None],
            |_| panic!("no completed window"),
        );
        assert_eq!(scan, Err(Error::Os(code.raw_os_error())));
    }
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn standalone_tree_and_external_index() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{fs, path::PathBuf};
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let temp = base.join(Uuid::now_v7().to_string());
    let model = temp.join("models").join("example").join("test-original");
    let proof = temp.join("evidence");
    fs::create_dir(&temp)?;
    fs::create_dir_all(&model)?;
    fs::create_dir(&proof)?;
    fs::create_dir(model.join("files"))?;
    fs::create_dir(model.join("repair"))?;
    let f = fixture(1024).map_err(|_| "fixture")?;
    let mut data = vec![0; 1024];
    f.read_exact(FILE, 0, &mut data).map_err(|_| "payload")?;
    fs::write(model.join(FILE), data)?;
    fs::write(model.join(RECOVERY), &f.parity)?;
    let key = Identity(ed25519_dalek::SigningKey::from_bytes(&[7; 32]));
    let record = f.reference.manifest.data.to_string();
    let sig = key.sign(record.as_bytes()).map_err(|_| "signature")?;
    let raw = serde_json::to_vec(&json!({"pin":f.reference.pin(),"public_key":key.public_key()}))?;
    fs::write(proof.join("identity.json"), &raw)?;
    for folder in [&proof, &model] {
        fs::write(folder.join("model.json"), &record)?;
        fs::write(folder.join("model.json.sig"), &sig)?;
        fs::write(folder.join("SHA256SUMS"), &f.reference.manifest.sums)?;
    }
    fs::write(model.join("repair/model.json.copy"), &record)?;
    fs::write(model.join("repair/model.json.sig.copy"), sig)?;
    for path in [
        proof.join("index.bin"),
        model.join("repair/index.bin"),
        model.join("repair/index.copy.bin"),
    ] {
        fs::write(path, &f.index)?;
    }
    let control = temp.join(".reliquary");
    fs::create_dir(&control)?;
    let descriptor = control.join("vault.json");
    let vault = json!({"format":1,"min_reader":1,"name":"Fixture","vault_id":f.reference.pin().vault,
        "created_at":"2026-12-27T00:00:00Z","public_key":key.public_key(),"also_trusted":[]});
    fs::write(&descriptor, serde_json::to_vec(&vault)?)?;
    let local = crate::inspect_model(&model)?;
    assert_eq!(&local.pin, f.reference.pin());
    assert!(local.integrity_matches() && !local.intact() && !local.report.identity_confirmed);
    fs::hard_link(&descriptor, temp.join("descriptor-alias"))?;
    assert!(crate::inspect_model(&model).is_err());
    fs::remove_file(temp.join("descriptor-alias"))?;
    let expected = digest(&raw);
    let scan = || crate::verify_model(&model, &proof, Some(&expected));
    let (check, external, hash) = scan()?;
    assert!(check.intact() && !external && hash == expected);
    for record_path in ["model.json", "repair/model.json.copy"] {
        fs::remove_file(model.join(record_path))?;
    }
    let (missing, _, _) = scan()?;
    assert_eq!(
        missing.replicas,
        [
            Replica::Absent,
            Replica::Valid,
            Replica::Absent,
            Replica::Valid
        ]
    );
    fs::write(model.join("model.json.sig"), "bad")?;
    let (conflict, _, _) = scan()?;
    assert_eq!(
        conflict.replicas,
        [
            Replica::Absent,
            Replica::Altered,
            Replica::Absent,
            Replica::Valid
        ]
    );
    #[cfg(unix)]
    {
        use crate::{disk::Proof, fsx::Directory};
        let evidence = Directory::absolute(&proof)?;
        let source = Directory::absolute(&model)?;
        let authority = Proof::read(&evidence)?;
        assert!(
            authority
                .preflight_restore(&evidence, &source, &conflict, &[])
                .is_err()
        );
    }
    fs::copy(proof.join("model.json.sig"), model.join("model.json.sig"))?;
    for record_path in ["model.json", "repair/model.json.copy"] {
        fs::write(model.join(record_path), &record)?;
    }
    assert!(crate::verify_model(&model, &proof, Some(&"0".repeat(64))).is_err());
    fs::hard_link(model.join(FILE), temp.join("alias"))?;
    assert!(scan().is_err());
    assert!(crate::inspect_model(&model).is_err());
    fs::remove_file(temp.join("alias"))?;
    fs::remove_file(model.join("repair/index.bin"))?;
    fs::remove_file(model.join("repair/index.copy.bin"))?;
    let (check, external, _) = scan()?;
    assert!(!check.intact() && external);
    assert!(!crate::inspect_model(&model)?.integrity_matches());
    fs::write(model.join(FILE), [0; 1024])?;
    let (check, external, _) = scan()?;
    assert!(external && !check.intact() && check.report.damaged_blocks == 1);
    fs::remove_dir_all(temp)?;
    Ok(())
}
