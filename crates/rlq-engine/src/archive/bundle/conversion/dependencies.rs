//! Check a fixed set of local wheels. Do not resolve missing data from a registry.
use super::{Error, wheel::headers};
use pep508_rs::{
    ExtraName, MarkerEnvironment, MarkerEnvironmentBuilder, MarkerWarningKind, PackageName,
    Requirement, VersionOrUrl,
    pep440_rs::{Version, VersionSpecifiers},
};
use rlq_vault::paths;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const ENTRY: &str = "requirements-convert_hf_to_gguf.txt";
#[derive(Default)]
pub(super) struct Pins {
    entries: BTreeMap<PackageName, Distribution>,
    requirements: usize,
}
struct Distribution {
    version: Version,
    python: Option<VersionSpecifiers>,
    provides: BTreeSet<ExtraName>,
    requires: Vec<Requirement>,
}

fn environment(python: &str, target: &str) -> Result<MarkerEnvironment, Error> {
    let (os_name, platform_system, sys_platform, platform_machine) = match target {
        "aarch64-apple-darwin" => ("posix", "Darwin", "darwin", "arm64"),
        "x86_64-apple-darwin" => ("posix", "Darwin", "darwin", "x86_64"),
        "x86_64-pc-windows-msvc" => ("nt", "Windows", "win32", "AMD64"),
        "x86_64-unknown-linux-musl" => ("posix", "Linux", "linux", "x86_64"),
        "aarch64-unknown-linux-musl" => ("posix", "Linux", "linux", "aarch64"),
        _ => return Err(Error::Unsafe),
    };
    MarkerEnvironmentBuilder {
        implementation_name: "cpython",
        implementation_version: python,
        os_name,
        platform_machine,
        platform_python_implementation: "CPython",
        platform_release: "",
        platform_system,
        platform_version: "",
        python_full_version: python,
        python_version: python.rsplit_once('.').ok_or(Error::Content)?.0,
        sys_platform,
    }
    .try_into()
    .map_err(|_| Error::Content)
}

fn requirement(raw: &str) -> Result<Requirement, Error> {
    // Never expand environment variables or accept direct references. Kernel
    // versions are unknown. Bound parser recursion and marker tree growth.
    let folded = raw.to_ascii_lowercase().replace('.', "_");
    let markers = raw.split_once(';').map_or("", |(_, v)| v);
    let terms = markers
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|s| matches!(*s, "and" | "or"))
        .count();
    if raw.contains(['@', '$', '\\', '/', ':'])
        || raw.contains("===")
        || folded.contains("platform_release")
        || folded.contains("platform_version")
        || raw.matches('(').count() > 8
        || raw.matches(['<', '>', '=', '!']).count() > 20
        || terms > 6
        || (markers.contains(['<', '>', '~'])
            && [
                "sys_platform",
                "os_name",
                "platform_machine",
                "platform_system",
                "platform_python_implementation",
                "implementation_name",
                "extra",
            ]
            .iter()
            .any(|s| markers.contains(s)))
    {
        return Err(Error::Unsafe);
    }
    let mut warned = false;
    let result = Requirement::parse_reporter(raw, ".", &mut |_, _| warned = true)
        .map_err(|_| Error::Content)?;
    if warned
        || result.extras.len() > 16
        || matches!(result.version_or_url, Some(VersionOrUrl::Url(_)))
    {
        return Err(Error::Unsafe);
    }
    Ok(result)
}

