#![forbid(unsafe_code)]
use rlq_source::*;
use rlq_vault::records::digest;
use std::{io::Cursor, ops::Range};
#[test]
fn f03_f16_public_fixture() -> Result<()> {
    let line = include_str!("../../../tests/contracts/hub-2026-12-24.jsonl")
        .lines()
        .next()
        .ok_or(Error::Invalid)?;
    let files = resolve("sentence-transformers/all-MiniLM-L6-v2", line.as_bytes())?;
    let config = files.first().ok_or(Error::Invalid)?;
    assert_eq!(
        config.request()?,
        "/sentence-transformers/all-MiniLM-L6-v2/resolve/1110a243fdf4706b3f48f1d95db1a4f5529b4d41/config.json"
    );
    assert!(matches!(config.hash, Some(Evidence::Git1(_))));
    assert!(matches!(
        files.last().and_then(|f| f.hash.as_ref()),
        Some(Evidence::Sha256(_))
    ));
    assert!(resolve("bad/../x", line.as_bytes()).is_err());
    assert_eq!(
        resolve("pub/repo", br#"{"gated":"auto"}"#),
        Err(Error::Restricted)
    );
    Ok(())
}
struct Fake<'a> {
    data: &'a [u8],
    cut: usize,
    starts: Vec<u64>,
}
impl RangeSource for Fake<'_> {
    fn open(&mut self, file: &RemoteFile, r: Range<u64>) -> Result<Response<'_>> {
        self.starts.push(r.start);
        let start = r.start as usize;
        let end = (r.end as usize).min(self.cut);
        Ok(Response {
            status: 206,
            restriction: false,
            encoding: None,
            range: Some(format!("bytes {}-{}/{}", r.start, r.end - 1, file.size)),
            body: Box::new(Cursor::new(
                self.data.get(start..end).ok_or(Error::Invalid)?,
            )),
        })
    }
}
#[derive(Default)]
struct Memory(Vec<u8>, Vec<Checkpoint>);
impl Sink for Memory {
    fn checkpoints(&self) -> Result<Vec<Checkpoint>> {
        Ok(self.1.clone())
    }
    fn read(&self, start: u64, buf: &mut [u8]) -> Result<()> {
        let i = start as usize;
        buf.copy_from_slice(self.0.get(i..i + buf.len()).ok_or(Error::Invalid)?);
        Ok(())
    }
    fn commit(&mut self, part: Checkpoint, data: &[u8]) -> Result<()> {
        if self.0.len() != part.start as usize {
            return Err(Error::Invalid);
        }
        self.0.extend(data);
        self.1.push(part);
        Ok(())
    }
}
#[test]
fn f02_twenty_interruptions() -> Result<()> {
    let chunk = 8 * 1024 * 1024;
    let data = vec![0x55; chunk + 17];
    let file = RemoteFile {
        repo: "a/b".into(),
        revision: "f".repeat(40),
        path: "weights".into(),
        size: data.len() as u64,
        hash: Some(Evidence::Sha256(digest(&data))),
    };
    for cut in [
        0,
        1,
        2,
        3,
        512,
        1024,
        65535,
        65536,
        65537,
        chunk / 2,
        chunk - 2,
        chunk - 1,
        chunk,
        chunk + 1,
        chunk + 2,
        chunk + 3,
        chunk + 5,
        chunk + 8,
        chunk + 16,
        chunk + 17,
    ] {
        let mut server = Fake {
            data: &data,
            cut,
            starts: vec![],
        };
        let mut sink = Memory::default();
        let first = transfer(&file, &mut server, &mut sink, || Ok(()));
        if cut < data.len() {
            assert_eq!(first, Err(Error::Interrupted));
        }
        server.cut = data.len();
        server.starts.clear();
        assert_eq!(
            transfer(&file, &mut server, &mut sink, || Ok(()))?,
            digest(&data)
        );
        if cut < data.len() {
            assert_eq!(
                server.starts.first().copied(),
                Some(if cut >= chunk { chunk as u64 } else { 0 })
            );
        }
        assert_eq!(sink.0, data);
    }
    Ok(())
}

#[test]
fn f04_r07_gate_and_range() {
    for (code, restricted, expected) in [
        (200, false, Error::Restart),
        (200, true, Error::Restricted),
        (403, false, Error::Restricted),
        (407, false, Error::Restricted),
        (206, true, Error::Restricted),
        (416, false, Error::Replan),
        (429, false, Error::Throttled),
        (451, false, Error::Restricted),
        (500, true, Error::Restricted),
        (206, false, Error::Invalid),
    ] {
        let r = Response {
            status: code,
            restriction: restricted,
            encoding: None,
            range: Some("bytes 1-3/4".into()),
            body: Box::new(std::io::empty()),
        };
        assert_eq!(validate(&r, 0..4, 4), Err(expected));
    }
}

