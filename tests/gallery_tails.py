"""Desktop review of unexpected bytes in a disposable, signed archive."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    home, vault, source, folder = (root / n for n in ("home", "vault", "sample", "output"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(*args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", vault, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=30,
        )
        return json.loads(result.stdout)["data"]

    def snapshot(path):
        return {p: (p.stat().st_size, p.stat().st_mtime_ns) for p in path.rglob("*")}

    folder.mkdir(mode=0o700)
    source.mkdir()
    (source / "data").write_bytes(b"original" * 12000)
    (source / "empty").write_bytes(b"")
    drive = cli("vault", "create", "--yes")["vault_id"]
    mid = cli("add", source, "--yes")["model_id"]
    model, = (vault / "models/sample").iterdir()
    dest = folder / f"extra-{mid}"
    export = dict(op="exporttails", model=mid, folder=str(folder))
    discard = dict(op="discardtails", model=mid)
    tails = {"files/data": bytes(range(256)) * 300, "files/empty": b"private-sentinel",
             "repair/recovery.bin": b"recovery", "repair/index.bin": b"index",
             "repair/index.copy.bin": b"copy", "SHA256SUMS": b"extra sum"}
    original = {name: (model / name).read_bytes() for name in tails}

    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                raw = worker.stdout.readline()
                assert all(s not in raw for s in ("private-sentinel", str(home), str(source)))
                reply = json.loads(raw)
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"), error)
                    return reply.get("result")

        def approve(plan, typed, error=None):
            result = send("approve", hash=plan["plan_hash"], confirmation=typed, error=error)
            send("approve", hash=plan["plan_hash"], confirmation=typed, error="PLAN_USED")
            return result

        for request in (export, discard):
            send(**request, error="NOT_FOUND")
        send("list", drive=drive)
        for request in (export, discard):
            send(**request, error="INVALID_INPUT")
        for name, tail in tails.items():
            with (model / name).open("ab") as file:
                file.write(tail)
        before = snapshot(root)
        inspection = send("inspect", model=mid)
        assert inspection["issue"] == "DAMAGED"
        assert inspection["scan"]["long_files"] == len(tails)
        assert not inspection["scan"]["intact"]
        plans = [cli("recovery", "export-tails", mid, "--to", dest, "--dry-run"),
                 cli("recovery", "discard-tails", mid, "--dry-run")]
        for request, expected in zip((export, discard), plans):
            is_export = request == export
            typed = str(dest) if is_export else mid
            for bad in (dict(model="sample"), dict(model="../file"), dict(hash="ignored"),
                        dict(to=str(dest)), dict(confirmation=typed)):
                send(**{**request, **bad}, error="INVALID_INPUT")
            plan = send(**request)
            assert plan["caller"] == "desktop" and plan["offline"]
            assert not (plan["network"] or plan["execution"] or plan["trust_change"])
            assert plan["disclosure"] == is_export and plan["permanent"] != is_export
            assert plan["vault_id"] == drive and plan["files"] == expected["files"]
            assert {f["path"]: (f["size"], f["sha256"]) for f in plan["files"]} == {
                path: (len(tail), sha256(tail).hexdigest()) for path, tail in tails.items()}
            if is_export:
                assert plan["destination"] == typed and plan["copy_bytes"] == expected["copy_bytes"]
            else:
                assert plan["destination"] == "VAULT" and str(root) not in json.dumps(plan)
            send("cancel")
            approve(plan, typed, "PLAN_USED")
            approve(send(**request), None, "SOURCE_RESTRICTED")
            approve(send(**request), drive, "SOURCE_RESTRICTED" if is_export else "INVALID_INPUT")
            plan = send(**request)
            send("approve", hash="wrong", confirmation=typed, error="PLAN_CHANGED")
            send("approve", hash=plan["plan_hash"], confirmation=typed, error="PLAN_USED")
        assert before == snapshot(root)
        send("discardtails", model=mid, folder=str(folder), error="INVALID_INPUT")
        for path in ("relative", str(vault), str(home)):
            send("exporttails", model=mid, folder=path, error="INVALID_INPUT")
        held = send(**discard)
        send("inspect", model=mid)
        approve(held, mid, "PLAN_USED")
        held = send(**export)
        send("exporttails", model=mid, error="INVALID_INPUT")
        approve(held, str(dest), "PLAN_USED")

        # Same length, different bytes. Both approvals must fail before writing.
        empty = model / "files/empty"
        for request, typed in ((export, str(dest)), (discard, mid)):
            plan = send(**request)
            empty.write_bytes(b"x" * len(tails["files/empty"]))
            changed = snapshot(model)
            approve(plan, typed, "PLAN_CHANGED")
            assert changed == snapshot(model) and not dest.exists()
            empty.write_bytes(tails["files/empty"])
        target = model / "files/data"
        data = target.read_bytes()
        plan = send(**discard)
        target.write_bytes(b"X" + data[1:])
        damaged = snapshot(model)
        approve(plan, mid, "DAMAGED")
        send(**discard, error="DAMAGED")
        assert damaged == snapshot(model)
        target.write_bytes(data)

        # Approval is tied to the picked directory, not just its displayed text.
        plan = send(**export)
        folder.rename(root / "moved")
        folder.mkdir(mode=0o700)
        approve(plan, str(dest), "PLAN_CHANGED")
        assert not dest.exists() and not list((root / "moved").iterdir())
        before = snapshot(vault)
        approve(send(**export), str(dest))
        assert before == snapshot(vault)
        saved = snapshot(dest)
        send(**export, error="PLAN_CHANGED")
        manifest = (dest / "tails.json").read_text()
        assert str(root) not in manifest and "private-sentinel" not in manifest
        rows = json.loads(manifest)
        assert {r["path"] for r in rows} == set(tails)
        assert len(list(dest.iterdir())) == len(tails) + 1
        for row in rows:
            path = row["path"]
            blob = dest / row["file"]
            assert blob.parent == dest and blob.stat().st_mode & 0o177 == 0
            assert blob.read_bytes() == tails[path]
            assert row["offset"] == len(original[path])
            assert row["sha256"] == sha256(tails[path]).hexdigest()

        plan = send(**discard)
        approve(plan, mid)
        assert all((model / path).read_bytes() == prefix for path, prefix in original.items())
        assert snapshot(dest) == saved and cli("check", mid, "--no-repair")["intact"]
        assert send("inspect", model=mid)["scan"]["long_files"] == 0
        send(**discard, error="INVALID_INPUT")
        events = [json.loads(line) for p in (vault / ".reliquary/journal").glob("*.jsonl")
                  for line in p.read_bytes().splitlines()]
        assert str(root) not in json.dumps(events) and "private-sentinel" not in json.dumps(events)
        records = [e for e in events if e["operation"] == plan["plan_id"]]
        assert [e["phase"] for e in records] == ["intent", "completed"]
        assert all(e["inputs"] == [mid] and e["undo"] is None for e in records)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Desktop extra-byte inspection, export, permanent discard and safeguards passed")
