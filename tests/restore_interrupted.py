"""Reconcile the actual selected Trash item after an interrupted rename."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root, from_add):
    drive = root / "drive"
    home = root / "profile"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(*args, fail=False):
        p = subprocess.run(["target/debug/rlq", "--json", "--vault", drive, *args],
                           env=env, capture_output=True, timeout=30)
        assert (p.returncode != 0) == fail, (args, p.returncode, p.stdout[:240])
        return json.loads(p.stdout).get("data")

    vid = cli("vault", "create", "--yes")["vault_id"]
    for name in ("first", "second"):
        source = root / name
        source.mkdir()
        (source / "file").write_text(name)
        mid = cli("add", source, "--yes")["model_id"]
        if name == "first":
            selected = mid
            if from_add:
                cli("undo", "--yes")
                continue
        cli("remove", mid, "--yes")
    registry = home / "drives.json"
    prior = json.loads(registry.read_bytes())
    item, other = prior["trash"]
    assert item["original"]["id"] == selected and item.get("from_add", False) == from_add
    restore = ("trash", "restore", "--model", selected)
    # A changed registry label must never be presented as a sealed fact.
    renamed = json.loads(registry.read_bytes())
    renamed["trash"][0]["original"]["name"] = "not-the-original"
    registry.write_text(json.dumps(renamed))
    cli(*restore, "--dry-run", fail=True)
    registry.write_text(json.dumps(prior))
    receipt = cli(*restore, "--yes")
    # Restore only the pre-commit registry. Keep the actual receipt, files
    # and directory identity after the successful rename.
    live = drive / "models" / item["original"]["location"]
    stamp = live.stat()
    prior["pending"][vid] = dict(operation=receipt["operation_id"], undo=True, item=item,
                                 device=stamp.st_dev, inode=stamp.st_ino)
    registry.write_text(json.dumps(prior))
    before = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
    history = cli("log")["history"]
    assert history[-1][0] == receipt["operation_id"]
    assert [m["id"] for m in cli("list")["models"]] == [selected]
    assert before == {p: p.stat().st_mtime_ns for p in root.rglob("*")}
    mismatch = json.loads(registry.read_bytes())
    mismatch["pending"][vid]["item"]["from_add"] = not from_add
    registry.write_text(json.dumps(mismatch))
    cli("log", fail=True)
    for field, value in [("total_bytes", 0), ("name", "different")]:
        tampered = json.loads(json.dumps(prior))
        tampered["pending"][vid]["item"]["original"][field] = value
        tampered["trash"][0]["original"][field] = value
        registry.write_text(json.dumps(tampered))
        cli("log", fail=True)
    registry.write_text(json.dumps(dict(prior, trash=[item, item, other])))
    cli("log", fail=True)
    registry.write_text(json.dumps(prior))
    cli("undo", "--yes")
    assert sorted(m["id"] for m in cli("list")["models"]) == sorted([selected, mid])
    assert not json.loads(registry.read_bytes())["trash"]
    assert live.stat().st_ino == stamp.st_ino


for undo_add in (False, True):
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), undo_add)
print("Interrupted selected restores preserve other trash and verify the sealed model")
