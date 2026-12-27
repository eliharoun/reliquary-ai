//! Strict read-only subset of the PyPA wheel and installed-record formats.
//! No dependency resolution, imports, environment evaluation or extraction.
use super::*;
use base64::prelude::*;

fn validate_record(
    raw: &str,
    record: &str,
    files: &BTreeMap<String, String>,
    sizes: &BTreeMap<String, u64>,
) -> Result<(), Error> {
    let mut found = BTreeSet::new();
    for row in raw.lines() {
        // Only simple unquoted paths are supported. Do not reinterpret CSV.
        if row.len() > 640 || row.contains(['"', '\r']) {
            return Err(Error::Unsafe);
        }
        let mut fields = row.split(',');
        let path = fields.next().ok_or(Error::Content)?;
        let hash = fields.next().ok_or(Error::Content)?;
        let size = fields.next().ok_or(Error::Content)?;
        if fields.next().is_some() || !found.insert(path) || !files.contains_key(path) {
            return Err(Error::Content);
        }
        if path == record {
            if !hash.is_empty() || !size.is_empty() {
                return Err(Error::Content);
            }
            continue;
        }
        let decoded = BASE64_URL_SAFE_NO_PAD
            .decode(hash.strip_prefix("sha256=").ok_or(Error::Content)?)
            .map_err(|_| Error::Content)?;
        let digest = records::hex_digest(decoded.try_into().map_err(|_| Error::Content)?);
        if files.get(path) != Some(&digest)
            || sizes.get(path).ok_or(Error::Content)?.to_string() != size
        {
            return Err(Error::Content);
        }
    }
    if found.len() != files.len() || !found.contains(record) {
        return Err(Error::Content);
    }
    Ok(())
}

pub(super) fn headers<'a>(
    raw: &'a str,
    names: &[&str],
) -> Result<BTreeMap<String, Vec<&'a str>>, Error> {
    let mut result = BTreeMap::<String, Vec<&str>>::new();
    let mut selected = false;
    for (i, line) in raw.lines().enumerate() {
        if line.is_empty() {
            break;
        }
        if i >= 8192 || line.len() > 65536 || line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Error::Unsafe);
        }
        if line.starts_with([' ', '\t']) {
            if selected || i == 0 {
                return Err(Error::Content);
            }
            continue;
        }
        let (field, value) = line.split_once(':').ok_or(Error::Content)?;
        if field.is_empty()
            || !field
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(Error::Content);
        }
        let field = field.to_ascii_lowercase();
        selected = names.contains(&field.as_str());
        if selected {
            let value = value.trim_matches([' ', '\t']);
            if value.len() > 512 || value.is_empty() || !value.is_ascii() {
                return Err(Error::Content);
            }
            result.entry(field).or_default().push(value);
        }
    }
    Ok(result)
}

fn one<'a>(map: &BTreeMap<String, Vec<&'a str>>, name: &str) -> Result<&'a str, Error> {
    match map.get(name).map(Vec::as_slice) {
        Some([s]) => Ok(s),
        _ => Err(Error::Content),
    }
}

fn identity(
    meta: &str,
    wheel: &str,
    (name, version, filename): (&str, &str, &str),
) -> Result<(), Error> {
    let meta = headers(meta, &["metadata-version", "name", "version"])?;
    let mv = one(&meta, "metadata-version")?;
    if !matches!(
        mv,
        "1.0" | "1.1" | "1.2" | "2.0" | "2.1" | "2.2" | "2.3" | "2.4" | "2.5"
    ) {
        return Err(Error::Unsafe);
    }
    let original = one(&meta, "name")?;
    if !original.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !original.ends_with(|c: char| c.is_ascii_alphanumeric())
        || original
            .split(['-', '_', '.'])
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_")
            .to_ascii_lowercase()
            != name
        || one(&meta, "version")? != version
    {
        return Err(Error::Content);
    }
    let wheel = headers(wheel, &["wheel-version", "root-is-purelib", "tag", "build"])?;
    if one(&wheel, "wheel-version")? != "1.0"
        || !matches!(one(&wheel, "root-is-purelib")?, "true" | "false")
        || wheel.contains_key("build")
    {
        return Err(Error::Unsafe);
    }
    let tags = filename
        .strip_prefix(&format!("{name}-{version}-"))
        .and_then(|v| v.strip_suffix(".whl"))
        .ok_or(Error::Content)?;
    let parts = tags.split('-').collect::<Vec<_>>();
    let [python, abi, platform] = parts.as_slice() else {
        return Err(Error::Content);
    };
    let mut expected = BTreeSet::new();
    for py in python.split('.') {
        for abi in abi.split('.') {
            for os in platform.split('.') {
                if expected.len() >= 256 || !expected.insert(format!("{py}-{abi}-{os}")) {
                    return Err(Error::Unsafe);
                }
            }
        }
    }
    for tag in wheel.get("tag").ok_or(Error::Content)? {
        if !expected.remove(*tag) {
            return Err(Error::Content);
        }
    }
    if !expected.is_empty() {
        return Err(Error::Content);
    }
    Ok(())
}

