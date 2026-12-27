//! Verify the image's own requirement and a separately pinned Developer ID
//! Application team. Neither check grants permission to execute.
use super::*;
use rlq_vault::fsx::{SessionTree, Stamp};
use std::path::Path;

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

// Fixed syntax from Apple's TN3127. Never accept a requirement expression
// from the inventory, a vault, a model, or a caller.
fn developer_requirement(team: &str) -> io::Result<String> {
    if team.len() != 10
        || !team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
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
        let code = SelectedCode::fixture(
            stage(server, "bin/llama-server")?,
            vec![stage(library, "lib/leaf.dylib")?],
        );
        let result = verify_set(&code, &tree, &root, "always", || Ok(()));
        if library == "changed" || server != "server" {
            assert!(matches!(result,Err(e) if e.kind()==DENY));
        } else {
            result?;
            assert!(verify_set(&code, &tree, &root, "never", || Ok(())).is_err());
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
