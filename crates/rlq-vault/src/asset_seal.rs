//! Reproduce the frozen repair artifacts from signed payload bytes alone.
//! The caller binds the names, lengths and file identities through the scan.
use crate::{fsx::Failure, inspect, records::hex_digest};
use rlq_repair::{Layout, Seal};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io};

type Files = BTreeMap<String, (u64, String)>;
type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::io(io::ErrorKind::InvalidData);

pub(crate) fn prepare(files: &Files, source: bool) -> Result<(Layout, String)> {
    if files.is_empty()
        || files.len() > 4096
        || (source && (files.len() != 1 || !files.contains_key("source.tar.gz")))
    {
        return Err(BAD);
    }
    let prefix = if source { "" } else { "payload/" };
    let mut sums = String::new();
    let mut sizes = Vec::new();
    sizes.try_reserve_exact(files.len()).map_err(|_| BAD)?;
    for (path, (size, hash)) in files {
        if path.len() > 512
            || !crate::paths::valid(path)
            || *size == 0
            || hash.len() != 64
            || !hash.bytes().all(|v| matches!(v, b'0'..=b'9'|b'a'..=b'f'))
        {
            return Err(BAD);
        }
        sums.try_reserve(64 + 3 + prefix.len() + path.len())
            .map_err(|_| BAD)?;
        sums.push_str(hash);
        sums.push_str("  ");
        sums.push_str(prefix);
        sums.push_str(path);
        sums.push('\n');
        sizes.push(*size);
    }
    if !crate::paths::distinct(files.keys().map(String::as_str)) {
        return Err(BAD);
    }
    Ok((Layout::new(&sizes).map_err(|_| BAD)?, sums))
}

// Only prepared file sets can reach the encoder. The repair codec consumes
// one complete file at a time in BTreeMap order, without hashing its padding.
pub(crate) fn encode(
    files: &Files,
    mut read: impl FnMut(&str, u64, &mut [u8]) -> Result<()>,
    recovery: &mut impl io::Write,
    index: &mut impl io::Write,
    spool: &mut (impl io::Write + io::Read + io::Seek),
) -> Result<Seal> {
    use rlq_repair::Error;
    let mut entries = Vec::new();
    let mut lengths = Vec::new();
    entries.try_reserve_exact(files.len()).map_err(|_| BAD)?;
    lengths.try_reserve_exact(files.len()).map_err(|_| BAD)?;
    for entry in files {
        entries.push(entry);
        let (_, (len, _)) = entry;
        lengths.push(*len);
    }
    let mut sha = Sha256::new();
    let mut next = 0;
    let mut position = 0;
    let seal = rlq_repair::encode(
        &lengths,
        |i, offset, out| {
            let &(path, (size, hash)) = entries.get(i).ok_or(Error::Invalid)?;
            let end = offset.checked_add(out.len() as u64).ok_or(Error::Invalid)?;
            if next != i || offset != position || end > *size {
                return Err(Error::Invalid);
            }
            read(path, offset, out).map_err(|e| inspect::decoder_error(e.into()))?;
            sha.update(&*out);
            if end == *size {
                if hex_digest(sha.finalize_reset().into()) != *hash {
                    return Err(Error::Invalid);
                }
                next += 1;
                position = 0;
            } else {
                position = end;
            }
            Ok(())
        },
        recovery,
        index,
        spool,
    )
    .map_err(inspect::Error::from)?;
    if next != entries.len() {
        return Err(BAD);
    }
    Ok(seal)
}

/// Read paths are relative to payload/, or source.tar.gz at version level.
/// Buffer only recovery-block hashes, with the same limit as Unix rechecks.
pub(crate) fn regenerate(
    files: &Files,
    source: bool,
    read: impl FnMut(&str, u64, &mut [u8]) -> Result<()>,
) -> Result<(String, Seal)> {
    let (layout, sums) = prepare(files, source)?;
    let n = layout.recovery_bytes() / rlq_repair::BLOCK as u64;
    let bytes = n.checked_mul(32).filter(|v| *v <= 16 << 20).ok_or(BAD)?;
    let mut hashes = Vec::new();
    hashes
        .try_reserve_exact(usize::try_from(bytes).map_err(|_| BAD)?)
        .map_err(|_| BAD)?;
    let seal = encode(
        files,
        read,
        &mut io::sink(),
        &mut io::sink(),
        &mut io::Cursor::new(hashes),
    )?;
    Ok((sums, seal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::digest;

    #[test]
    fn payload_order_padding_and_hashes_match_the_codec() -> Result<()> {
        let first = vec![11; rlq_repair::BLOCK + 1];
        let last = [73, 44];
        let a = digest(&first);
        let b = digest(&last);
        let files = BTreeMap::from([
            ("bin/server".into(), (2, b.clone())),
            ("LICENSE".into(), (first.len() as u64, a.clone())),
        ]);
        let fill = |path: &str, offset: u64, out: &mut [u8]| {
            let data = match path {
                "LICENSE" => first.as_slice(),
                "bin/server" => last.as_slice(),
                _ => return Err(BAD),
            };
            out.copy_from_slice(
                data.get(offset as usize..)
                    .and_then(|rest| rest.get(..out.len()))
                    .ok_or(BAD)?,
            );
            Ok(())
        };
        let (sums, seal) = regenerate(&files, false, fill)?;
        assert_eq!(
            sums,
            format!("{a}  payload/LICENSE\n{b}  payload/bin/server\n")
        );
        let expected = rlq_repair::encode(
            &[first.len() as u64, 2],
            |i, off, out| {
                fill(if i == 0 { "LICENSE" } else { "bin/server" }, off, out)
                    .map_err(|_| rlq_repair::Error::Invalid)
            },
            &mut io::sink(),
            &mut io::sink(),
            &mut io::Cursor::new(Vec::new()),
        )
        .map_err(inspect::Error::from)?;
        assert_eq!(seal.index_hash, expected.index_hash);
        assert_eq!(seal.recovery_hash, expected.recovery_hash);
        for changed in files.keys() {
            assert_eq!(
                regenerate(&files, false, |path, off, out| {
                    fill(path, off, out)?;
                    if path == changed {
                        *out.last_mut().ok_or(BAD)? ^= 1;
                    }
                    Ok(())
                })
                .err(),
                Some(BAD)
            );
        }
        Ok(())
    }

    #[test]
    fn source_is_unprefixed_and_invalid_sets_fail_before_reads() -> Result<()> {
        let hash = digest(b"x");
        let files = BTreeMap::from([("source.tar.gz".into(), (1, hash.clone()))]);
        let (sums, _) = regenerate(&files, true, |path, _, out| {
            assert_eq!(path, "source.tar.gz");
            out.fill(b'x');
            Ok(())
        })?;
        assert_eq!(sums, format!("{hash}  source.tar.gz\n"));
        let interrupted = Failure::io(io::ErrorKind::Interrupted);
        assert_eq!(
            regenerate(&files, true, |_, _, _| Err(interrupted)).err(),
            Some(interrupted)
        );
        for (name, n) in [
            ("other", 1),
            ("source.tar.gz", 0),
            ("source.tar.gz", u64::MAX),
        ] {
            let invalid = BTreeMap::from([(name.into(), (n, hash.clone()))]);
            let mut read = false;
            assert!(
                regenerate(&invalid, true, |_, _, _| {
                    read = true;
                    Ok(())
                })
                .is_err()
            );
            assert!(!read);
        }
        Ok(())
    }
}
