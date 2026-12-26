"""An interruption before local registration must remain visible on another host."""
import json
from pathlib import Path
import subprocess
import tempfile


def check(binary, root):
    vault = root / "vault"
    home = root / "home"

    def run(*args, plain=False, success=True):
        env = dict(RELIQUARY_HOME=str(home), RELIQUARY_VAULT=str(vault),
                   RELIQUARY_OFFLINE="1", HOME=str(root))
        result = subprocess.run([binary, "--plain" if plain else "--json", *args],
                                env=env, capture_output=True, timeout=20)
        assert (result.returncode == 0) == success, (args, result.stdout[:400])
        return result.stdout if plain or not success else json.loads(result.stdout)["data"]

    run("vault", "create", "--yes")
    staging = vault / ".reliquary/staging"
    op = "01901234-1234-7123-8000-123456789abc"
    residual = staging / op
    residual.mkdir()
    sentinel = root / "private"
    sentinel.write_text("private sentinel")
    (residual / "untrusted").symlink_to(sentinel)
    (staging / "other-untrusted-name").mkdir()
    (staging / ("transfer-" + "a"*64)).mkdir()
    for home in [home, root / "fresh"]:
        before = {p: p.lstat().st_mtime_ns for p in root.rglob("*")}
        data = run("list")
        assert data["models"] == []
        assert data["unfinished"] == [{"action":"staging","operation_id":op}], data
        text = run("list", plain=True)
        assert op.encode() in text and b"Unverified staging" in text, text
        assert b"untrusted" not in text and b"sentinel" not in text
        assert b"Unfinished save" not in text
        assert before == {p: p.lstat().st_mtime_ns for p in root.rglob("*")}
    (staging / "01901234-1234-7123-8000-123456789abd").symlink_to(residual)
    run("list", success=False)
    assert sentinel.read_text() == "private sentinel"


for alias in ("rlq", "reliquary"):
    with tempfile.TemporaryDirectory() as tmp:
        check(Path("target/debug") / alias, Path(tmp).resolve())
print("Unregistered staging, fresh host, no traversal and read-only checks passed")
