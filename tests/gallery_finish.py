"""Exercise the desktop's recovery of interrupted permanent model deletions."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def moves_binary():
    result = subprocess.run(
        ["cargo", "test", "--offline", "--locked", "-p", "rlq-actions", "--test", "moves",
         "--no-run", "--message-format=json"],
        env=dict(os.environ, CARGO_INCREMENTAL="0"), check=True, stdout=subprocess.PIPE,
    )
    executable, = (
        artifact["executable"] for artifact in map(json.loads, result.stdout.splitlines())
        if artifact.get("reason") == "compiler-artifact" and artifact["target"]["name"] == "moves"
        and artifact.get("executable")
    )
    return Path(executable)


def environment(root):
    return dict(HOME=str(root), RELIQUARY_HOME=str(root / "local"), RELIQUARY_OFFLINE="1")


def cli(root, *args, drive="vault"):
    result = subprocess.run(
        ["target/debug/rlq", "--json", "--vault", root / drive, *args],
        env=environment(root), stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
        check=True,
    )
    return json.loads(result.stdout)["data"]


def interrupted(root, moves, *, phase="delete-retired"):
    """Create a disposable vault and exit at an exact moves.rs deletion event."""
    if not __debug__ or not root.is_absolute() or any(root.iterdir()):
        raise ValueError("Expected an empty absolute fixture directory and enabled assertions")
    if phase not in ("delete-staged", "delete-retired", "delete-finished"):
        raise ValueError("Unknown deletion boundary")

    def stop(plan, boundary):
        # The moves integration test runs a CLI plan in the same offline context.
        # No polling or test-only interruption switch in the shipping binaries.
        (root / "plan").write_text(json.dumps(plan))
        child = subprocess.run(
            [moves, "--exact", "permanent_batch_crashes"],
            env=dict(environment(root), RLQ_TEST_DISPOSAL_CHILD=str(root), RLQ_TEST_PHASE=boundary),
            stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
        )
        assert child.returncode == 77, (boundary, child.returncode, child.stdout, child.stderr)

    drive = cli(root, "vault", "create", "--yes")["vault_id"]
    source = root / "sample"
    source.mkdir()
    (source / "weights.bin").write_bytes(b"private-sentinel")
    model = cli(root, "add", source, "--yes")["model_id"]
    plan = cli(root, "remove", model, "--now", "--dry-run")
    assert plan["permanent"] and plan["vault_id"] == drive
    stop(plan, "delete-staged" if phase == "delete-staged" else "delete-retired")
    stage = root / "vault/.reliquary/staging" / f'delete-{plan["plan_id"]}-{model}'
    assert (stage / "files/weights.bin").read_bytes() == b"private-sentinel"
    if phase == "delete-finished":
        stop(cli(root, "trash", "finish", "--model", model, "--dry-run"), phase)
        assert not stage.exists()
    assert cli(root, "trash", "list")["interrupted_deletions"] == [dict(vault=drive, model=model)]
    return drive, model, stage


def exercise(root, moves, phase, *, empty_folder=False):
    drive, model, stage = interrupted(root, moves, phase=phase)
    if empty_folder:
        # A stop after the last file unlink still leaves the original
        # staging directory. The review must not call this record-only.
        assert phase == "delete-retired"
        for file in stage.rglob("*"):
            if file.is_file():
                file.unlink()
        assert stage.is_dir()
    other = cli(root, "vault", "create", "--yes", drive="other")["vault_id"]
    catalogue = root / "local/drives.json"
    original = catalogue.read_bytes()
    absent = phase == "delete-finished"

    def snapshot(base):
        return {path: path.lstat().st_mtime_ns for path in base.rglob("*")}

    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=environment(root), text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert "private-sentinel" not in line
                if op == "finishdeletion":
                    assert str(root) not in line and "model_removals" not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve" and not error
                    continue
                assert reply.get("error") == error, (phase, op, reply.get("error"), error)
                return reply.get("result")

        def review():
            plan = send("finishdeletion", model=model)
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["input"] == dict(action="finish_deletion", model=model)
            assert plan["permanent"] and plan["offline"] and not plan.get("deletions")
            assert not any(plan[k] for k in ("network", "execution", "disclosure", "trust_change"))
            if absent:
                assert plan["destination"] == "RELIQUARY_HOME/drives.json"
            else:
                assert plan["destination"] == f"VAULT/.reliquary/staging/{stage.name}"
            expected = [
                dict(path=path.relative_to(stage).as_posix(), size=path.stat().st_size,
                     sha256=sha256(path.read_bytes()).hexdigest())
                for path in sorted(stage.rglob("*")) if path.is_file()
            ]
            assert plan["files"] == expected
            return plan

        before = snapshot(root)
        assert send("list", drive=other)["collection"]["interrupted_deletions"] == []
        send("finishdeletion", model=model, error="NOT_FOUND")
        current = send("list", drive=drive)["collection"]
        assert current["interrupted_deletions"] == [model] and not current["models"]
        for fields in ({}, dict(model="../outside"), dict(model=model, drive=other),
                       dict(model=model, folder=str(stage))):
            send("finishdeletion", **fields, error="INVALID_INPUT")
        send("finishdeletion", model=other, error="NOT_FOUND")
        pending = review()
        assert len(pending["files"]) == (0 if absent or empty_folder else 10)
        send("cancel")
        send("approve", hash=pending["plan_hash"], confirmation=model, error="PLAN_USED")
        for fields, error in [
            ({}, "SOURCE_RESTRICTED"),
            (dict(confirmation=drive), "INVALID_INPUT"),
            (dict(confirmation=model, hash="wrong"), "PLAN_CHANGED"),
        ]:
            plan = review()
            approval = dict(hash=plan["plan_hash"])
            send("approve", **{**approval, **fields}, error=error)
            send("approve", **approval, confirmation=model, error="PLAN_USED")
        assert snapshot(root) == before

        if phase == "delete-retired" and not empty_folder:
            # A recreated parent has the right name but cannot satisfy the
            # original signed selection. Neither tree may be deleted.
            pending = review()
            group, = (root / "vault/models").iterdir()
            moved = root / "original-group"
            group.rename(moved)
            group.mkdir(mode=0o700)
            before = snapshot(root)
            send("approve", hash=pending["plan_hash"], confirmation=model, error="CHECK_INCOMPLETE")
            assert snapshot(root) == before
            assert (stage / "files/weights.bin").read_bytes() == b"private-sentinel"
            send("finishdeletion", model=model, error="CHECK_INCOMPLETE")
            group.rmdir()
            moved.rename(group)
            # A corrupted signed ticket is never enough to resume an unlink.
            data = json.loads(original)
            data["model_removals"][f"{drive}/{model}"][1] += " "
            catalogue.write_text(json.dumps(data))
            before = snapshot(root)
            send("finishdeletion", model=model, error="CHECK_INCOMPLETE")
            assert snapshot(root) == before
            catalogue.write_bytes(original)
            pending = review()
            # Simulate one more unlink after review, requiring a smaller fresh plan.
            (stage / "files/weights.bin").unlink()
            before = snapshot(root)
            send("approve", hash=pending["plan_hash"], confirmation=model, error="PLAN_CHANGED")
            assert snapshot(root) == before and len(review()["files"]) == 9
        if absent:
            pending = review()
            stage.mkdir(mode=0o700)
            foreign = stage / "unrelated"
            foreign.write_bytes(b"keep")
            before = snapshot(root)
            send("approve", hash=pending["plan_hash"], confirmation=model, error="CHECK_INCOMPLETE")
            assert snapshot(root) == before and foreign.read_bytes() == b"keep"
            stage.rename(root / "unrelated")

        assert catalogue.read_bytes() == original
        untouched = snapshot(root / "other")
        fresh = review()
        approved = dict(hash=fresh["plan_hash"], confirmation=model)
        receipt = send("approve", **approved)
        assert receipt["operation_id"] == fresh["plan_id"]
        assert not stage.exists() and snapshot(root / "other") == untouched
        assert (root / "sample/weights.bin").read_bytes() == b"private-sentinel"
        if absent:
            assert (root / "unrelated/unrelated").read_bytes() == b"keep"
        send("approve", **approved, error="PLAN_USED")
        assert send("list", drive=drive)["collection"]["interrupted_deletions"] == []
        send("finishdeletion", model=model, error="NOT_FOUND")
        assert cli(root, "trash", "list")["interrupted_deletions"] == []
        assert json.loads(catalogue.read_bytes())["history"][-1] == [fresh["plan_id"], "trash.finish", drive]
        worker.stdin.close()
        assert worker.wait(timeout=15) == 0


if __name__ == "__main__":
    binary = Path(sys.argv[1]) if len(sys.argv) > 1 else moves_binary()
    for crash in ("delete-staged", "delete-retired", "delete-finished"):
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), binary, crash)
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), binary, "delete-retired", empty_folder=True)
    print("Gallery deletion recovery passed before and after retirement and after final unlink")
