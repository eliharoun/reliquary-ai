use super::*;
use flate2::{Compression, write::GzEncoder};
use std::io::{self, Write};
use tar::{EntryType, Header};

fn pack(raw: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(raw)?;
    encoder.finish()
}
fn member(name: &str, ty: EntryType, mode: u32, size: u64, payload: &[u8]) -> io::Result<Vec<u8>> {
    let mut h = Header::new_ustar();
    h.set_path(name)?;
    h.set_mode(mode);
    h.set_entry_type(ty);
    h.set_size(size);
    h.set_cksum();
    let mut out = h.as_bytes().to_vec();
    out.extend(payload);
    out.resize(out.len().next_multiple_of(512), 0);
    Ok(out)
}
fn checked(data: &[u8], publisher: Option<String>) -> Result<Report, Error> {
    let mut inv = Inventory::default();
    inv.add_hashed(
        "bin/llama-server",
        Kind::Executable,
        3,
        &records::digest(b"abc"),
    )?;
    let asset = crate::release::Asset {
        name: "fixture.tar.gz".into(),
        size: data.len() as u64,
        digest: publisher,
        browser_download_url: String::new(),
    };
    inv.audit_tar_gz(&asset, data)
}
#[test]
fn verify_stream_and_exact_inventory() -> io::Result<()> {
    let dir = member("bin", EntryType::Directory, 0o755, 0, b"")?;
    let file = member("bin/llama-server", EntryType::Regular, 0o755, 3, b"abc")?;
    let end = vec![0; 1024];
    let raw = [dir.clone(), file.clone(), end.clone()].concat();
    let bytes = pack(&raw)?;
    let digest = records::digest(&bytes);
    let result =
        checked(&bytes, Some(format!("sha256:{digest}"))).map_err(|_| io::Error::other("audit"))?;
    assert!(result.publisher_checked);
    assert_eq!(result.sha256, digest);
    assert_eq!(
        result.files.get("bin/llama-server"),
        Some(&records::digest(b"abc"))
    );
    assert!(checked(&bytes, None).is_ok_and(|r| !r.publisher_checked));
    assert!(checked(&bytes, Some(format!("sha256:{}", "0".repeat(64)))).is_err());
    for bad in [
        [file.clone(), file.clone(), end.clone()].concat(),
        [dir.clone(), dir, end.clone()].concat(),
        [file.clone(), vec![0; 512]].concat(),
        [raw.clone(), file.clone()].concat(),
        [file, vec![0; 131072]].concat(),
        end.clone(),
    ] {
        assert!(checked(&pack(&bad)?, None).is_err());
    }
    for i in [0, 148, 512 + 148, 1024 + 3] {
        let mut bad = raw.clone();
        *bad.get_mut(i).ok_or(io::ErrorKind::InvalidData)? ^= 1;
        assert!(checked(&pack(&bad)?, None).is_err());
    }
    let mut bad_crc = bytes.clone();
    *bad_crc
        .iter_mut()
        .rev()
        .nth(7)
        .ok_or(io::ErrorKind::InvalidData)? ^= 1;
    assert!(checked(&bad_crc, None).is_err());
    let mut truncated = bytes.clone();
    truncated.pop();
    assert!(checked(&truncated, None).is_err());
    assert!(checked(&[bytes.clone(), bytes].concat(), None).is_err());
    for (ty, mode, n, data) in [
        (EntryType::Symlink, 0o755, 3, b"abc"),
        (EntryType::Link, 0o755, 3, b"abc"),
        (EntryType::Char, 0o755, 3, b"abc"),
        (EntryType::XHeader, 0o755, 3, b"abc"),
        (EntryType::Regular, 0o4755, 3, b"abc"),
        (EntryType::Regular, 0o644, 3, b"abc"),
        (EntryType::Regular, 0o755, 3, b"abd"),
        (EntryType::Regular, 0o755, (4 << 30) + 1, b"abc"),
    ] {
        let raw = [member("bin/llama-server", ty, mode, n, data)?, end.clone()].concat();
        assert!(checked(&pack(&raw)?, None).is_err());
    }
    Ok(())
}

