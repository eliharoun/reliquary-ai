"""Exercise the signed synthetic report supplied by the Rust test harness."""
import json
import os
from pathlib import Path
import re
import select
import subprocess
import sys
import tempfile

from report_cli import exercise


def run(home, ticket):
    root = home.parent
    if not (__debug__ and home.name == "private" and home.resolve() == home
            and root.parent == Path(tempfile.gettempdir()).resolve()
            and re.fullmatch(r"reports-test-[a-f0-9-]{36}", root.name)
            and re.fullmatch(r"[a-f0-9]{64}", ticket)):
        raise ValueError("Requires the disposable Rust fixture")
    folder, = (p for p in home.glob("comparison-*") if p.is_dir())
    assert (folder / "report.html").read_bytes() == b"<p>answer-sentinel</p>"
    assert (folder / "report.json").read_bytes() == b'{"prompt":"private-sentinel"}'
    finish = exercise(home)
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")
    binary = "target/debug/examples/gallery"

    def location_helper(state, expected):
        def resolve(data, success=False):
            reply = subprocess.run([binary, "--report-location"], text=True, env=env, input=data,
                                   capture_output=True, timeout=15)
            assert not reply.stderr
            if success:
                assert reply.returncode == 0
                assert json.loads(reply.stdout) == dict(id=ticket, state=state, path=str(expected))
            else:
                assert reply.returncode != 0 and not reply.stdout

        fields = dict(id=ticket, state=state)
        request = json.dumps(fields)
        resolve(request + "\n", True)
        stale = "trashed" if state == "saved" else "saved"
        for wrong in (dict(id=ticket), dict(state=state), dict(fields, path=str(home)),
                      dict(fields, id=folder.name), dict(fields, state=stale),
                      dict(fields, state="purging"), dict(fields, state=True)):
            resolve(json.dumps(wrong))
        for raw in ("", "{", "[]", request + "\n" + request,
                    request[:-1] + ',"id":"' + ticket + '"}'):
            resolve(raw)

    with subprocess.Popen([binary], text=True, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            assert select.select([worker.stdout], [], [], 30)[0]
            line = worker.stdout.readline()
            assert all(v not in line for v in ("sentinel", "comparison-", str(root),
                                              "report.html", "report.json", "prompt"))
            result = json.loads(line)
            assert result.get("error") == error, (op, result)
            return result.get("result")

        try:
            for value in ("+0", "00", "1", "-1", "100016"):
                send("reports", "INVALID_INPUT", offset=value)
            send("reports", "INVALID_INPUT", offset="0", path=str(home))
            send("reportreview", "INVALID_INPUT", id=ticket, action="purge")
            send("reportreview", "INVALID_INPUT", id=folder.name, action="trash")
            row, = send("reports", offset="0")["reports"]
            assert row["id"] == ticket and row["state"] == "saved"
            def locate(state):
                fields = dict(id=ticket, state=state)
                assert send("reportlocation", **fields) == fields
                stale = "trashed" if state == "saved" else "saved"
                send("reportlocation", "PLAN_CHANGED", id=ticket, state=stale)

            before = {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in home.rglob("*")}
            locate("saved")
            location_helper("saved", folder)
            for fields in (dict(id=ticket), dict(id=ticket, state="purging"),
                           dict(id=folder.name, state="saved"), dict(id=ticket, state="saved", path=str(home))):
                send("reportlocation", "INVALID_INPUT", **fields)
            assert before == {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in home.rglob("*")}
            for reason in ("cancel", "list", "location", "hash", "phrase", "path"):
                change = send("reportreview", id=ticket, action="trash")
                approval = dict(hash=change["hash"], confirmation="TRASH " + ticket)
                if reason == "cancel":
                    send("cancel")
                elif reason == "list":
                    send("reports", offset="0")
                elif reason == "location":
                    assert send("reportlocation", id=ticket, state="saved") == dict(id=ticket, state="saved")
                elif reason == "hash":
                    send("reportapply", "PLAN_CHANGED", **dict(approval, hash="a"*64))
                elif reason == "phrase":
                    send("reportapply", "CANCELLED", **dict(approval, confirmation="yes"))
                else:
                    send("reportapply", "INVALID_INPUT", **approval, path=str(home))
                send("reportapply", "PLAN_USED", **approval)
                assert folder.is_dir()
            native = os.environ.get("RLQ_NATIVE_REPORTS")
            for action in (("trash", "restore") if native else ("trash", "restore", "trash")):
                review = send("reportreview", id=ticket, action=action)
                approval = dict(hash=review["hash"], confirmation=action.upper()+" "+ticket)
                assert send("reportapply", **approval) == dict(id=ticket, action=action, done=True)
                send("reportapply", "PLAN_USED", **approval)
                if action == "trash":
                    locate("trashed")
                    location_helper("trashed", home / (".trash-" + folder.name))
            if not native:
                finish()
                assert send("reports", offset="0")["reports"] == []
                send("reportlocation", "NOT_FOUND", id=ticket, state="trashed")
        finally:
            worker.stdin.close()
            assert worker.wait(timeout=15) == 0
    if os.environ.get("RLQ_NATIVE_REPORTS"):
        from gallery_host import compile_host
        compile_host(root, env)
        subprocess.run([root / "preview", root, "--reports", ticket],
                       env={**os.environ, **env}, timeout=100, check=True)
    assert not list(home.rglob("report.json")) and not list(home.rglob("report.html"))
    print("Report privacy, cancellation, replay, recovery and permanent removal passed")


if __name__ == "__main__":
    run(Path(sys.argv[1]), sys.argv[2])
