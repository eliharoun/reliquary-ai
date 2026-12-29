"""Exercise only disposable vaults through the desktop protocol."""

import json
import os
from pathlib import Path
import subprocess
import tempfile

worker = "target/debug/examples/gallery"
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    with subprocess.Popen(
        [worker],
        env={**os.environ, "RELIQUARY_HOME": str(root / "home")},
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:

        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=process.stdin, flush=True)
            while True:
                reply = json.loads(process.stdout.readline())
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"), error)
                    return reply.get("result")

        def approve(plan):
            assert (
                plan["caller"] == "desktop" and plan["offline"] and not plan["network"]
            )
            return send("approve", hash=plan["plan_hash"])

        assert send("list")["drives"] == [] and not (root / "home").exists()
        travel = dict(folder=str(root), name="Travel")
        plan = send("create", **travel)
        send("cancel")
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        send("create", **travel)
        send("approve", hash="changed", error="PLAN_CHANGED")
        assert not (root / "Travel").exists()
        approve(send("create", **travel))
        source = root / "source"
        source.mkdir()
        file = source / "weights.bin"
        file.write_bytes(b"one")
        save = dict(folder=str(source), name="cedar")
        drive = send("list")["collection"]["id"]
        plan = send("save", **save)
        file.write_bytes(b"two")
        send("approve", hash=plan["plan_hash"], error="PLAN_CHANGED")
        plan = send("save", **save)
        approve(plan)
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        data = send("list", drive=drive)["collection"]
        assert data["groups"][0]["at_risk"]
        model = data["models"][0]["id"]
        assert not send("inspect", model=model)["issue"]
        approve(send("create", folder=str(root), name="Archive"))
        other = next(
            d["id"] for d in send("list", drive=drive)["drives"] if d["id"] != drive
        )
        copy = send("copy", model=model, target=other)
        assert copy["backup"]["same_volume"]
        approve(copy)
        report = send("verify", model=model, target=other)
        assert (
            not report["independence_confirmed"] and report["copy_counts"][0]["at_risk"]
        )
        payload = next((root / "Travel").rglob("weights.bin"))
        payload.write_bytes(b"bad")
        assert send("inspect", model=model)["issue"] == "DAMAGED"
        assert payload.read_bytes() == b"bad"
        approve(send("create", folder=str(root), name="Spare"))
        spare = next(
            d["id"]
            for d in send("list", drive=drive)["drives"]
            if d["id"] not in (drive, other)
        )
        restore = send("copy", model=model, target=spare, donor=other)
        assert restore["backup"]["mode"] == "create"
        approve(restore)
        assert next((root / "Spare").rglob("weights.bin")).read_bytes() == b"two"
        assert payload.read_bytes() == b"bad"
        send("copy", model=model, target=spare, donor=other, error="PLAN_CHANGED")
        approve(send("repair", model=model))
        assert (
            payload.read_bytes() == b"two" and not send("inspect", model=model)["issue"]
        )
        send("destroy", model=model, error="INVALID_INPUT")
        process.stdin.close()
        assert process.wait(timeout=5) == 0
