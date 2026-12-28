#![cfg(any(unix, windows))]
use base64::prelude::*;
use ed25519_dalek::{Signer, SigningKey};
use rlq_vault::{
    kit::{TARGETS, programs::verify},
    records,
};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[test]
fn detached_program_tree() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let base = base.canonicalize()?;
    let temp = base.join(uuid::Uuid::now_v7().to_string());
    fs::create_dir(&temp)?;
    let drive = temp.join("drive");
    let evidence = temp.join("evidence");
    fs::create_dir(&drive)?;
    fs::create_dir(&evidence)?;
    let mut files = BTreeMap::new();
    for path in [
        "Start on Mac.command",
        "Start on Windows.cmd",
        "start-on-linux.sh",
    ]
    .map(String::from)
    .into_iter()
    .chain(TARGETS.map(|target| {
        let name = if target.contains("windows") {
            "reliquary.exe"
        } else {
            "reliquary"
        };
        format!("reliquary/{target}/{name}")
    })) {
        let file = drive.join(&path);
        fs::create_dir_all(file.parent().ok_or("parent")?)?;
        fs::write(file, &path)?;
        files.insert(
            path.clone(),
            serde_json::json!({"size":path.len(),"sha256":records::digest(path.as_bytes())}),
        );
    }
    let raw = serde_json::to_vec(
        &serde_json::json!({"version":1,"release":env!("CARGO_PKG_VERSION"),"files":files}),
    )?;
    let signer = SigningKey::from_bytes(&[42; 32]);
    let key = format!(
        "ed25519:{}",
        BASE64_STANDARD.encode(signer.verifying_key().as_bytes())
    );
    let proof = signer.sign(&[b"Reliquary-ai portable programs v1\n".as_slice(), &raw].concat());
    fs::write(evidence.join("programs.json"), raw)?;
    fs::write(
        evidence.join("programs.sig"),
        BASE64_STANDARD.encode(proof.to_bytes()),
    )?;
    let check = || verify(&drive, &evidence, &key);
    check()?;
    for nested in [&drive, &drive.join("nested"), &temp] {
        fs::create_dir_all(nested)?;
        for name in ["programs.json", "programs.sig"] {
            fs::copy(evidence.join(name), nested.join(name))?;
        }
        assert!(verify(&drive, nested, &key).is_err());
    }
    let name = "Start on Windows.cmd";
    let launcher = drive.join(name);
    fs::write(&launcher, name.to_lowercase())?;
    assert!(check().is_err());
    fs::write(&launcher, name)?;
    let alias = temp.join("copy");
    fs::hard_link(&launcher, &alias)?;
    assert!(check().is_err());
    fs::remove_file(&alias)?;
    let extra = drive.join("reliquary/x86_64-pc-windows-msvc/extra.dll");
    fs::write(&extra, b"inert")?;
    assert!(check().is_err());
    fs::remove_file(extra)?;
    // Use a fresh name, separate from the recently unlinked hard link.
    let redirect = temp.join("redirect");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&drive, &redirect)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        assert!(
            std::process::Command::new(shell)
                .args(["-NoProfile", "-NonInteractive", "-Command",
                    "New-Item -ItemType Junction -Path redirect -Target (Resolve-Path -LiteralPath drive).Path -ErrorAction Stop | Out-Null"])
                .current_dir(&temp)
                .status()?
                .success()
        );
        const REPARSE: u32 = windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        assert_ne!(
            fs::symlink_metadata(&redirect)?.file_attributes() & REPARSE,
            0
        );
    }
    assert_eq!(redirect.canonicalize()?, drive.canonicalize()?);
    assert_eq!(fs::read(redirect.join(name))?, name.as_bytes());
    assert!(verify(&redirect, &evidence, &key).is_err());
    check()?;
    fs::remove_dir_all(temp)?;
    Ok(())
}
