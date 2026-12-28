#![cfg(unix)]
#![forbid(unsafe_code)]
//! Test-only loopback transport. No production feature or endpoint override.
use rlq_source::{Error, RangeSource, RemoteFile, Response, Sink, resolve, transfer};
use rlq_vault::fsx::Directory;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    ops::Range,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LEN: u64 = (1 << 30) + 96;
const CUT: u64 = 512 << 20;
const HASH: &str = "a1d8e67fce80b2c0b07449e3f3a5605ccf944a54ea0aabfddcf15eeef131d529";

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Loopback(SocketAddr);
fn request(file: &RemoteFile, range: &Range<u64>) -> rlq_source::Result<String> {
    Ok(format!(
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes={}-{}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        file.request()?,
        range.start,
        range.end - 1
    ))
}
impl RangeSource for Loopback {
    fn open(&mut self, file: &RemoteFile, range: Range<u64>) -> rlq_source::Result<Response<'_>> {
        let fail = |_: io::Error| Error::Unavailable;
        let mut stream =
            TcpStream::connect_timeout(&self.0, Duration::from_secs(10)).map_err(fail)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(fail)?;
        stream
            .write_all(request(file, &range)?.as_bytes())
            .map_err(fail)?;
        let mut reader = BufReader::new(stream);
        let mut header = String::new();
        for _ in 0..3 {
            reader
                .by_ref()
                .take(4096)
                .read_line(&mut header)
                .map_err(fail)?;
        }
        let value = header
            .strip_prefix("HTTP/1.1 206 Partial Content\r\nContent-Range: ")
            .and_then(|s| s.strip_suffix("\r\n\r\n"))
            .ok_or(Error::Invalid)?;
        Ok(Response {
            status: 206,
            restriction: false,
            encoding: None,
            range: Some(value.to_owned()),
            body: Box::new(reader),
        })
    }
}

