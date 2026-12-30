//! Inspect a captured help listing. Option spellings alone cannot establish
//! which binary produced it or whether a server honors the options.
use super::{Error, SERVER_OPTIONS};
use std::collections::BTreeSet;

const LIMIT: usize = 256 * 1024;

fn argument(slot: &str) -> bool {
    let name = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    if let Some(s) = slot.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
        return name(s);
    }
    if let Some(s) = slot.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return s.contains('|') && s.split('|').all(name);
    }
    name(slot) && !slot.bytes().any(|b| b.is_ascii_lowercase())
}

// A comma introduces another alias, even across a padded column. A single
// space introduces an argument. A tab or two spaces start the description.
fn declaration(mut line: &str, seen: &mut BTreeSet<&'static str>) -> Result<bool, Error> {
    let mut required = None;
    loop {
        let end = line.find([',', ' ', '\t']).unwrap_or(line.len());
        let (flag, rest) = line.split_at(end);
        let name = flag.strip_prefix("--").or_else(|| flag.strip_prefix('-'));
        if !name.is_some_and(|s| {
            s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }) {
            return if required.is_some() {
                Err(Error::Invalid)
            } else {
                Ok(false)
            };
        }
        if let Some(&(option, takes_argument)) = SERVER_OPTIONS.iter().find(|(s, _)| *s == flag) {
            if !seen.insert(option) {
                return Err(Error::Ambiguous);
            }
            // Two distinct required options cannot be aliases of each other.
            if required.replace(takes_argument).is_some() {
                return Err(Error::Invalid);
            }
        }
        if let Some(next) = rest.strip_prefix(',') {
            line = next.trim_start_matches([' ', '\t']);
            continue;
        }
        let Some(takes_argument) = required else {
            return Ok(true);
        };
        let tail = if takes_argument {
            let args = rest.strip_prefix(' ').ok_or(Error::Invalid)?;
            let end = args.find([' ', '\t']).unwrap_or(args.len());
            let (slot, tail) = args.split_at(end);
            if !argument(slot) {
                return Err(Error::Invalid);
            }
            tail
        } else {
            rest
        };
        if !tail.is_empty() && !tail.starts_with("  ") && !tail.starts_with('\t') {
            return Err(Error::Invalid);
        }
        return Ok(true);
    }
}

/// Return required switches absent from a complete, bounded UTF-8 capture
/// in launch order. Never retain descriptions, examples or argument values.
pub fn missing_switches(help: &[u8]) -> Result<Vec<&'static str>, Error> {
    if help.len() > LIMIT || !help.ends_with(b"\n") {
        return Err(Error::Invalid);
    }
    let mut seen = BTreeSet::new();
    let mut declarations = false;
    for line in std::str::from_utf8(help)
        .map_err(|_| Error::Invalid)?
        .lines()
    {
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Error::Invalid);
        }
        let text = line.trim_start_matches([' ', '\t']);
        // Do not count examples wrapped into the description column.
        if line.len() - text.len() <= 8 && text.starts_with('-') {
            declarations |= declaration(text, &mut seen)?;
        }
    }
    if !declarations {
        return Err(Error::Invalid);
    }
    Ok(SERVER_OPTIONS
        .into_iter()
        .filter_map(|(name, _)| (!seen.contains(name)).then_some(name))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic declarations only. No upstream version is inferred.
    const LISTING: &str = "Options:\n  -m,    --model FNAME  model\n--host <address>\n\t--cors-origins ORIGINS\tallowed origins\n--offline  local only\n--ui, --no-ui\n-fit, --fit [on|off]\n-c, --ctx-size N\n--alias, -a STRING\n--api-key-file FNAME\n";

    #[test]
    fn recognizes_declarations_and_aliases_in_launch_order() {
        for listing in [LISTING.to_owned(), LISTING.replace('\n', "\r\n")] {
            assert_eq!(missing_switches(listing.as_bytes()), Ok(vec![]));
        }
        let partial = LISTING
            .replace("--host", "--hostname")
            .replace("--offline", "--offline-cache")
            + "Example: --host HOST --offline\n--help  see --offline and --host HOST\n                                    --offline\n";
        assert_eq!(
            missing_switches(partial.as_bytes()),
            Ok(vec!["--host", "--offline"])
        );
    }

    #[test]
    fn rejects_duplicate_or_malformed_required_declarations() {
        for extra in ["--offline\n", "-x, --offline\n", "--test, --host HOST\n"] {
            assert_eq!(
                missing_switches(format!("{LISTING}{extra}").as_bytes()),
                Err(Error::Ambiguous)
            );
        }
        for data in [
            "--model\n",
            "--model  load a model\n",
            "--model filename\n",
            "--host <bad\n",
            "--host <address> another\n",
            "--fit [on|]\n",
            "--no-ui VALUE\n",
            "--offline,\n",
            "--model, --host FNAME\n",
        ] {
            assert_eq!(missing_switches(data.as_bytes()), Err(Error::Invalid));
        }
    }

    #[test]
    fn refuses_truncation_controls_and_excess() {
        for bad in [
            b"".as_slice(),
            b"\n",
            b"Options:\n",
            b"--offline",
            b"--offline\n\xff\n",
            b"--offline\n\0\n",
            b"--offline\rvalue\n",
            b"--offline\n\x1b[0m\n",
            b"--offline\n\xc2\x85\n",
        ] {
            assert_eq!(missing_switches(bad), Err(Error::Invalid));
        }
        let mut exact = LISTING.as_bytes().to_vec();
        exact.resize(LIMIT, b'\n');
        assert_eq!(missing_switches(&exact), Ok(vec![]));
        exact.push(b'\n');
        assert_eq!(missing_switches(&exact), Err(Error::Invalid));
    }
}
