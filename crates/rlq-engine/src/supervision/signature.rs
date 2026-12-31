//! Verify the image's own requirement and a separately pinned Developer ID
//! Application team. Neither check grants permission to execute.
use super::*;
use rlq_vault::fsx::{SessionTree, Stamp};
use std::collections::BTreeMap;
use std::path::Path;

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

// Fixed syntax from Apple's TN3127. Never accept a requirement expression
// from the inventory, a vault, a model, or a caller.
fn developer_requirement(team: &str) -> io::Result<String> {
    if !owner_release::valid_team(team) {
        return Err(DENY.into());
    }
    Ok(format!(
        concat!(
            "anchor apple generic and ",
            "certificate 1[field.1.2.840.113635.100.6.2.6] exists and ",
            "certificate leaf[field.1.2.840.113635.100.6.1.13] exists and ",
            "certificate leaf[subject.OU] = \"{}\""
        ),
        team
    ))
}

#[test]
fn team_is_data_only() -> io::Result<()> {
    for team in [
        "",
        "ABCDEFGHI",
        "ABCDEFGHIJK",
        "abcdefghij",
        "ABCDEF12-3",
        "ABCDEF123\n",
        "ABCDEF12\"3",
        "ABCDEFGHé",
    ] {
        assert!(developer_requirement(team).is_err());
    }
    let requirement = developer_requirement("A1B2C3D4E5")?;
    assert!(requirement.ends_with("certificate leaf[subject.OU] = \"A1B2C3D4E5\""));
    Ok(())
}

fn check_file(
    path: &Path,
    check: &impl Fn() -> io::Result<()>,
    deadline: Instant,
    requirement: &str,
) -> io::Result<()> {
    let parent = Directory::absolute(path.parent().ok_or(DENY)?).map_err(|_| DENY)?;
    let leaf = path.file_name().and_then(|s| s.to_str()).ok_or(DENY)?;
    let file = parent.read(leaf).map_err(|_| DENY)?;
    let stamp = Stamp::read(&file).map_err(|_| DENY)?;
    let stable = || -> io::Result<()> {
        parent.require_private_data(leaf).map_err(|_| DENY)?;
        if Stamp::read(&file).map_err(|_| DENY)? != stamp
            || Stamp::read(&parent.read(leaf).map_err(|_| DENY)?).map_err(|_| DENY)? != stamp
            || path.canonicalize()?.as_os_str() != path.as_os_str()
        {
            return Err(DENY.into());
        }
        check()
    };
    // -R substitutes a requirement. First verify without -R so the
    // publisher constraint never replaces the image's designated check.
    let end = deadline.min(Instant::now() + Duration::from_secs(10));
    for rule in [None, Some(requirement)] {
        stable()?;
        if Instant::now() >= end {
            return Err(io::ErrorKind::TimedOut.into());
        }
        probe::bounded_descriptors()?;
        let mut param = OsString::from("RLQ_IMAGE=");
        param.push(path);
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.arg("-D").arg(param).args([
            "-p",
            include_str!("signature.sb"),
            "/usr/bin/codesign",
            "--verify",
            "--strict",
            "--all-architectures",
        ]);
        if let Some(rule) = rule {
            command.arg(format!("-R={rule}"));
        }
        let mut child = command
            .arg(path)
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let result = (|| loop {
            check()?;
            if Instant::now() >= end {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(DENY.into());
                }
                return stable();
            }
            std::thread::sleep(Duration::from_millis(10));
        })();
        if result.is_err() {
            let _ = child.kill();
            child.wait()?;
        }
        result?;
    }
    Ok(())
}

pub(super) fn verify(
    code: &SelectedCode,
    tree: &SessionTree,
    root: &Path,
    team: &str,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    verify_set(code, tree, root, &developer_requirement(team)?, check)
}

