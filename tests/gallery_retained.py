"""Run only from the disposable vault crash fixture with a signed retention receipt."""
import json
import os
from pathlib import Path
import subprocess
import sys


def check(root, vault, job):
    worker = Path("target/debug/examples/gallery").resolve(strict=True)
    with subprocess.Popen(
        [worker], text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        env=dict(HOME=str(root), RELIQUARY_HOME=str(root / "local"), RELIQUARY_OFFLINE="1"),
    ) as process:
        def send(op, *, error=None, **args):
            print(json.dumps(dict(op=op, **args)), file=process.stdin, flush=True)
            while True:
                reply = json.loads(process.stdout.readline())
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"))
                    return reply.get("result")

        plan = send("register", folder=str(root / vault))
        drive = send("approve", hash=plan["plan_hash"])["vault_id"]
        assert send("list", drive=drive)["collection"]["unfinished"] == [
            dict(action="staging", operation_id=job)
        ]
        send("discardrepair", job=job, folder=str(root), error="INVALID_INPUT")
        def review():
            plan = send("discardrepair", job=job)
            assert plan["permanent"] and plan["offline"] and not plan["network"]
            assert plan["vault_id"] == drive and plan["caller"] == "desktop"
            assert len(plan["files"]) == 2 and all(len(f["sha256"]) == 64 for f in plan["files"])
            return plan["plan_hash"]

        h = review()
        send("cancel")
        send("approve", hash=h, confirmation=job, error="PLAN_USED")
        send("approve", hash=review(), error="SOURCE_RESTRICTED")
        send("approve", hash=review(), confirmation=drive, error="INVALID_INPUT")
        h = review()
        send("approve", hash=h, confirmation=job)
        send("approve", hash=h, confirmation=job, error="PLAN_USED")
        assert not send("list", drive=drive)["collection"]["unfinished"]
        process.stdin.close()
        assert process.wait(timeout=5) == 0


if __name__ == "__main__":
    if not __debug__ or os.environ.get("RLQ_RETAINED_GALLERY_TEST") != "1":
        raise RuntimeError("Requires the disposable crash fixture")
    check(Path(sys.argv[1]), *sys.argv[2:])