#[cfg(unix)]
#[test]
fn f02_r01_disk_rehash() -> Result<()> {
    use rlq_vault::fsx::Directory;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, FileExt},
    };
    let path = std::env::temp_dir().join(format!(
        "rlq-transfer-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Storage)?
            .as_nanos()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|_| Error::Storage)?;
    let dir = Directory::trusted(fs::File::open(&path).map_err(|_| Error::Storage)?)
        .map_err(|_| Error::Storage)?;
    let data = vec![0x33; 8388609];
    let file = RemoteFile {
        repo: "a/b".into(),
        revision: "a".repeat(40),
        path: "x".into(),
        size: data.len() as u64,
        hash: Some(Evidence::Sha256(digest(&data))),
    };
    let mut fake = Fake {
        data: &data,
        cut: 8388608,
        starts: vec![],
    };
    let part = || dir.part().map_err(|_| Error::Storage);
    assert_eq!(
        transfer(&file, &mut fake, &mut part()?, || Ok(())),
        Err(Error::Interrupted)
    );
    fake.cut = data.len();
    fake.starts.clear();
    assert_eq!(
        transfer(&file, &mut fake, &mut part()?, || Ok(()))?,
        digest(&data)
    );
    assert_eq!(fake.starts, vec![8388608]);
    fs::OpenOptions::new()
        .write(true)
        .open(path.join("data.part"))
        .and_then(|f| f.write_all_at(b"x", 10))
        .map_err(|_| Error::Storage)?;
    fake.starts.clear();
    assert_eq!(
        transfer(&file, &mut fake, &mut part()?, || Ok(())),
        Err(Error::Restart)
    );
    assert!(fake.starts.is_empty());
    fs::remove_dir_all(path).map_err(|_| Error::Storage)?;
    Ok(())
}