// Python zipfile, Unix attributes, directory, deflated program and stored licence.
#[test]
fn windows_zip_inventory() -> Result<(), Error> {
    const ZIP: &[u8] = &[
        80, 75, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 33, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0,
        0, 98, 105, 110, 47, 80, 75, 3, 4, 20, 0, 0, 0, 8, 0, 0, 0, 33, 0, 194, 65, 36, 53, 5, 0,
        0, 0, 3, 0, 0, 0, 20, 0, 0, 0, 98, 105, 110, 47, 108, 108, 97, 109, 97, 45, 115, 101, 114,
        118, 101, 114, 46, 101, 120, 101, 75, 76, 74, 6, 0, 80, 75, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0,
        33, 0, 45, 217, 54, 215, 2, 0, 0, 0, 2, 0, 0, 0, 7, 0, 0, 0, 76, 73, 67, 69, 78, 83, 69,
        79, 75, 80, 75, 1, 2, 20, 3, 20, 0, 0, 0, 0, 0, 0, 0, 33, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 237, 65, 0, 0, 0, 0, 98, 105, 110, 47, 80, 75,
        1, 2, 20, 3, 20, 0, 0, 0, 8, 0, 0, 0, 33, 0, 194, 65, 36, 53, 5, 0, 0, 0, 3, 0, 0, 0, 20,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 237, 129, 34, 0, 0, 0, 98, 105, 110, 47, 108, 108, 97,
        109, 97, 45, 115, 101, 114, 118, 101, 114, 46, 101, 120, 101, 80, 75, 1, 2, 20, 3, 20, 0,
        0, 0, 0, 0, 0, 0, 33, 0, 45, 217, 54, 215, 2, 0, 0, 0, 2, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 164, 129, 89, 0, 0, 0, 76, 73, 67, 69, 78, 83, 69, 80, 75, 5, 6, 0, 0, 0, 0, 3,
        0, 3, 0, 169, 0, 0, 0, 128, 0, 0, 0, 0, 0,
    ];
    let mut inv = Inventory::default();
    inv.add_hashed(
        "bin/llama-server.exe",
        Kind::Executable,
        3,
        &records::digest(b"abc"),
    )?;
    inv.add("LICENSE", Kind::File, 2)?;
    let mut asset = crate::release::Asset {
        name: "fixture.zip".into(),
        size: ZIP.len() as u64,
        digest: Some(format!("sha256:{}", records::digest(ZIP))),
        browser_download_url: String::new(),
    };
    let report = inv.audit_zip(&asset, ZIP)?;
    assert!(report.publisher_checked);
    assert_eq!(report.files.len(), 2);
    assert_eq!(report.files.get("LICENSE"), Some(&records::digest(b"OK")));
    asset.digest = None;
    // Encrypted flag, CRC, length, filename, deflate payload, central
    // directory role, offset, spelling and footer fields.
    for i in [40, 48, 56, 64, 85, 217, 220, 224, 307, 313] {
        let mut bad = ZIP.to_vec();
        *bad.get_mut(i).ok_or(Error::Content)? ^= if i == 217 { 4 } else { 1 };
        assert!(inv.audit_zip(&asset, bad.as_slice()).is_err(), "offset {i}");
    }
    for (local, central) in [(48, 194), (52, 198), (56, 202)] {
        let mut bad = ZIP.to_vec();
        for index in [local, central] {
            *bad.get_mut(index).ok_or(Error::Content)? ^= 1;
        }
        assert!(inv.audit_zip(&asset, bad.as_slice()).is_err());
    }
    let mut link = ZIP.to_vec();
    *link.get_mut(219).ok_or(Error::Content)? = 0xa1;
    assert!(inv.audit_zip(&asset, link.as_slice()).is_err());
    asset.size += 1;
    assert!(inv.audit_zip(&asset, ZIP).is_err());
    assert!(
        inv.audit_zip(&asset, [ZIP, &[0]].concat().as_slice())
            .is_err()
    );
    Ok(())
}
