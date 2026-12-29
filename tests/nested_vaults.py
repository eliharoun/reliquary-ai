"""Refuse new vaults and existing backup targets inside protected trees."""
import json
from pathlib import Path
import subprocess
import tempfile

from portable_verify import sample


def exercise(root):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), RELIQUARY_OFFLINE="1")

    def cli(vault, *args, code=0):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
        )
        assert result.returncode == code, (vault, args, code, result.returncode, result.stdout[:200])
        return json.loads(result.stdout)["error" if code else "data"]

    def snapshot(tree):
        return {p: (p.stat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for p in [tree, *tree.rglob("*")]}

    def refuse(tree, vault, *args):
        before = snapshot(tree)
        for flag in ("--dry-run", "--yes"):
            error = cli(vault, *args, flag, code=2)
            assert error["code"] == "INVALID_INPUT", error
            assert snapshot(tree) == before

    source, spare, origin = (root / name for name in ("source", "spare", "inert"))
    create = ("vault", "create")
    cli(source, *create, "--yes")
    origin.mkdir()
    (origin / "sample").write_bytes(b"probe")
    mid = cli(source, "add", origin, "--yes")["model_id"]
    sealed, = (source / "models/inert").iterdir()
    refuse(source, source / "nested", *create)
    refuse(source, sealed / "files/hidden", *create)
    cli(source, "check", mid, "--no-repair")

    # The portable sample is absent from this profile. Losing its descriptor
    # must not turn a vault into an acceptable destination.
    model, _ = sample(root)
    outer = root / "vault"
    refuse(outer, outer / "models/nested", *create)
    (outer / ".reliquary/vault.json").unlink()
    refuse(outer, outer / "nested", *create)
    detached = model.rename(root / "detached")
    refuse(detached, detached / "files/hidden", *create)

    # Keep the approved parent inode unchanged while a marker appears above it.
    clean = root / "clean"
    candidate = clean / "private/new"
    candidate.parent.mkdir(mode=0o700, parents=True)
    plan = root / "create-plan"
    plan.write_text(json.dumps(cli(candidate, *create, "--dry-run")))
    (clean / ".reliquary").mkdir()
    before = snapshot(clean)
    stale = cli(candidate, "--apply-plan", plan, "--yes", *create, code=4)
    assert stale["code"] == "PLAN_CHANGED" and snapshot(clean) == before

    # Simulate a previously created vault moved by another application.
    # Forget its old registration so a catalogue mismatch cannot mask the test.
    target_id = cli(spare, *create, "--yes")["vault_id"]
    disconnected = spare.rename(root / "disconnected")
    substitute = root / "SPARE"
    substitute.mkdir(mode=0o700)
    refuse(substitute, substitute / "nested", *create)
    substitute.rmdir()
    disconnected.rename(spare)
    cli(spare, "vault", "forget", target_id, "--yes")
    for tree, parent in [(outer, outer / "models"), (detached, detached / "files")]:
        moved = spare.rename(parent / "moved")
        refuse(tree, source, "copy", moved)
        refuse(tree, source, "copy", moved, "--model", mid)
        moved.rename(spare)

    # The target still has the approved descriptor and inode. Its parent
    # now contains another vault, so an old plan cannot start a writer.
    enclosure = root / "enclosure"
    enclosure.mkdir(mode=0o700)
    moved = spare.rename(enclosure / "moved")
    for args in [("copy", moved), ("copy", moved, "--model", mid)]:
        plan.write_text(json.dumps(cli(source, *args, "--dry-run")))
        marker = enclosure / ".reliquary"
        marker.mkdir()
        before = snapshot(enclosure)
        stale = cli(source, "--apply-plan", plan, "--yes", *args, code=4)
        assert stale["code"] == "PLAN_CHANGED" and snapshot(enclosure) == before
        marker.rmdir()
    moved.rename(spare)

    # A sibling on the same filesystem remains a valid (shared-volume) target.
    cli(source, "copy", spare, "--yes")
    saved, = (spare / "models/inert").glob("*/files/sample")
    assert saved.read_bytes() == b"probe"
    cli(source, "check", mid, "--no-repair")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp).resolve())
    print("Nested vault creation and backup refused without changing protected trees")
