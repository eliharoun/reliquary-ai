//! A local Mach-O signature integrity check only. An ad hoc signature can
//! pass. This supplies neither publisher trust nor permission to execute.
use super::*;
use rlq_vault::fsx::{SessionTree, Stamp};
use std::path::Path;

const DENY: io::ErrorKind = io::ErrorKind::PermissionDenied;

fn check_file(
    path: &Path,
    check: &impl Fn() -> io::Result<()>,
    deadline: Instant,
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
    stable()?;
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    probe::bounded_descriptors()?;
    let mut param = OsString::from("RLQ_IMAGE=");
    param.push(path);
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-D")
        .arg(param)
        .args([
            "-p",
            include_str!("signature.sb"),
            "/usr/bin/codesign",
            "--verify",
            "--strict",
            "--all-architectures",
        ])
        .arg(path)
        .env_clear()
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let end = deadline.min(Instant::now() + Duration::from_secs(10));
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
    result
}

pub(super) fn verify(
    code: &SelectedCode,
    tree: &SessionTree,
    root: &Path,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    tree.verify(root).map_err(|_| DENY)?;
    for file in std::iter::once(code.program()).chain(code.libraries()) {
        if !file.path.starts_with(root) {
            return Err(DENY.into());
        }
        check_file(&file.path, &check, deadline)?;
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
            stage(server, "bin/server")?,
            vec![stage(library, "lib/leaf.dylib")?],
        );
        let result = verify(&code, &tree, &root, || Ok(()));
        if library == "changed" || server != "server" {
            assert!(matches!(result,Err(e) if e.kind()==DENY));
        } else {
            result?;
            assert!(
                matches!(check_file(&code.program().path,&||Ok(()),Instant::now()),Err(e) if e.kind()==io::ErrorKind::TimedOut)
            );
            let calls = Cell::new(0);
            let cancelled = verify(&code, &tree, &root, || {
                calls.set(calls.get() + 1);
                if calls.get() > 1 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(())
            });
            assert!(matches!(cancelled,Err(e) if e.kind()==io::ErrorKind::Interrupted));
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
    );
    assert!(changed.get() && matches!(swapped,Err(e) if e.kind()==DENY));
    fs::remove_dir_all(base)?;
    Ok(())
}