#[cfg(all(unix, feature = "https"))]
#[test]
fn f02_isolated_restart_once_and_reuse() -> Result<()> {
    use rlq_vault::fsx::Directory;
    use std::{fs, os::unix::fs::DirBuilderExt};
    struct Server {
        calls: Vec<String>,
        bad: usize,
        denied: bool,
    }
    impl RangeSource for Server {
        fn open(&mut self, f: &RemoteFile, r: Range<u64>) -> Result<Response<'_>> {
            self.calls.push(f.path.clone());
            if self.denied {
                return Err(Error::Restricted);
            }
            let mut bytes = b"good".to_vec();
            if f.path == "weights" && self.bad > 0 {
                self.bad -= 1;
                bytes = b"oops".to_vec();
            }
            assert_eq!(r, 0..4);
            Ok(Response {
                status: 206,
                restriction: false,
                encoding: None,
                range: Some("bytes 0-3/4".into()),
                body: Box::new(Cursor::new(bytes)),
            })
        }
    }
    let path = std::env::temp_dir().join(format!(
        "rlq-retry-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Storage)?
            .as_nanos()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .map_err(|_| Error::Storage)?;
    let root = Directory::trusted(fs::File::open(&path).map_err(|_| Error::Storage)?)
        .map_err(|_| Error::Storage)?;
    let snap = hub::Snapshot {
        licence: None,
        files: ["config", "weights"]
            .into_iter()
            .map(|name| RemoteFile {
                repo: "a/b".into(),
                revision: "c".repeat(40),
                path: name.into(),
                size: 4,
                hash: Some(Evidence::Sha256(digest(b"good"))),
            })
            .collect(),
    };
    for (bad, denied) in [(1, false), (2, false), (0, true)] {
        let dir = root
            .mkdir(&format!("job-{bad}"))
            .map_err(|_| Error::Storage)?;
        let mut server = Server {
            calls: vec![],
            bad,
            denied,
        };
        let outcome = snap.stage(&dir, &mut server, || Ok(()));
        if denied {
            assert!(matches!(outcome, Err(Error::Restricted)));
            assert_eq!(server.calls, ["config"]);
            continue;
        }
        assert_eq!(server.calls, ["config", "weights", "weights"]);
        if bad == 2 {
            assert!(matches!(outcome, Err(Error::Mismatch)));
            continue;
        }
        let staged = outcome?;
        assert_eq!(staged.reused, 0);
        let name = staged.mapping.get("weights").ok_or(Error::Invalid)?;
        assert!(name.contains("-retry"));
        server.calls.clear();
        assert_eq!(snap.stage(&dir, &mut server, || Ok(()))?.reused, 8);
        assert!(server.calls.is_empty());
    }
    fs::remove_dir_all(path).map_err(|_| Error::Storage)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn c05_recheck_finished_part() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use rlq_vault::fsx::Directory;
    use std::{
        fs::{self, File},
        os::unix::fs::DirBuilderExt,
        process::Command,
    };
    struct StopAfterSync(Fake<'static>);
    impl RangeSource for StopAfterSync {
        fn open(&mut self, file: &RemoteFile, r: Range<u64>) -> Result<Response<'_>> {
            self.0.open(file, r)
        }
        fn committed(&mut self) {
            std::process::exit(79);
        }
    }
    let bytes = b"fully received";
    let file = RemoteFile {
        repo: "a/b".into(),
        revision: "1".repeat(40),
        path: "payload".into(),
        size: bytes.len() as u64,
        hash: Some(Evidence::Sha256(digest(bytes))),
    };
    if let Some(path) = std::env::var_os("RLQ_TEST_FINAL_CHUNK") {
        let dir = Directory::trusted(File::open(path)?)?;
        let mut source = StopAfterSync(Fake {
            data: bytes,
            cut: bytes.len(),
            starts: vec![],
        });
        let _ = transfer(&file, &mut source, &mut dir.part()?, || Ok(()));
        panic!("missed final sync")
    }
    let tmp = std::env::temp_dir().join(format!("final-chunk-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&tmp)?;
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "c05_recheck_finished_part"])
        .env("RLQ_TEST_FINAL_CHUNK", &tmp)
        .status()?;
    assert_eq!(status.code(), Some(79));
    let dir = Directory::trusted(File::open(&tmp)?)?;
    let mut offline = Fake {
        data: &[],
        cut: 0,
        starts: vec![],
    };
    for _ in 0..2 {
        assert_eq!(
            transfer(&file, &mut offline, &mut dir.part()?, || Ok(())),
            Ok(digest(bytes))
        );
    }
    fs::write(tmp.join("data.part"), b"fully tampered")?;
    assert_eq!(
        transfer(&file, &mut offline, &mut dir.part()?, || Ok(())),
        Err(Error::Restart)
    );
    assert!(offline.starts.is_empty());
    fs::remove_dir_all(tmp)?;
    Ok(())
}

#[test]
fn existing_payload_requires_exact_length_and_publisher_digest() -> Result<()> {
    for evidence in [
        Evidence::Git1("f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f".into()),
        Evidence::Git256("c1cf6e465077930e88dc5136641d402f72a229ddd996f627d60e9639eaba35a6".into()),
        Evidence::Sha256(digest(b"abc")),
    ] {
        let file = RemoteFile {
            repo: "maker/test".into(),
            revision: "1".repeat(40),
            path: "README.md".into(),
            size: 3,
            hash: Some(evidence),
        };
        assert_eq!(
            file.verify_existing(&b"abc"[..], || Ok(()))?,
            digest(b"abc")
        );
        for bad in ["ab", "abcd", "abd"] {
            assert!(file.verify_existing(bad.as_bytes(), || Ok(())).is_err());
        }
        assert_eq!(
            file.verify_existing(&b"abc"[..], || Err(Error::Cancelled)),
            Err(Error::Cancelled)
        );
    }
    Ok(())
}

#[test]
fn final_read_must_not_outlive_transfer_authority() {
    use std::{cell::Cell, io::Read};
    struct End<'a>(&'a Cell<bool>);
    impl Read for End<'_> {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            self.0.set(true);
            Ok(0)
        }
    }
    impl RangeSource for End<'_> {
        fn open(&mut self, _: &RemoteFile, _: Range<u64>) -> Result<Response<'_>> {
            Ok(Response {
                status: 206,
                restriction: false,
                encoding: None,
                range: Some("bytes 0-3/4".into()),
                body: Box::new(Cursor::new(b"good").chain(End(self.0))),
            })
        }
    }
    let file = RemoteFile {
        repo: "a/b".into(),
        revision: "a".repeat(40),
        path: "weights".into(),
        size: 4,
        hash: Some(Evidence::Sha256(digest(b"good"))),
    };
    let revoked = Cell::new(false);
    let mut sink = Memory::default();
    let outcome = transfer(&file, &mut End(&revoked), &mut sink, || {
        if revoked.get() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    });
    assert_eq!(outcome, Err(Error::Cancelled));
    assert!(revoked.get() && sink.0.is_empty() && sink.1.is_empty());
}
