"""Local disk subset of Gate 1. Requires a release build and 7 GiB free."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

BIN = Path("target/release/rlq").resolve()
KIT = BIN.with_name("rlq-recover")


def run(root, acquire=None):
    env = dict(PATH="/usr/bin:/bin", RELIQUARY_HOME=str(root / "home"),
               RELIQUARY_OFFLINE="1")
    a, b, src = (root / x for x in ("first", "second", "input"))
    src.mkdir()
    header = json.dumps({"weight": {"dtype": "U8", "shape": [1 << 30],
                         "data_offsets": [0, 1 << 30]}}).encode()
    header += b" " * (-len(header) % 8)
    with (src / "weights.safetensors").open("xb") as f:
        f.write(len(header).to_bytes(8, "little") + header)
        for _ in range(1024):
            f.write(b"R" * (1 << 20))
    (src / "LICENSE").write_text("CC0-1.0\n")
    (src / "chat_template.jinja").write_text("{{ messages }}\n")

    def sha(path):
        with path.open("rb") as f:
            return hashlib.file_digest(f, "sha256").hexdigest()

    def cli(vault, *args, status=0):
        r = subprocess.run([BIN, "--json", "--vault", vault, *args],
                           env=env, capture_output=True, timeout=600)
        answer = json.loads(r.stdout)
        assert r.returncode == status, (args[0], r.returncode, answer.get("error", {}).get("code"))
        return answer.get("data")

    def check(folder):
        tool = ["shasum", "-a", "256"] if shutil.which("shasum") else ["sha256sum"]
        subprocess.run([*tool, "-c", "SHA256SUMS"], cwd=folder, check=True, env=env)

    expected = sha(src / "weights.safetensors")
    for vault in [a, b]:
        cli(vault, "vault", "create", "--yes")
        cli(vault, "vault", "register", vault, "--yes")
    if acquire:
        result = acquire(root, a, src, env, sha)
    else:
        plan = cli(a, "save", src, "--dry-run")
        assert plan["copy_bytes"] > 1 << 30
        preview = root / "preview"
        preview.write_text(json.dumps(plan))
        result = cli(a, "--apply-plan", preview, "--yes", "save", src)
    model = result["model_id"]
    folder = next((a / "models/input").iterdir())
    check(folder)
    evidence = root / "proof"
    cli(a, "recovery", "export", model, "--to", evidence, "--with-index", "--yes")
    path = folder / "files/weights.safetensors"
    with path.open("r+b") as f:
        f.seek(16 << 20)
        f.write(bytes(10 << 20))
    damaged = sha(path)
    assert damaged != expected
    cli(a, "check", model, "--no-repair", status=6)
    assert sha(path) == damaged
    cli(a, "check", model, "--yes")
    check(folder)
    assert sha(path) == expected
    cli(a, "copy", b, "--model", model, "--yes")
    check(next((b / "models/input").iterdir()))
    b.rename(root / "detached")
    history = cli(a, "vault", "list")
    assert len(history["drives"]) == 2
    checks = [row for row in history["checks"] if row["model_id"] == model]
    assert len(checks) == 2 and len({row["vault_id"] for row in checks}) == 2
    assert all(row["last_full"] and not row["incomplete_scan"] for row in checks)
    assert [row["last_fault"]["damaged_blocks"] for row in checks if row["last_fault"]] == [160]
    cli(a, "remove", model, "--yes")
    cli(a, "undo", "--yes")
    check(folder)
    assert sha(path) == sha(src / "weights.safetensors") == expected
    print("Local subset OK", path.stat().st_size, expected, flush=True)
    (root / "home").rename(root / "hidden")
    with path.open("r+b") as f:
        f.seek(16 << 20)
        f.write(bytes(10 << 20))
    assert sha(path) == damaged
    dest = root / "out"
    subprocess.run([KIT, "restore", folder, "--to", dest, "--evidence", evidence,
                    "--yes", "--json"], env={}, check=True, timeout=600)
    check(dest)
    assert sha(dest / "files/weights.safetensors") == expected
    assert sha(path) == damaged


if __name__ == "__main__":
    start = time.monotonic()
    with tempfile.TemporaryDirectory() as temp:
        assert shutil.disk_usage(temp).free >= 7 << 30
        run(Path(temp).resolve())
    print("Elapsed seconds", round(time.monotonic()-start))