impl Pins {
    pub(super) fn add(&mut self, name: &str, version: &str, meta: &str) -> Result<(), Error> {
        let info = headers(
            meta,
            &[
                "requires-python",
                "requires-dist",
                "provides-extra",
                "requires",
                "dynamic",
            ],
        )?;
        if info.contains_key("requires")
            || info.get("dynamic").is_some_and(|fields| {
                fields.iter().any(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "requires-dist" | "requires-python" | "provides-extra"
                    )
                })
            })
        {
            return Err(Error::Unsafe);
        }
        let python = match info.get("requires-python").map(Vec::as_slice) {
            None => None,
            Some([value]) if !value.contains("===") => Some(
                value
                    .parse::<VersionSpecifiers>()
                    .map_err(|_| Error::Content)?,
            ),
            _ => return Err(Error::Unsafe),
        };
        let mut provides = BTreeSet::new();
        for extra in info.get("provides-extra").into_iter().flatten() {
            if provides.len() >= 128 || !provides.insert(extra.parse().map_err(|_| Error::Content)?)
            {
                return Err(Error::Unsafe);
            }
        }
        let mut requires = vec![];
        for raw in info.get("requires-dist").into_iter().flatten() {
            if self.requirements >= 4096 || requires.len() >= 512 {
                return Err(Error::Limit);
            }
            self.requirements += 1;
            requires.push(requirement(raw)?);
        }
        let key = name.parse().map_err(|_| Error::Content)?;
        let entry = Distribution {
            version: version.parse().map_err(|_| Error::Content)?,
            python,
            provides,
            requires,
        };
        if self.entries.insert(key, entry).is_some() {
            return Err(Error::Unsafe);
        }
        Ok(())
    }

    pub(super) fn converter(
        &self,
        python: &str,
        target: &str,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<usize, Error> {
        let mut pending = vec![ENTRY];
        let mut seen = BTreeSet::new();
        let mut roots = Vec::new();
        while let Some(file) = pending.pop() {
            if seen.len() >= 32 || !seen.insert(file) {
                return Err(Error::Unsafe);
            }
            let text = std::str::from_utf8(files.get(file).ok_or(Error::Content)?)
                .map_err(|_| Error::Unsafe)?;
            for line in text.lines() {
                if line.len() > 512 || !line.is_ascii() || line.contains(['\\', '\0']) {
                    return Err(Error::Unsafe);
                }
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let line = line
                    .split_once(" #")
                    .map_or(line, |(prefix, _)| prefix.trim_end());
                if let Some(name) = line.strip_prefix("-r ./") {
                    if !name.ends_with(".txt") || !paths::component(name) || pending.len() >= 32 {
                        return Err(Error::Unsafe);
                    }
                    pending.push(name);
                } else if line == "--extra-index-url https://download.pytorch.org/whl/cpu" {
                    // An upstream acquisition hint only. Never follow a URL.
                    continue;
                } else {
                    if roots.len() >= 512 || line.starts_with('-') {
                        return Err(Error::Unsafe);
                    }
                    roots.push(requirement(line)?);
                }
            }
        }
        let active = self.check(python, target, &roots)?;
        if active == 0 {
            return Err(Error::Content);
        }
        Ok(active)
    }
    fn check(&self, python: &str, target: &str, roots: &[Requirement]) -> Result<usize, Error> {
        let env = environment(python, target)?;
        let interpreter = python.parse().map_err(|_| Error::Content)?;
        let mut queue: VecDeque<_> = self
            .entries
            .keys()
            .map(|name| (Some(name), None::<&ExtraName>))
            .collect();
        queue.push_front((None, None));
        let mut active_roots = 0;
        let mut seen = BTreeSet::new();
        let mut budget = 65536usize;
        while let Some((name, extra)) = queue.pop_front() {
            if !seen.insert((name, extra)) {
                continue;
            }
            let requires = if let Some(name) = name {
                let package = self.entries.get(name).ok_or(Error::Content)?;
                if package
                    .python
                    .as_ref()
                    .is_some_and(|spec| !spec.contains(&interpreter))
                {
                    return Err(Error::Content);
                }
                package.requires.as_slice()
            } else {
                roots
            };
            let enabled = extra.map(std::slice::from_ref).unwrap_or_default();
            for dep in requires {
                budget = budget.checked_sub(1).ok_or(Error::Limit)?;
                let (active, warnings) = dep.evaluate_markers_and_report(&env, enabled);
                // This parser also reports a lexical comparison for the
                // complement range of a string equality. Ordering string
                // markers is rejected before parsing, including mixed forms.
                if warnings
                    .iter()
                    .any(|(kind, _)| !matches!(kind, MarkerWarningKind::LexicographicComparison))
                {
                    return Err(Error::Unsafe);
                }
                if !active {
                    continue;
                }
                if name.is_none() {
                    active_roots += 1;
                }
                let child = self.entries.get(&dep.name).ok_or(Error::Content)?;
                if let Some(VersionOrUrl::VersionSpecifier(spec)) = &dep.version_or_url
                    && !spec.contains(&child.version)
                {
                    return Err(Error::Content);
                }
                for wanted in &dep.extras {
                    if !child.provides.contains(wanted) {
                        return Err(Error::Content);
                    }
                    if !seen.contains(&(Some(&dep.name), Some(wanted))) {
                        if queue.len() >= 4096 {
                            return Err(Error::Limit);
                        }
                        queue.push_back((Some(&dep.name), Some(wanted)));
                    }
                }
            }
        }
        Ok(active_roots)
    }
}
#[cfg(test)]
mod tests;
