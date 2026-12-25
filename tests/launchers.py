"""F20. A synthetic application only echoes argument boundaries."""
import platform
from pathlib import Path
import shutil
import subprocess
import tempfile

def test(root):
    drive=root/"A & B ! $(false) 'test'"
    drive.mkdir()
    if platform.system()=="Darwin":
        name="Start on Mac.command"
        target={"arm64":"aarch64","x86_64":"x86_64"}[platform.machine()]+"-apple-darwin"
    else:
        name="start-on-linux.sh"
        target=platform.machine()+"-unknown-linux-musl"
    launcher=drive/name
    shutil.copy2(Path("packaging/launchers")/name, launcher)
    def invoke():
        return subprocess.run(["/bin/sh",launcher.relative_to(root)],cwd=root,env={},
                              capture_output=True,timeout=10)
    assert invoke().returncode==6
    app=drive/"reliquary"/target/"reliquary"
    app.parent.mkdir(parents=True)
    app.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
    app.chmod(0o700)
    result=invoke()
    assert result.returncode==0 and result.stdout.decode().splitlines()==["open","--vault",str(drive)],result
    print("F20",target,"argument preservation passed")

with tempfile.TemporaryDirectory() as tmp:
    test(Path(tmp).resolve())
