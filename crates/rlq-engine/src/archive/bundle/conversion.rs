//! Two bounded scans of the signed bytes, without extraction. The first
//! supplies candidate names and lengths only. The second checks the archive.
mod abi;
mod dependencies;
mod native;
mod wheel;
use super::*;
use std::io::Seek;

#[derive(Default)]
pub(in crate::archive) struct Audit {
    bytes: u64,
    count: usize,
    wheels: Vec<String>,
    pins: dependencies::Pins,
}

fn allowed(path: &str) -> Result<(), Error> {
    for part in path.split('/') {
        let name = part.to_ascii_lowercase();
        if ["sitecustomize", "usercustomize", "__pycache__"]
            .contains(&name.split('.').next().ok_or(Error::Unsafe)?)
            || [".pth", "._pth", ".egg-link", ".pyc", ".pyo", ".data"]
                .iter()
                .any(|ext| name.ends_with(ext))
        {
            return Err(Error::Unsafe);
        }
    }
    Ok(())
}

fn wheel_path(path: &str, filename: &str) -> Result<(), Error> {
    allowed(path)?;
    let platforms = filename
        .strip_suffix(".whl")
        .and_then(|s| s.rsplit('-').next())
        .ok_or(Error::Content)?;
    if platforms.split('.').any(|tag| tag == "any") {
        let lower = path.to_ascii_lowercase();
        if lower.contains(".so.")
            || [".so", ".dylib", ".pyd", ".dll", ".exe", ".bundle"]
                .iter()
                .any(|ext| lower.ends_with(ext))
        {
            return Err(Error::Content);
        }
    }
    Ok(())
}

fn runtime(input: impl Read, interpreter: &str, remaining: u64) -> Result<Inventory, Error> {
    let mut gz = GzDecoder::new(BufReader::new(input));
    let mut inv = Inventory::default();
    for _ in 0..=4096 {
        let mut h = Header::new_ustar();
        gz.read_exact(h.as_mut_bytes())
            .map_err(|_| Error::Content)?;
        if zeros(h.as_bytes()) {
            return if inv.files.get(interpreter).is_some_and(|n| *n > 0) {
                Ok(inv)
            } else {
                Err(Error::Unsafe)
            };
        }
        check_header(&mut h)?;
        let name = h.path_bytes();
        let path = std::str::from_utf8(&name).map_err(|_| Error::Unsafe)?;
        let size = h.entry_size().map_err(|_| Error::Content)?;
        match h.entry_type() {
            EntryType::Directory if size == 0 => continue,
            EntryType::Regular if path.starts_with("python/") => (),
            _ => return Err(Error::Unsafe),
        }
        allowed(path)?;
        let kind = if path == interpreter {
            Kind::Executable
        } else {
            Kind::File
        };
        inv.insert_member(path, kind, size, Some(interpreter))?;
        if inv.total > remaining {
            return Err(Error::Limit);
        }
        if io::copy(&mut (&mut gz).take(size), &mut io::sink()).map_err(|_| Error::Content)? != size
        {
            return Err(Error::Content);
        }
        read_zero(&mut gz, ((512 - size % 512) % 512) as usize)?;
    }
    Err(Error::Limit)
}