pub(super) fn audit(
    inv: &Inventory,
    asset: &Asset,
    input: impl Read,
    package: (&str, &str, &str),
    pins: &mut super::dependencies::Pins,
    target: &str,
) -> Result<(), Error> {
    let prefix = format!("{}-{}.dist-info/", package.0, package.1);
    let meta = format!("{prefix}METADATA");
    let wheel = format!("{prefix}WHEEL");
    let record = format!("{prefix}RECORD");
    let mut content = BTreeMap::from([
        (meta.as_str(), Vec::new()),
        (wheel.as_str(), Vec::new()),
        (record.as_str(), Vec::new()),
    ]);
    let portable = package
        .2
        .strip_suffix(".whl")
        .and_then(|s| s.rsplit('-').next())
        .ok_or(Error::Content)?
        .split('.')
        .any(|p| p == "any");
    let mut images = native::Images::new(target, None, portable);
    let report = inv.stream_zip(asset, input, |name, data| {
        images.block(name, data)?;
        if let Some(dest) = content.get_mut(name) {
            if dest.len().saturating_add(data.len()) > 4 << 20 {
                return Err(Error::Limit);
            }
            dest.extend_from_slice(data);
        }
        Ok(())
    })?;
    images.finish()?;
    let text = |name: &str| {
        std::str::from_utf8(content.get(name).ok_or(Error::Content)?).map_err(|_| Error::Content)
    };
    identity(text(&meta)?, text(&wheel)?, package)?;
    validate_record(text(&record)?, &record, &report.files, &inv.files)?;
    pins.add(package.0, package.1, text(&meta)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_records_only() -> Result<(), Error> {
        let hash = records::digest(b"abc");
        let files = BTreeMap::from([
            ("pkg/file".into(), hash),
            ("RECORD".into(), records::digest(b"")),
        ]);
        let sizes = BTreeMap::from([("pkg/file".into(), 3), ("RECORD".into(), 40)]);
        let raw = "pkg/file,sha256=ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0,3\nRECORD,,\n";
        let check = |s: &str| validate_record(s, "RECORD", &files, &sizes);
        check(raw)?;
        check(&raw.replace('\n', "\r\n"))?;
        for bad in [
            raw.replace("ung", "xxx"),
            raw.replace(",3", ",4"),
            raw.replace(",3", ",03"),
            raw.replace("RECORD,,", "RECORD,,0"),
            raw.repeat(2),
            raw.replace("pkg/file", "../file"),
            raw.replace("RECORD,,\n", ""),
            raw.replace("sha256", "md5"),
            "RECORD,,\n".into(),
        ] {
            assert!(check(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn reject_ambiguous_identity_and_tags() -> Result<(), Error> {
        let meta = "Metadata-Version: 2.1\nName: Test-Pkg\nVersion: 1.0\n\nName: description";
        let wheel = "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n";
        let verify =
            |m: &str, w: &str| identity(m, w, ("test_pkg", "1.0", "test_pkg-1.0-py3-none-any.whl"));
        verify(meta, wheel)?;
        for bad in [
            meta.replace("Test-Pkg", "wrong"),
            meta.replace("1.0", "2.0"),
            format!("NAME: evil\n{meta}"),
            format!("Version: 1.0\n{meta}"),
            meta.replace("Test-Pkg", "Test-Pkg\n evil"),
            meta.replace("Name: Test", "Name: \0Test"),
        ] {
            assert!(verify(&bad, wheel).is_err());
        }
        for bad in [
            wheel.replace("py3", "cp37"),
            wheel.replace("1.0", "2.0"),
            wheel.replace("true", "unknown"),
            format!("{wheel}Tag: py3-none-any\n"),
        ] {
            assert!(verify(meta, &bad).is_err());
        }
        Ok(())
    }
}
