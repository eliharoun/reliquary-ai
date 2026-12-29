"""Check only the worker and its native helper in disposable bundle copies."""
from pathlib import Path
import shutil
import subprocess
import tempfile

source = Path("target/debug/Reliquary AI.app/Contents/MacOS")
with tempfile.TemporaryDirectory(dir="target") as tmp:
    dest = Path(tmp).resolve() / "test.app/Contents/MacOS"
    dest.mkdir(parents=True)
    worker = dest / "gallery"
    helper = dest / "ReliquaryGallery"
    shutil.copy2(source / worker.name, worker)

    def check(expected):
        result = subprocess.run([worker, "--verify-diagnostic-consent"], cwd=dest, env={},
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
        assert result.returncode == expected and not result.stdout, (result.returncode, expected)

    check(1)
    helper.symlink_to((source / helper.name).resolve())
    check(1)
    helper.unlink()
    shutil.copy2(source / helper.name, helper)
    check(0)
    helper.chmod(0o775)
    check(1)
    helper.chmod(0o755)
    check(0)
    with helper.open("ab") as out:
        out.write(b"tampered")
    check(1)
print("Native approval helper rejected missing, linked, writable and changed executables")