impl Audit {
    pub(in crate::archive) fn check(
        &mut self,
        mut input: impl Read + Seek,
        asset: &Asset,
        target: &str,
        python: &str,
        wheel: Option<(&str, &str, &str)>,
    ) -> Result<(), Error> {
        let remaining = (32u64 << 30).checked_sub(self.bytes).ok_or(Error::Limit)?;
        let interpreter = if target == "x86_64-pc-windows-msvc" {
            "python/python.exe"
        } else {
            "python/bin/python3"
        };
        let inv = if let Some((distribution, version, filename)) = wheel {
            let inv = zip::wheel_entries((&mut input).take(asset.size))?;
            let prefix = format!("{distribution}-{version}.dist-info/");
            for name in ["METADATA", "WHEEL", "RECORD"] {
                if inv
                    .files
                    .get(&format!("{prefix}{name}"))
                    .is_none_or(|n| *n == 0)
                {
                    return Err(Error::Content);
                }
            }
            for path in inv.files.keys() {
                wheel_path(path, filename)?;
                if path.to_ascii_lowercase().contains(".dist-info/") && !path.starts_with(&prefix) {
                    return Err(Error::Unsafe);
                }
            }
            inv
        } else {
            runtime((&mut input).take(asset.size), interpreter, remaining)?
        };
        if inv
            .files
            .iter()
            .any(|(path, size)| *size == 0 && native::named_image(path))
        {
            return Err(Error::Content);
        }
        let abi = abi::Python::new(python, target, wheel.map(|(_, _, filename)| filename))?;
        for path in inv.files.keys() {
            abi.check(path)?;
        }
        self.count = self
            .count
            .checked_add(inv.files.len())
            .ok_or(Error::Limit)?;
        if self.count > 65536 || inv.total > remaining {
            return Err(Error::Limit);
        }
        self.bytes += inv.total;
        input.rewind().map_err(|_| Error::Content)?;
        if let Some(package) = wheel {
            wheel::audit(&inv, asset, input, package, &mut self.pins, target)?;
            self.wheels.extend(inv.files.into_keys());
        } else {
            let mut images = native::Images::new(target, Some(interpreter), false);
            inv.stream_tar_gz(asset, input, |name, chunk| images.block(name, chunk))?;
            images.finish()?;
        }
        Ok(())
    }
    pub(in crate::archive) fn dependencies(
        &self,
        python: &str,
        target: &str,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<usize, Error> {
        self.pins.converter(python, target, files)
    }
    pub(in crate::archive) fn finish(self) -> Result<(usize, u64), Error> {
        if !paths::distinct(self.wheels.iter().map(String::as_str)) {
            return Err(Error::Unsafe);
        }
        Ok((self.count, self.bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    const TAR: &[u8] = include_bytes!("../stored/conversion/tar.bin");
    const ZIP: &[u8] = include_bytes!("../stored/conversion/zip.bin");
    fn scan(a: &mut Audit, raw: &[u8], wheel: bool) -> Result<(), Error> {
        let asset = Asset {
            name: if wheel { "x.zip" } else { "x.tar.gz" }.into(),
            size: raw.len() as u64,
            digest: Some(format!("sha256:{}", records::digest(raw))),
            browser_download_url: String::new(),
        };
        a.check(
            Cursor::new(raw),
            &asset,
            "aarch64-apple-darwin",
            "3.12.1",
            wheel.then_some(("test_pkg", "1.0.0", "test_pkg-1.0.0-py3-none-any.whl")),
        )
    }
    #[test]
    fn reject_incompatible_standard_library() {
        let asset = Asset {
            name: "python.tar.gz".into(),
            size: TAR.len() as u64,
            digest: Some(format!("sha256:{}", records::digest(TAR))),
            browser_download_url: String::new(),
        };
        assert!(
            Audit::default()
                .check(
                    Cursor::new(TAR),
                    &asset,
                    "aarch64-apple-darwin",
                    "3.11.9",
                    None
                )
                .is_err()
        );
    }
    #[test]
    fn text_is_not_a_target_interpreter() {
        assert!(
            scan(
                &mut Audit::default(),
                include_bytes!("../stored/conversion/text-interpreter.bin"),
                false
            )
            .is_err()
        );
    }
    #[test]
    fn portable_wheels_cannot_ship_native_libraries() {
        for path in [
            "pkg/mod.so",
            "pkg/mod.so.1",
            "lib.DLL",
            "pkg/test.pyd",
            "lib.dylib",
            "tools/run.exe",
        ] {
            assert!(wheel_path(path, "p-1-py3-none-any.whl").is_err());
            assert!(wheel_path(path, "p-1-py3-none-win_amd64.any.whl").is_err());
            assert!(wheel_path(path, "p-1-cp312-cp312-win_amd64.whl").is_ok());
        }
    }
    #[test]
    fn archive_bounds_and_colliding_distributions() -> Result<(), Error> {
        let mut set = Audit::default();
        scan(&mut set, TAR, false)?;
        scan(&mut set, ZIP, true)?;
        assert_eq!(set.finish()?.0, 6);
        for (bytes, wheel) in [(TAR, false), (ZIP, true)] {
            let mut full = Audit {
                bytes: 32 << 30,
                ..Audit::default()
            };
            assert!(scan(&mut full, bytes, wheel).is_err());
            let mut many = Audit {
                count: 65536,
                ..Audit::default()
            };
            assert!(scan(&mut many, bytes, wheel).is_err());
            let extra = [bytes, b"hidden"].concat();
            assert!(scan(&mut Audit::default(), &extra, wheel).is_err());
            assert!(
                scan(
                    &mut Audit::default(),
                    bytes.get(..bytes.len() - 1).ok_or(Error::Content)?,
                    wheel
                )
                .is_err()
            );
        }
        let mut set = Audit::default();
        scan(&mut set, ZIP, true)?;
        assert!(scan(&mut set, ZIP, true).is_err());
        set.wheels.push("test_pkg/__init__.py".into());
        assert!(set.finish().is_err());
        Ok(())
    }
    #[test]
    fn hostile_members_and_central_directory() -> Result<(), Error> {
        for path in [
            "usercustomize.py",
            "X/sitecustomize.py",
            "CODE.PTH",
            "python/python312._PTH",
            "pkg.egg-link",
            "x.data/scripts/a",
            "foo.pyc",
        ] {
            assert!(allowed(path).is_err());
        }
        let name = b"test_pkg/__init__.py";
        let start = ZIP
            .windows(name.len())
            .position(|b| b == name)
            .ok_or(Error::Content)?;
        let last = ZIP
            .windows(name.len())
            .rposition(|b| b == name)
            .ok_or(Error::Content)?;
        assert!(start < last);
        for pos in [start, last] {
            let mut bad = ZIP.to_vec();
            bad.get_mut(pos..pos + 3)
                .ok_or(Error::Content)?
                .copy_from_slice(b"../");
            assert!(scan(&mut Audit::default(), &bad, true).is_err());
        }
        let mut bad = ZIP.to_vec();
        let data = bad.get_mut(start + name.len()).ok_or(Error::Content)?;
        *data ^= 1;
        assert!(scan(&mut Audit::default(), &bad, true).is_err());
        assert!(runtime(TAR, "python/python.exe", 1 << 30).is_err());
        assert!(
            Inventory::default()
                .add("python/python.exe", Kind::Executable, 1)
                .is_err()
        );
        Ok(())
    }
}
