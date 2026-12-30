use super::*;

fn scan(name: &str, bytes: &[u8]) -> Result<BTreeMap<String, u64>, Error> {
    discover(
        &Asset {
            name: name.into(),
            size: bytes.len() as u64,
            digest: None,
            browser_download_url: String::new(),
        },
        bytes,
    )
}

#[test]
fn discover_member_sizes_for_both_runtime_archives() -> Result<(), Error> {
    for (archive, program, bytes) in [
        (
            "engine.tar.gz",
            "bin/llama-server",
            include_bytes!("../stored/stage/tar.bin").as_slice(),
        ),
        (
            "engine.zip",
            "bin/llama-server.exe",
            include_bytes!("../stored/stage/zip.bin").as_slice(),
        ),
    ] {
        assert_eq!(
            scan(archive, bytes)?,
            BTreeMap::from([(program.into(), 79800), ("LICENSE".into(), 12)])
        );
        assert!(scan(archive, bytes.get(..32).ok_or(Error::Content)?).is_err());
        assert!(scan("unsupported", bytes).is_err());
    }
    Ok(())
}

#[test]
fn discover_rejects_unsafe_names_and_counts_directory_headers() -> Result<(), Error> {
    for name in [
        "../server",
        "/bin",
        "a//b",
        "engine.json",
        "COM1",
        "test.cmd",
    ] {
        assert_eq!(
            Discovery::default().member(name, 1, false),
            Err(Error::Unsafe)
        );
    }
    let mut scan = Discovery::default();
    scan.member("bin/", 0, true)?;
    scan.member("bin/llama-quantize.exe", 1, false)?;
    for (path, dir) in [
        ("bin/", true),
        ("BIN", true),
        ("bin", false),
        ("bin/llama-quantize.exe", false),
        ("BIN/another", false),
        ("bin/llama-quantize.exe/sub", false),
    ] {
        assert_eq!(scan.member(path, 0, dir), Err(Error::Unsafe));
    }
    let mut scan = Discovery::default();
    scan.member("lib", 0, true)?;
    for i in 1..4096 {
        scan.member(&format!("lib/{i}"), 1, false)?;
    }
    assert_eq!(scan.member("lib/last", 1, false), Err(Error::Limit));
    Ok(())
}

#[test]
fn discover_tar_rejects_oversize_before_skipping_body() -> io::Result<()> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    for (kind, size, error) in [
        (EntryType::Regular, (4 << 30) + 1, Error::Limit),
        (EntryType::Regular, 100, Error::Content),
        (EntryType::Directory, 100, Error::Unsafe),
        (EntryType::Symlink, 0, Error::Unsafe),
    ] {
        let mut header = Header::new_ustar();
        header.set_path("test")?;
        header.set_size(size);
        header.set_mode(0o644);
        header.set_entry_type(kind);
        header.set_cksum();
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(header.as_bytes())?;
        assert_eq!(scan("test.tar.gz", &gz.finish()?), Err(error));
    }
    Ok(())
}

#[test]
fn discover_zip_expansion_limit_precedes_packed_read() {
    let mut bytes = Vec::new();
    for i in 0..5u8 {
        bytes.extend_from_slice(b"PK\x03\x04");
        for field in [20u16, 0, 8] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        for field in [0u32, 0, 1, u32::MAX] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, 0, 0, 0, b'a' + i]);
        // Omit the final compressed byte. A read before checking the
        // aggregate expanded size would instead return a truncation error.
        if i < 4 {
            bytes.push(0);
        }
    }
    assert_eq!(scan("test.zip", &bytes), Err(Error::Limit));
}