fn verify_set(
    code: &SelectedCode,
    tree: &SessionTree,
    root: &Path,
    requirement: &str,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    tree.verify(root).map_err(|_| DENY)?;
    for file in std::iter::once(code.program()).chain(code.libraries()) {
        if !file.path.starts_with(root) {
            return Err(DENY.into());
        }
        check_file(&file.path, &check, deadline, requirement)?;
    }
    tree.verify(root).map_err(|_| DENY)?;
    check()
}

pub(crate) fn verify_quantizer_images(
    tree: &SessionTree,
    root: &Path,
    files: &BTreeMap<String, (u64, String)>,
    team: &str,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    verify_images(tree, root, files, &developer_requirement(team)?, check)
}

#[cfg(test)]
pub(crate) fn verify_fixture_images(
    tree: &SessionTree,
    root: &Path,
    files: &BTreeMap<String, (u64, String)>,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    verify_images(tree, root, files, "always", check)
}

fn verify_images(
    tree: &SessionTree,
    root: &Path,
    files: &BTreeMap<String, (u64, String)>,
    requirement: &str,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let guard = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    };
    guard()?;
    if files.is_empty() {
        return Err(DENY.into());
    }
    // Only join names after exact membership in the path-validated private
    // session tree, file modes, sizes and digests have been established.
    let verify_data = || {
        tree.verify_data_guarded(root, files, guard)
            .map_err(|e| match e.0 {
                io::ErrorKind::Interrupted | io::ErrorKind::TimedOut => io::Error::from(e.0),
                _ => io::Error::from(DENY),
            })
    };
    verify_data()?;
    for name in files.keys() {
        check_file(&root.join(name), &guard, deadline, requirement)?;
    }
    guard()?;
    verify_data()?;
    guard()
}

#[cfg(all(test, target_arch = "aarch64"))]
mod diagnostic;

// Keep this separate from the ad hoc compiler fixture. The signed image is
// only a publisher control, never an approved release or a launch candidate.
#[cfg(all(test, target_arch = "aarch64"))]
#[test]
#[ignore = "requires pinned Ollama 0.35.1 runner and working offline Developer ID verification"]
fn offline_developer_id_control() -> Result<(), Box<dyn std::error::Error>> {
    use crate::archive::stored::Asset;
    use std::os::unix::fs::MetadataExt;

    const PIN: &str = "3976db37fb4495d2523223e4d67129ddb240473a91c14a8fc0d31b2820cde2d5";
    const TEAM: &str = "3MU9H2V9Y9";
    const WRONG: &str = "A1B2C3D4E5";
    const NAME: &str = "bin/llama-server";
    let source = Directory::absolute(Path::new("/Applications/Ollama.app/Contents/Resources"))?;
    let input = source.read("llama-server")?;
    let stamp = Stamp::read(&input)?;
    assert_eq!(stamp.len, 17_871_808);
    let temp = std::env::temp_dir().canonicalize()?;
    let home = Directory::absolute(&temp)?;
    let mut tree = SessionTree::new(&home)?;
    let root = temp.join(tree.name());
    tree.copy(NAME, input, stamp, PIN, || false)?;
    let image = Asset {
        path: root.join(NAME),
        size: stamp.len,
        digest: PIN.to_owned(),
    };
    let files = BTreeMap::from([(NAME.to_owned(), (image.size, image.digest.clone()))]);
    let code = SelectedCode::fixture(image, vec![]);
    let stable = || {
        tree.verify(&root).map_err(|_| DENY)?;
        if code.program().path.metadata()?.mode() & 0o7777 != 0o600 {
            return Err(DENY.into());
        }
        Ok(())
    };
    stable()?;
    let integrity = verify_set(&code, &tree, &root, "always", stable);
    let publisher = verify(&code, &tree, &root, TEAM, stable);
    let other = verify(&code, &tree, &root, WRONG, stable);
    let images = verify_quantizer_images(&tree, &root, &files, TEAM, stable);
    let mismatch = verify_quantizer_images(&tree, &root, &files, WRONG, stable);
    stable()?;
    let failure = if integrity.is_err() {
        Some("offline signature integrity control unavailable")
    } else if publisher.is_err() || images.is_err() {
        Some("offline publisher control unavailable")
    } else if !matches!(other, Err(e) if e.kind() == DENY)
        || !matches!(mismatch, Err(e) if e.kind() == DENY)
    {
        Some("wrong publisher control did not return permission denied")
    } else {
        None
    };
    let report = if let Some(reason) = failure {
        // Supplemental observations cannot turn a failure into a pass.
        let phases = diagnostic::inspect(&code.program().path, TEAM, WRONG, || {
            tree.verify_data_guarded(&root, &files, stable)
                .map_err(|e| io::Error::from(e.0))
        })
        .map_err(|error| error.kind());
        Some(format!("{reason} {phases:?}"))
    } else {
        // Production collapses nonzero exits into permission denied. Require
        // specific evidence that the independent wrong-team check failed on
        // the requirement itself, not an unrelated signature or tool error.
        let phases = diagnostic::teams(&code.program().path, TEAM, WRONG, stable);
        (!diagnostic::distinguishes_teams(&phases)).then(|| {
            let phases = phases.map_err(|error| error.kind());
            format!("publisher comparison inconclusive {phases:?}")
        })
    };
    let unchanged = stable();
    tree.remove()?;
    assert!(!root.try_exists()?);
    unchanged?;
    if let Some(message) = report {
        return Err(message.into());
    }
    Ok(())
}