#[test]
#[ignore = "release loopback fixture needs 4 GiB free and permission to bind localhost"]
fn interrupted_gib() -> Result<(), Box<dyn std::error::Error>> {
    let metadata = serde_json::json!({"gated":false,"private":false,"sha":"d".repeat(40),"siblings":[{"rfilename":"weights.safetensors","size":LEN,"lfs":{"sha256":HASH,"size":LEN}}]});
    let file = resolve("fixture/test", metadata.to_string().as_bytes())
        .map_err(|_| "fixture")?
        .pop()
        .ok_or("file")?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let mut source = Loopback(listener.local_addr()?);
    let path = std::env::temp_dir().join(format!(
        "rlq-test-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    let temp = Temp(path.canonicalize()?);
    let copy = file.clone();
    let server = std::thread::spawn(move || -> io::Result<u64> {
        let mut pos = 0;
        let mut interrupted = false;
        let mut sent = 0;
        while pos < LEN {
            let end = (pos + (8 << 20)).min(LEN);
            let expected = request(&copy, &(pos..end)).map_err(|_| io::ErrorKind::InvalidInput)?;
            let (mut socket, peer) = listener.accept()?;
            assert!(peer.ip().is_loopback());
            socket.set_read_timeout(Some(Duration::from_secs(10)))?;
            socket.set_write_timeout(Some(Duration::from_secs(10)))?;
            let mut received = vec![0; expected.len()];
            socket.read_exact(&mut received)?;
            assert_eq!(received, expected.as_bytes());
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\n\r\n",
                pos,
                end - 1,
                LEN
            )?;
            if pos == CUT && !interrupted {
                socket.write_all(&[b'R'; 65536])?;
                interrupted = true;
                continue;
            }
            let mut remaining = end - pos;
            if pos == 0 {
                socket.write_all(&88u64.to_le_bytes())?;
                socket.write_all(br#"{"weight": {"dtype": "U8", "shape": [1073741824], "data_offsets": [0, 1073741824]}}     "#)?;
                remaining -= 96;
            }
            io::copy(&mut io::repeat(b'R').take(remaining), &mut socket)?;
            sent += end - pos;
            pos = end;
        }
        Ok(sent)
    });
    {
        let dir = Directory::absolute(&temp.0)?;
        let mut sink = dir.part()?;
        assert_eq!(
            transfer(&file, &mut source, &mut sink, || Ok(())),
            Err(Error::Interrupted)
        );
        assert_eq!(
            sink.checkpoints()
                .map_err(|_| "sidecar")?
                .last()
                .map(|p| p.end),
            Some(CUT)
        );
    }
    let reopened = Directory::absolute(&temp.0)?;
    let mut sink = reopened.part()?;
    assert_eq!(
        transfer(&file, &mut source, &mut sink, || Ok(())),
        Ok(HASH.into())
    );
    assert_eq!(server.join().map_err(|_| "server")??, LEN);
    assert_eq!(fs::metadata(temp.0.join("data.part"))?.len(), LEN);
    assert!(rlq_model::safetensors(reopened.read("data.part")?).is_ok());
    Ok(())
}

#[test]
fn shortened_part_reuses_only_whole_verified_chunks() -> Result<(), Box<dyn std::error::Error>> {
    const BLOCK: u64 = 8 << 20;
    const SIZE: u64 = BLOCK + 37;
    struct Source(Vec<Range<u64>>);
    impl RangeSource for Source {
        fn open(&mut self, _: &RemoteFile, r: Range<u64>) -> rlq_source::Result<Response<'_>> {
            self.0.push(r.clone());
            Ok(Response {
                status: 206,
                restriction: false,
                encoding: None,
                range: Some(format!("bytes {}-{}/{SIZE}", r.start, r.end - 1)),
                body: Box::new(io::repeat(123).take(r.end - r.start)),
            })
        }
    }
    let hash = rlq_vault::records::digest(&vec![123; SIZE as usize]);
    let file = RemoteFile {
        repo: "fixture/test".into(),
        revision: "d".repeat(40),
        path: "weights.bin".into(),
        size: SIZE,
        hash: Some(rlq_source::Evidence::Sha256(hash.clone())),
    };
    let path = std::env::temp_dir().join(format!(
        "rlq-short-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    let temp = Temp(path.canonicalize()?);
    let dir = Directory::absolute(&temp.0)?;
    let mut source = Source(vec![]);
    for (size, generation, expected) in [
        (0, 2, vec![0..BLOCK, BLOCK..SIZE]),
        (SIZE - 1, 3, std::iter::once(BLOCK..SIZE).collect()),
        (SIZE, 3, vec![]),
        (BLOCK - 1, 5, vec![0..BLOCK, BLOCK..SIZE]),
    ] {
        if size > 0 {
            fs::OpenOptions::new()
                .write(true)
                .open(temp.0.join("data.part"))?
                .set_len(size)?;
        }
        source.0.clear();
        let mut sink = dir.part()?;
        assert_eq!(
            sink.present_end(),
            Ok(expected.first().map_or(SIZE, |r| r.start))
        );
        if size == SIZE - 1 {
            let before = sink.sidecar()?;
            assert_eq!(
                transfer(&file, &mut source, &mut sink, || Err(Error::Interrupted)),
                Err(Error::Interrupted)
            );
            assert_eq!(sink.sidecar()?, before);
            assert!(source.0.is_empty());
        }
        assert_eq!(
            transfer(&file, &mut source, &mut sink, || Ok(())),
            Ok(hash.clone()),
            "at {size}"
        );
        assert_eq!(source.0, expected);
        let raw: serde_json::Value = serde_json::from_slice(&sink.sidecar()?.ok_or("checkpoint")?)?;
        assert!(raw.pointer("/0/transfer").is_none());
        let meta = raw.pointer("/1/transfer").ok_or("missing transfer")?;
        assert_eq!(meta.get("generation"), Some(&serde_json::json!(generation)));
        assert_eq!(meta.get("size"), Some(&serde_json::json!(SIZE)));
        assert_eq!(
            meta.get("revision").and_then(|v| v.as_str()),
            Some(file.revision.as_str())
        );
        assert!(
            rlq_vault::records::id(meta.get("job_id").and_then(|v| v.as_str()).ok_or("job")?)
                .is_ok()
        );
        assert_eq!(
            rlq_vault::records::digest(&fs::read(temp.0.join("data.part"))?),
            hash
        );
    }
    let record = temp.0.join("data.part.json");
    let mut original: serde_json::Value = serde_json::from_slice(&fs::read(&record)?)?;
    for (key, bad) in [
        ("generation", serde_json::json!(1)),
        ("size", serde_json::json!(0)),
        ("job_id", serde_json::json!("bad")),
        ("revision", serde_json::json!("a".repeat(40))),
        ("validator", serde_json::json!("0".repeat(64))),
    ] {
        let mut changed = original.clone();
        *changed
            .pointer_mut(&format!("/1/transfer/{key}"))
            .ok_or("field")? = bad;
        fs::write(&record, serde_json::to_vec(&changed)?)?;
        source.0.clear();
        assert_eq!(
            transfer(&file, &mut source, &mut dir.part()?, || Ok(())),
            Err(Error::Replan)
        );
        assert!(source.0.is_empty());
    }
    original
        .get_mut(1)
        .and_then(|v| v.as_object_mut())
        .ok_or("last")?
        .remove("transfer");
    fs::write(&record, serde_json::to_vec(&original)?)?;
    assert_eq!(
        transfer(&file, &mut source, &mut dir.part()?, || Ok(())),
        Ok(hash.clone())
    );
    assert!(source.0.is_empty());
    // Even when all the claimed bytes are missing, a stale identity must stop the transfer.
    fs::OpenOptions::new()
        .write(true)
        .open(temp.0.join("data.part"))?
        .set_len(0)?;
    let mut changed = file;
    changed.revision = "b".repeat(40);
    source.0.clear();
    assert_eq!(
        transfer(&changed, &mut source, &mut dir.part()?, || Ok(())),
        Err(Error::Replan)
    );
    assert!(source.0.is_empty());
    Ok(())
}
