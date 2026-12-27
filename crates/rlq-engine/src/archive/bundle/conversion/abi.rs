//! Check explicit version labels against the signed target, never host Python.
use super::Error;

pub(super) struct Python<'a> {
    version: String,
    digits: String,
    extension: String,
    windows: bool,
    wheel_abis: Option<&'a str>,
}

impl<'a> Python<'a> {
    pub(super) fn new(python: &str, target: &str, wheel: Option<&'a str>) -> Result<Self, Error> {
        let (version, _) = python.rsplit_once('.').ok_or(Error::Content)?;
        let digits = version.replace('.', "");
        let windows = target == "x86_64-pc-windows-msvc";
        let extension = match target {
            "x86_64-pc-windows-msvc" => format!("cp{digits}-win_amd64.pyd"),
            "aarch64-apple-darwin" | "x86_64-apple-darwin" => format!("cpython-{digits}-darwin.so"),
            "aarch64-unknown-linux-musl" | "x86_64-unknown-linux-musl" => {
                let arch = target.split('-').next().ok_or(Error::Content)?;
                format!("cpython-{digits}-{arch}-linux-musl.so")
            }
            _ => return Err(Error::Content),
        };
        let wheel_abis = wheel
            .map(|s| s.rsplit('-').nth(1).ok_or(Error::Content))
            .transpose()?;
        Ok(Self {
            version: version.into(),
            digits,
            extension,
            windows,
            wheel_abis,
        })
    }

    pub(super) fn check(&self, path: &str) -> Result<(), Error> {
        let lower = path.to_ascii_lowercase();
        if self.wheel_abis.is_none() {
            for prefix in ["python/lib/python", "python/lib64/python"] {
                if let Some((v, _)) = lower
                    .strip_prefix(prefix)
                    .and_then(|tail| tail.split_once('/'))
                    && v.starts_with(|c: char| c.is_ascii_digit())
                    && v != self.version
                {
                    return Err(Error::Content);
                }
            }
        }
        let name = lower.rsplit('/').next().ok_or(Error::Content)?;
        if let Some(v) = name
            .strip_prefix("python")
            .and_then(|s| s.strip_suffix(".dll"))
            && v.starts_with(|c: char| c.is_ascii_digit())
            && v != "3"
            && v != self.digits
        {
            return Err(Error::Content);
        }
        if let Some(v) = name.strip_prefix("libpython")
            && v.starts_with(|c: char| c.is_ascii_digit())
        {
            let version = v
                .split_once(".so")
                .map(|(x, _)| x)
                .or_else(|| v.strip_suffix(".dylib"));
            if version.is_some_and(|v| v != "3" && v != self.version) {
                return Err(Error::Content);
            }
        }
        if !name.ends_with(".so") && !name.ends_with(".pyd") {
            return Ok(());
        }
        let Some((module, suffix)) = name.split_once('.') else {
            return Ok(());
        };
        let exact = suffix.starts_with("cpython-")
            || suffix
                .strip_prefix("cp")
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
        if exact {
            let tag = format!("cp{}", self.digits);
            if module.is_empty()
                || suffix != self.extension
                || self
                    .wheel_abis
                    .is_some_and(|abis| !abis.split('.').any(|a| a == tag))
            {
                return Err(Error::Content);
            }
        } else if suffix.starts_with("abi") {
            if module.is_empty()
                || self.windows
                || suffix != "abi3.so"
                || self
                    .wheel_abis
                    .is_some_and(|abis| !abis.split('.').any(|a| a == "abi3"))
            {
                return Err(Error::Content);
            }
        } else if suffix.contains(".cpython-") || suffix.contains(".cp") || suffix.contains(".abi")
        {
            return Err(Error::Content);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tagged_members_follow_signed_minor_platform_and_wheel() -> Result<(), Error> {
        for (target, suffix, wrong) in [
            (
                "aarch64-apple-darwin",
                "cpython-312-darwin.so",
                "cpython-311-darwin.so",
            ),
            (
                "x86_64-apple-darwin",
                "cpython-312-darwin.so",
                "cpython-312t-darwin.so",
            ),
            (
                "x86_64-pc-windows-msvc",
                "cp312-win_amd64.pyd",
                "cp311-win_amd64.pyd",
            ),
            (
                "aarch64-unknown-linux-musl",
                "cpython-312-aarch64-linux-musl.so",
                "cpython-312-aarch64-linux-gnu.so",
            ),
            (
                "x86_64-unknown-linux-musl",
                "cpython-312-x86_64-linux-musl.so",
                "cpython-312-aarch64-linux-musl.so",
            ),
        ] {
            let module = format!("pkg/_core.{suffix}");
            let exact = Python::new("3.12.1", target, Some("mod-1-cp312-cp312-platform.whl"))?;
            exact.check(&module)?;
            assert!(exact.check(&format!("pkg/_core.{wrong}")).is_err());
            assert!(exact.check("mod.abi3.so").is_err());
            assert!(exact.check("mod.other.cpython-311-darwin.so").is_err());
            for abi in ["abi3", "none"] {
                let file = format!("mod-1-cp38-{abi}-platform.whl");
                let other = Python::new("3.12.1", target, Some(&file))?;
                assert!(other.check(&module).is_err());
                assert_eq!(
                    other.check("mod.abi3.so").is_ok(),
                    abi == "abi3" && !target.contains("windows")
                );
            }
        }
        Ok(())
    }
    #[test]
    fn runtime_paths_are_checked_without_imports() -> Result<(), Error> {
        let runtime = Python::new("3.12.1", "aarch64-apple-darwin", None)?;
        for path in [
            "python/lib/python3.12/os.py",
            "python/lib/libpython3.12.so.1.0",
            "python/python3.dll",
            "python/python312.dll",
            "python/lib/pkg.cp311.py",
        ] {
            runtime.check(path)?;
        }
        for path in [
            "python/lib/python3.11/os.py",
            "python/lib64/python3.12t/os.py",
            "python/lib/libpython3.13.so.1.0",
            "python/lib/libpython3.11.dylib",
            "python/Python311.DLL",
            "python/python312_d.dll",
        ] {
            assert!(runtime.check(path).is_err(), "{path}");
        }
        Ok(())
    }
}
