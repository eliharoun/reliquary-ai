"""F20. Only a synthetic application may run, inside disposable directories."""
import platform
from pathlib import Path
import shutil
import subprocess
import tempfile

if not __debug__:
    raise RuntimeError("Launcher tests require Python assertions")


def test(root, label, linux_fixture=None):
    drive=root/label
    drive.mkdir()
    if linux_fixture:
        name="start-on-linux.sh"
        target=linux_fixture+"-unknown-linux-musl"
    elif platform.system()=="Darwin":
        name="Start on Mac.command"
        target={"arm64":"aarch64","x86_64":"x86_64"}[platform.machine()]+"-apple-darwin"
    else:
        name="start-on-linux.sh"
        target=platform.machine()+"-unknown-linux-musl"
    launcher=drive/name
    shutil.copy2(Path("packaging/launchers")/name, launcher)
    if linux_fixture:
        source=launcher.read_text()
        assert source.count("case $(uname -m) in")==1
        launcher.write_text(source.replace("case $(uname -m) in", f"case {linux_fixture} in"))
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),HF_TOKEN="fake",
             HTTPS_PROXY="unused",RELIQUARY_OFFLINE="0",CDPATH=str(root))
    def invoke(path=launcher):
        return subprocess.run(["/bin/sh",path.relative_to(root)],cwd=root,env=env,
                              capture_output=True,timeout=10)
    assert invoke().returncode==6
    app=drive/"reliquary"/target/"reliquary"
    app.parent.mkdir(parents=True)
    app.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
    app.chmod(0o700)
    result=invoke()
    expected=["open","--vault",str(drive)]
    assert result.returncode==0 and result.stdout.decode().splitlines()==expected,result
    minimal=subprocess.run(["/bin/sh",launcher],cwd=root,env={},capture_output=True,timeout=10)
    assert minimal.returncode==0 and minimal.stdout.decode().splitlines()==expected,minimal
    for i,part in enumerate((app,app.parent,app.parent.parent,launcher)):
        moved=root/f"moved-{i}"
        part.rename(moved)
        part.symlink_to(moved)
        result=invoke()
        assert result.returncode==6 and not result.stdout,(part,result)
        part.unlink()
        moved.rename(part)
    shadow=root/"alias"
    shadow.symlink_to(drive,target_is_directory=True)
    assert invoke(shadow/name).returncode==6
    parent_alias=root/"parent link"
    parent_alias.symlink_to(root,target_is_directory=True)
    for indirect in [parent_alias/drive.name/name,parent_alias/drive.name/".."/drive.name/name]:
        attempt=invoke(indirect)
        assert attempt.returncode==6 and not attempt.stdout,attempt
    app.write_text('''#!/bin/sh
[ "$PWD" = / ] || exit 11
[ "$RELIQUARY_OFFLINE" = 1 ] || exit 12
[ -z "${HF_TOKEN-}${HTTPS_PROXY-}${CDPATH-}" ] || exit 13
[ "$RELIQUARY_HOME" = "$HOME/state" ] || exit 14
printf "%s\\n" "$@"
''')
    result=invoke()
    assert result.returncode==0 and result.stdout.decode().splitlines()==expected,result
    print("F20",target,"synthetic architecture" if linux_fixture else "native shell",
          "argument, environment, working directory and link checks passed")

# Check shared controls without claiming native execution on other systems.
launchers=Path("packaging/launchers")
for script in ("Start on Mac.command","start-on-linux.sh"):
    subprocess.run(["/bin/sh","-n",launchers/script],check=True)
    # Guard before running an equals-path case. A regression could run system "open".
    assert '''set -- /bin/sh -c 'exec "$@"' sh "$app" open --vault "$root"''' in (launchers/script).read_text()
windows=(launchers/"Start on Windows.cmd").read_text().splitlines()
start=next(i for i,line in enumerate(windows) if " open --vault " in line)
push=windows.index(r'pushd "%SystemRoot%\System32" || exit /b 6')
assert 'set "launcher_root=%~dp0"' in windows[:push]
folder = windows.index('set "vault_arg=%launcher_root:~0,-1%"')
root_arg = windows.index(r'if "%launcher_root%"=="%~d0\" set "vault_arg=%launcher_root%\"')
assert windows.index('set "launcher_root=%~dp0"') < folder < root_arg < push
assert not any("%~dp0" in line for line in windows[push:])
assert windows[start] == r'"%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe" open --vault "%vault_arg%"'
assert 'set "RELIQUARY_OFFLINE=1"' in windows[:start]
for name in ("HF_TOKEN","HTTP_PROXY","HTTPS_PROXY","ALL_PROXY","ERRORLEVEL"):
    assert f'set "{name}="' in windows[:start]

for label in ("A & B ! $(false) 'test'", "disk=one ; $(false) `false` 'two'"):
    with tempfile.TemporaryDirectory() as tmp:
        test(Path(tmp).resolve(), label)
for machine in ("x86_64", "aarch64"):
    with tempfile.TemporaryDirectory() as tmp:
        test(Path(tmp).resolve(), "archive=1", machine)
