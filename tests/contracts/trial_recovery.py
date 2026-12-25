"""Offline Gate 1 subset. Only operates on the disposable public_trial fixture."""
import hashlib
import json
import shutil
import subprocess
from pathlib import Path
from public_trial import CLI, HASH, SIZE, REV

def run(base):
    vault = base / "vault"
    backup = base / "backup"
    env = dict(PATH="/usr/bin:/bin", HOME=str(base), RELIQUARY_HOME=str(base / "records"),
               RELIQUARY_OFFLINE="1")


    def cli(root, *args, expected=0):
        result = subprocess.run([CLI, "--json", "--vault", root, *args],
                                env=env, capture_output=True, timeout=900)
        data = json.loads(result.stdout)
        if result.returncode != expected:
            raise RuntimeError((result.returncode, data.get("error", {}).get("code")))
        return data.get("data")


    def check(folder):
        subprocess.run(["shasum", "-a", "256", "-c", "SHA256SUMS"],
                       env=env, cwd=folder, check=True)
        with (folder / "files/model.safetensors").open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != HASH:
                raise ValueError("unexpected weight digest")


    if (base.resolve() != base or base.stat().st_mode & 0o077 or backup.exists()
            or shutil.disk_usage(base).free < 5 << 30):
        raise ValueError("requires fresh private trial and free capacity")
    folder, = (vault / "models/trial").iterdir()
    path = folder / "files/model.safetensors"
    manifest = json.loads((folder / "model.json").read_bytes())
    model = manifest["id"]
    if (manifest["source"]["revision"] != REV or path.resolve() != path
            or path.stat().st_nlink != 1 or path.stat().st_size != SIZE):
        raise ValueError("unexpected fixture")
    check(folder)
    cli(backup, "vault", "create", "--yes")
    with path.open("r+b") as f:
        f.seek(16 << 20)
        f.write(bytes(10 << 20))
    cli(vault, "check", model, "--no-repair", expected=6)
    with path.open("rb") as f:
        f.seek(16 << 20)
        assert f.read(10 << 20) == bytes(10 << 20)
    cli(vault, "check", model, "--yes")
    check(folder)
    cli(vault, "copy", backup, "--model", model, "--yes")
    copy, = (backup / "models/trial").iterdir()
    check(copy)
    cli(vault, "remove", model, "--yes")
    assert not folder.exists()
    cli(vault, "undo", "--yes")
    check(folder)
    print("Offline wipe, repair, copy, trash and undo OK")


if __name__ == "__main__":
    run(Path.cwd() / "target/public-trial")
