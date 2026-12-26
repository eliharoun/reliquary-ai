"""Diagnose hostile journals without mutating the vault or exposing fragments."""
import json
from pathlib import Path
import subprocess
import tempfile


def check(alias, root):
    vault = root / "vault"
    env = dict(RELIQUARY_HOME=str(root / "home"), RELIQUARY_VAULT=str(vault),
               RELIQUARY_OFFLINE="1", HOME=str(root))

    def run(*args, plain=False):
        p = subprocess.run([Path("target/debug") / alias, "--plain" if plain else "--json", *args],
                           env=env, capture_output=True, timeout=20)
        assert p.returncode == 0, p.stdout[:300]
        assert b"sentinel" not in p.stdout + p.stderr
        return p.stdout if plain else json.loads(p.stdout)["data"]

    run("vault", "create", "--yes")
    env["RELIQUARY_HOME"] = str(root / "fresh")
    journal = vault / ".reliquary/journal"
    month = journal / "2025-01.jsonl"
    uid = "01901234-1234-7123-8000-123456789abc"
    record = dict(time="2025-01-01T00:00:00Z", operation=uid, phase="intent", host=uid,
                  action="save", summary="save", caller="cli", inputs=[], result="pending", undo=None)
    line = json.dumps(record).encode() + b"\n"

    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}

    def verify(torn=0, invalid=0, incomplete=False):
        before = snapshot()
        data = run("list")
        assert data["models"] == []
        assert data["journal"] == dict(torn=torn, invalid=invalid, incomplete=incomplete), data
        text = run("list", plain=True)
        assert (b"incomplete final line" in text) == bool(torn)
        assert (b"invalid record" in text) == bool(invalid)
        assert (b"could not finish" in text) == incomplete
        assert before == snapshot() and not (root / "fresh").exists()

    month.write_bytes(line)
    verify()
    month.write_bytes(line + b'{"sentinel"')
    verify(torn=1)
    other = journal / "2025-02.jsonl"
    other.write_bytes(line)
    verify(torn=1, invalid=1)
    month.write_bytes(b"sentinel\n" + line)
    verify(invalid=2)
    month.write_bytes(b"x" * 16385)
    verify(invalid=2)
    other.unlink()
    month.unlink()
    (journal / "sentinel.jsonl").write_bytes(b"")
    verify(invalid=1)
    (journal / "sentinel.jsonl").unlink()
    month.symlink_to(root / "sentinel")
    verify(incomplete=True)
    month.unlink()
    with month.open("wb") as out:
        out.truncate((64 << 20) + 1)
    verify(incomplete=True)


for binary in ("rlq", "reliquary"):
    with tempfile.TemporaryDirectory() as tmp:
        check(binary, Path(tmp).resolve())
print("Read-only journal diagnostics passed for both aliases on a fresh profile")
