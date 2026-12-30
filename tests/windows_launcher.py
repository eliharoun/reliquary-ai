"""F20 Windows launcher fixture. Run only a disposable argument checker."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

PROBE = r'''
#![forbid(unsafe_code)]
use std::{env, path::PathBuf, process::ExitCode};

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    assert_eq!(args.next(), Some("open".into()));
    assert_eq!(args.next(), Some("--vault".into()));
    let root = PathBuf::from(args.next().ok_or("missing drive")?);
    assert!(root.is_absolute());
    // Compare original spelling, since Path comparison tolerates a trailing dot component.
    assert_eq!(root.as_os_str(), env::var_os("EXPECTED").ok_or("fixture")?.as_os_str());
    assert_eq!(args.next(), None);
    let system = PathBuf::from(env::var_os("SystemRoot").ok_or("system")?).join("System32");
    assert_eq!(env::current_dir()?.canonicalize()?, system.canonicalize()?);
    assert_eq!(env::var("RELIQUARY_OFFLINE")?, "1");
    for key in ["HF_TOKEN", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "ERRORLEVEL"] {
        assert!(env::var_os(key).is_none());
    }
    println!("verified");
    Ok(ExitCode::from(23))
}
'''


def check(root):
    drive = root / "A & B = one ! (test)"
    drive.mkdir()
    launcher = drive / "Start on Windows.cmd"
    shutil.copyfile(Path("packaging/launchers") / launcher.name, launcher)
    system = Path(os.environ["SystemRoot"])
    cmd = system / "System32" / "cmd.exe"
    env = dict(SystemRoot=str(system), ComSpec=str(cmd), PATH=str(cmd.parent),
               EXPECTED=str(drive), RELIQUARY_OFFLINE="0", ERRORLEVEL="45",
               HF_TOKEN="fake", HTTP_PROXY="fake", HTTPS_PROXY="fake", ALL_PROXY="fake")

    def invoke(machine, code, output=b"", absolute=False):
        command = r'cmd.exe /d /v:off /s /c "".\Start on Windows.cmd""'
        if absolute:
            command = r'cmd.exe /d /v:off /s /c ""%EXPECTED%\Start on Windows.cmd""'
        result = subprocess.run(command, executable=str(cmd),
                                cwd=root if absolute else drive,
                                env=dict(env, PROCESSOR_ARCHITECTURE=machine, launcher_root="stale", vault_arg="stale"),
                                timeout=15, capture_output=True)
        assert result.returncode == code and result.stdout.strip() == output, result

    invoke("AMD64", 6)
    app = drive / "reliquary" / "x86_64-pc-windows-msvc" / "reliquary.exe"
    app.parent.mkdir(parents=True)
    source = root / "probe.rs"
    source.write_text(PROBE, encoding="ascii")
    subprocess.run(["rustc", "--edition=2024", "-Dwarnings", source, "-o", app], check=True)
    invoke("ARM64", 6)
    invoke("AMD64", 23, b"verified")
    invoke("AMD64", 23, b"verified", absolute=True)

    # Simulate a root vault without mounting a drive or searching the real
    # root for a program. Both program references stay inside the fixture.
    script = launcher.read_text(encoding="ascii")
    source_root = 'set "launcher_root=%~dp0"'
    program = r"%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe"
    assert script.count(source_root) == 1 and script.count(program) == 2
    script = script.replace(program, program.replace("%launcher_root%", "%fixture_root%"))
    script = script.replace(source_root, 'set "fixture_root=%~dp0"\nset "launcher_root=%~d0\\"')
    assert all("%fixture_root%" in line for line in script.splitlines() if "reliquary.exe" in line)
    launcher.write_text(script, encoding="ascii")
    env["EXPECTED"] = drive.anchor
    invoke("AMD64", 23, b"verified")


if __name__ == "__main__":
    if os.name != "nt" or not __debug__:
        raise RuntimeError("Run with Python assertions on Windows")
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp).resolve())
