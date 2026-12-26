"""Explicit anonymous live metadata probe. Run with the normal HTTPS CLI."""
import json
from pathlib import Path
import re
import subprocess
import tempfile


def snapshot(root):
    return {p.relative_to(root): (p.stat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
            for p in root.rglob("*")}


def exercise(root):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"))
    cmd = ["target/debug/rlq", "--json", "--vault", root/"vault"]

    def run(*args):
        return subprocess.run([*cmd, *args], env=env, capture_output=True, timeout=105)

    run("vault", "create", "--yes").check_returncode()
    before = snapshot(root)
    assert run("--offline", "engines", "list", "--check").returncode != 0
    assert snapshot(root) == before
    result = run("engines", "list", "--check")
    assert snapshot(root) == before
    assert result.returncode == 0, (result.returncode, result.stdout[:300])
    data = json.loads(result.stdout)["data"]
    assert data["checked_online"] and not data["engine_versions"]
    latest = data["latest"]
    assert latest["tag_commit_checked"] is True
    assert re.fullmatch(r"[0-9a-f]{40}", latest["commit"])
    annotation = latest["annotation_sha"]
    assert annotation is None or re.fullmatch(r"[0-9a-f]{40}", annotation)
    for name, count in [("standard", 5), ("extended", 17)]:
        report = latest[name]
        assert report["complete"] == (not report["missing"])
        assert len(report.get("candidates", [])) == (count if report["complete"] else 0)
        print(name, "missing", len(report["missing"]), "of", count)
    print(latest["tag"], annotation, latest["commit"])


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