#[test]
#[ignore = "local macOS compiler and sandbox signature contract, no image execution"]
fn offline_signature_contract() -> Result<(), Box<dyn std::error::Error>> {
    use crate::archive::stored::Asset;
    use std::{cell::Cell, fs};
    let temp = std::env::temp_dir().canonicalize()?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::from(DENY))?;
    let name = format!("signature-{}", rlq_vault::records::digest(&nonce));
    let home = Directory::absolute(&temp)?.mkdir(&name)?;
    let base = temp.join(&name);
    home.put_new("fixture.c", b"int main(void){return 0;}")?;
    for file in ["server", "leaf.dylib"] {
        let mut cmd = Command::new("/usr/bin/clang");
        cmd.args(["-target", "arm64-apple-macos13.3"]);
        if file == "leaf.dylib" {
            cmd.args(["-dynamiclib", "-Wl,-install_name,@loader_path/leaf.dylib"]);
        }
        assert!(
            cmd.current_dir(&base)
                .args(["fixture.c", "-o", file])
                .status()?
                .success()
        );
    }
    let mut bytes = fs::read(base.join("leaf.dylib"))?;
    *bytes.get_mut(4096).ok_or("short fixture")? ^= 1;
    home.put_new("changed", &bytes)?;
    for (server, library) in [
        ("server", "leaf.dylib"),
        ("server", "changed"),
        ("fixture.c", "leaf.dylib"),
    ] {
        let mut tree = SessionTree::new(&home)?;
        let root = base.join(tree.name());
        let mut stage = |file: &str, dst: &str| -> Result<Asset, Box<dyn std::error::Error>> {
            let input = home.read(file)?;
            let stamp = Stamp::read(&input)?;
            let digest = rlq_vault::records::digest(&fs::read(base.join(file))?);
            tree.copy(dst, input, stamp, &digest, || false)?;
            Ok(Asset {
                path: root.join(dst),
                size: stamp.len,
                digest,
            })
        };
        let program = stage(server, "bin/llama-server")?;
        let leaf = stage(library, "lib/leaf.dylib")?;
        let files = BTreeMap::from([
            (
                "bin/llama-server".to_owned(),
                (program.size, program.digest.clone()),
            ),
            (
                "lib/leaf.dylib".to_owned(),
                (leaf.size, leaf.digest.clone()),
            ),
        ]);
        let code = SelectedCode::fixture(program, vec![leaf]);
        let images = verify_fixture_images(&tree, &root, &files, || Ok(()));
        let result = verify_set(&code, &tree, &root, "always", || Ok(()));
        if library == "changed" || server != "server" {
            assert!(matches!(images,Err(e) if e.kind()==DENY));
            assert!(matches!(result,Err(e) if e.kind()==DENY));
        } else {
            images?;
            let mut subset = files.clone();
            subset.remove("lib/leaf.dylib");
            assert!(verify_fixture_images(&tree, &root, &subset, || Ok(())).is_err());
            let rejected = verify_quantizer_images(&tree, &root, &files, "A1B2C3D4E5", || Ok(()));
            assert!(matches!(rejected,Err(e) if e.kind()==DENY));
            let polls = Cell::new(0);
            let stopped = verify_fixture_images(&tree, &root, &files, || {
                polls.set(polls.get() + 1);
                if polls.get() >= 3 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(())
            });
            assert!(matches!(stopped,Err(e) if e.kind()==io::ErrorKind::Interrupted));
            result?;
            assert!(verify_set(&code, &tree, &root, "never", || Ok(())).is_err());
            #[cfg(target_arch = "aarch64")]
            {
                let path = &code.program().path;
                let stable = || -> io::Result<()> {
                    tree.verify(&root).map_err(|_| DENY)?;
                    if path.metadata()?.mode() & 0o7777 != 0o600 {
                        return Err(DENY.into());
                    }
                    Ok(())
                };
                let [always, never] = diagnostic::controls(path, stable)?;
                assert_eq!(always, ("always", Some(0), "other"));
                assert_eq!(never, ("never", Some(3), "requirement-failed"));
                // The compiler fixture is thin arm64. Absent slices must
                // fail both operations, even if the native one succeeds.
                let [display, verify, absent_display, absent_verify] =
                    diagnostic::slices(path, stable)?;
                assert_eq!(display, ("arm64-display", Some(0), "other"));
                assert_eq!(verify, ("arm64-verify", Some(0), "other"));
                assert!(absent_display.1.is_some_and(|code| code != 0));
                assert!(absent_verify.1.is_some_and(|code| code != 0));
            }
            // A syntax error in the real expression must not masquerade
            // as successful rejection of an ad hoc signature.
            let requirement = developer_requirement("A1B2C3D4E5")?;
            let syntax_control = format!("always or ({requirement})");
            verify_set(&code, &tree, &root, &syntax_control, || Ok(()))?;
            let checked = verify(&code, &tree, &root, "A1B2C3D4E5", || Ok(()));
            assert!(
                matches!(checked,Err(e) if e.kind()==DENY),
                "ad hoc signatures cannot establish publisher identity"
            );
            assert!(
                matches!(check_file(&code.program().path,&||Ok(()),Instant::now(),"always"),Err(e) if e.kind()==io::ErrorKind::TimedOut)
            );
            let calls = Cell::new(0);
            let cancelled = verify_set(&code, &tree, &root, "always", || {
                calls.set(calls.get() + 1);
                if calls.get() > 1 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(())
            });
            assert!(matches!(cancelled,Err(e) if e.kind()==io::ErrorKind::Interrupted));
            use std::os::unix::fs::MetadataExt;
            assert_eq!(code.program().path.metadata()?.mode() & 0o7777, 0o600);
            tree.verify(&root)?;
        }
        tree.remove()?;
    }
    // Swap an otherwise valid file after the first identity check.
    let original = fs::read(base.join("server"))?;
    home.put_new("first", &original)?;
    home.put_new("next", &original)?;
    let changed = Cell::new(false);
    let swapped = check_file(
        &base.join("first"),
        &|| {
            if !changed.replace(true) {
                fs::rename(base.join("next"), base.join("first"))?;
            }
            Ok(())
        },
        Instant::now() + Duration::from_secs(5),
        "always",
    );
    assert!(changed.get() && matches!(swapped,Err(e) if e.kind()==DENY));
    fs::remove_dir_all(base)?;
    Ok(())
}
