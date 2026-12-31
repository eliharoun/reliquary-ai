"""Exercise private job reviews and one-use stop requests in a disposable profile."""
import json
from pathlib import Path
import subprocess
import tempfile
import time

from delegation import BIN, approve, client, wait_for_worker_exit


def exercise(root):
    home = root / "profile"
    drive = root / "drive"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")
    source = root / "sentinel"
    source.mkdir()
    with (source / "payload").open("wb") as f:
        f.truncate(16 << 20)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, text=True
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert str(root) not in line and "sentinel" not in line
            reply = json.loads(line)
            assert reply.get("error") == error, reply
            return reply.get("result")

        assert send("jobs") == dict(jobs=[], unavailable=0, next_offset=None)
        empty = dict(approvals=[], unavailable=0, next_offset=None)
        assert send("approvals") == empty
        send("approvals", offset="-1", error="INVALID_INPUT")
        send("approvals", confirmation="yes", error="INVALID_INPUT")
        assert not home.exists()
        send("jobs", offset="-1", error="INVALID_INPUT")
        send("jobs", caller="cli", error="INVALID_INPUT")
        subprocess.run([BIN, "--vault", drive, "vault", "create", "--yes"],
                       env=env, capture_output=True, check=True)
        def launch(call):
            plan = call("plan_add", {})["plan_id"]
            call("request_approval", dict(plan_id=plan))
            before = {p.name: p.stat().st_mtime_ns for p in home.iterdir()}
            page = send("approvals", offset="0")
            row, = page["approvals"]
            assert set(row) == {"plan_id", "action", "effect", "network", "expires_at"}
            assert row["plan_id"] == plan and row["action"] == "add"
            assert row["network"] is False and row["expires_at"] > time.time()
            assert page["unavailable"] == 0 and page["next_offset"] is None
            assert send("approvals", offset="32") == empty
            assert before == {p.name: p.stat().st_mtime_ns for p in home.iterdir()}
            approve(env, plan, plan, 0)
            assert send("approvals") == empty
            job = call("apply_plan", dict(plan_id=plan))
            return plan, job["job_id"]

        with client(env, drive, "--level", "save", "--add-from", source) as (call, _):
            args = dict(plan_id=call("plan_add", {})["plan_id"])
            call("request_approval", args)
            ticket = dict(id=args["plan_id"])
            row, = send("approvals")["approvals"]
            send("approvalestimate", "SOURCE_RESTRICTED", **ticket)
            review = send("declinereview", **ticket)
            assert review["summary"] == row and set(review) == {"binding", "summary"}
            assert len(bytes.fromhex(review["binding"])) == 32
            fields = dict(**ticket, typed=args["plan_id"], binding=review["binding"])
            send("cancel")
            send("decline", "PLAN_USED", **fields)
            for key, value in [("binding", "0" * 64), ("id", "other"), ("typed", "yes"), ("extra", "1")]:
                assert send("declinereview", **ticket) == review
                error = {"typed": "CANCELLED", "extra": "INVALID_INPUT"}.get(key, "PLAN_CHANGED")
                send("decline", error, **dict(fields, **{key: value}))
                send("decline", "PLAN_USED", **fields)
                assert send("approvals")["approvals"] == [row]
            assert send("declinereview", **ticket) == review
            assert send("decline", **fields) is True
            send("decline", "PLAN_USED", **fields)
            send("declinereview", "PLAN_USED", **ticket)
            assert send("approvals") == empty
            call("apply_plan", args, True)
            assert not (home / f"agent-{args['plan_id']}.claimed").exists()
            # Stop as soon as the worker has published a reviewable claim.
            # Sealing and stopping compete for one exclusive transfer gate.
            # Never spend that window exercising unrelated rejection cases.
            pid, job = launch(call)
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
            row = send("job", plan=pid)
            assert row["caller"].startswith("mcp.save.") and row["job_id"] == job
            assert row["action"] == "add" and row["plan_id"] == pid
            assert row["state"] == "preflight" or (
                row["state"] == "applying" and row["phase"] == "copying"
            ), row
            stopped = send("stopjob", confirmation=job)
            assert stopped["job_id"] == job and stopped["state"] in ("cancelling", "cancelled")
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
            wait_for_worker_exit(home, pid)
            assert send("job", plan=pid)["state"] == "cancelled"
            send("stopjob", confirmation=job, error="SOURCE_RESTRICTED")
            assert not send("jobs", offset="32")["jobs"]
        # A separate vault keeps completion independent of the cancelled write.
        # Its job must succeed despite all the invalid stop requests below.
        second = root / "second"
        subprocess.run([BIN, "--vault", second, "vault", "create", "--yes"],
                       env=env, capture_output=True, check=True)
        with client(env, second, "--level", "save", "--add-from", source) as (call, _):
            pid, job = launch(call)
            assert send("job", plan=pid)["job_id"] == job
            assert send("approvals") == empty
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
            send("job", plan=pid)
            send("stopjob", confirmation="wrong", error="CANCELLED")
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
            send("job", plan=pid)
            assert send("jobs")["jobs"][0]["job_id"] == job
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
            send("job", plan=pid)
            send("stopjob", confirmation=job, plan=pid, error="INVALID_INPUT")
            send("stopjob", confirmation=job, error="PLAN_CHANGED")
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            row = send("job", plan=pid)
            if row["state"] != "preflight" and row["state"] != "applying":
                break
            time.sleep(.05)
        assert row["state"] == "succeeded" and row["completed_bytes"] == 16 << 20, row
        send("stopjob", confirmation=job, error="SOURCE_RESTRICTED")
        drive.rename(root / "disconnected")
        listing = send("jobs")
        assert listing["unavailable"] == 1 and [r["job_id"] for r in listing["jobs"]] == [job]
        second.rename(root / "also-disconnected")
        listing = send("jobs")
        assert not listing["jobs"] and listing["unavailable"] == 2
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Private gallery jobs, progress, stop confirmation and disconnected vault passed")
