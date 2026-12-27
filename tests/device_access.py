"""Unprivileged Unix test. Refuse unreadable payloads and indexes without writes."""
import json
import os
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")

    def cli(*args, code=0, where=vault):
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", where, *args],
                                capture_output=True, env=env, timeout=30)
        assert result.returncode == code, (args, result.returncode, result.stdout[:350])
        return json.loads(result.stdout)

    def observations():
        return {p: (s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
                for p in root.rglob("*") for s in [p.lstat()]}

    source = root / "sample"
    source.mkdir()
    (source / "payload").write_bytes(b"test" * 20000)
    cli("vault", "create", "--yes")
    cli("add", source, "--yes")
    backup = root / "backup"
    cli("vault", "create", "--yes", where=backup)
    control = vault / ".reliquary"
    journal, = (control / "journal").glob("*.jsonl")
    for path, unsafe in [(control / "lock", 0o644), (journal, 0o640),
                         (control / "staging", 0o500), (vault / "models", 0o770),
                         (backup / ".reliquary/trash", 0o750)]:
        original = path.stat().st_mode & 0o777
        try:
            path.chmod(unsafe)
            before = observations()
            preview = ("copy", backup, "--model", "sample") if backup in path.parents else ("add", source)
            error = cli(*preview, "--dry-run", code=6)["error"]
            assert error["code"] == "CHECK_INCOMPLETE" and "private" in error["message"], error
            assert str(root) not in json.dumps(error)
            assert before == observations()
            assert cli("check", "sample", "--no-repair")["data"]["intact"]
            assert before == observations()
        finally:
            path.chmod(original)
        cli(*preview, "--dry-run")
    model, = (vault / "models/sample").iterdir()
    check = ("check", "sample", "--no-repair")
    for name in ["files/payload", "repair/index.bin", "repair/index.copy.bin"]:
        file = model / name
        mode = file.stat().st_mode & 0o777
        try:
            file.chmod(0)
            assert not os.access(file, os.R_OK), "requires an unprivileged user"
            before = observations()
            error = cli(*check, code=6)["error"]
            assert error["code"] == "CHECK_INCOMPLETE", error
            assert "Access was denied" in error["message"], error
            assert str(root) not in json.dumps(error)
            assert before == observations()
        finally:
            file.chmod(mode)
        assert cli(*check)["data"]["intact"]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Unsafe writer previews and unreadable payload and index files refused without writes")
