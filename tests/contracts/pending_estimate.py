"""Check owner-only offline estimates using an existing private fixture request."""
import json
from pathlib import Path
import subprocess
import tempfile


def verify(root, vault, plan, repo, revision, size, native=False):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")
    args = ["approvals", "--estimate", plan]

    def private(raw):
        for secret in (str(root), repo, revision, "file.bin", "mcp.save.", "plan_hash"):
            assert secret not in raw

    def cli(*extra, refused=False):
        proc = subprocess.run(["target/debug/rlq", "--json", *args, *extra],
                              env=env, text=True, capture_output=True, timeout=20)
        private(proc.stdout + proc.stderr)
        if refused:
            assert proc.returncode != 0
            return
        assert proc.returncode == 0, proc.returncode
        data = json.loads(proc.stdout)
        assert data["action"] == "approvals.estimate"
        return data["data"]

    def stamps():
        return {p: (s.st_ino, s.st_mtime_ns, s.st_size)
                for p in root.rglob("*") for s in (p.stat(),)}

    before = stamps()
    with subprocess.Popen(["target/debug/examples/gallery"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as worker:
        def send(op="approvalestimate", rejected=False, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            raw = worker.stdout.readline()
            private(raw)
            packet = json.loads(raw)
            if rejected:
                assert packet.get("error") and not packet.get("result")
                return
            assert not packet.get("error"), packet.get("error")
            return packet["result"]

        item, = send("approvals")["approvals"]
        assert item["action"] == "save" and item["plan_id"] == plan
        report = send(id=plan)
        assert report == cli() and set(report) == {"summary", "estimate"}
        assert report["summary"] == item
        costs = report["estimate"]
        assert set(costs) == {"created_at", "files", "missing_count", "download_bytes",
                              "peak_bytes", "recovery_bytes", "index_bytes"}
        assert all(type(n) is int and n >= 0 for n in costs.values())
        assert costs["files"] == 1 and costs["download_bytes"] == size
        assert costs["peak_bytes"] >= size and 0 < costs["created_at"] < item["expires_at"]
        plain = subprocess.run(["target/debug/rlq", *args], env=env, text=True,
                               capture_output=True, timeout=20, check=True)
        private(plain.stdout + plain.stderr)
        assert plan in plain.stdout and "Historical save estimate" in plain.stdout
        cli("--offset", "0", refused=True)
        send(id=plan, confirmation="yes", rejected=True)
        send(id="invalid", rejected=True)
        assert before == stamps()
        if native:
            from gallery_host import compile_host
            with tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp).resolve()
                compile_host(folder, env)
                subprocess.run([folder / "preview", root, "--pending-estimate", plan],
                               env=env, check=True, timeout=120)
        detached = root / "detached"
        vault.rename(detached)
        try:
            send(id=plan, rejected=True)
            cli(refused=True)
        finally:
            detached.rename(vault)
        assert send(id=plan) == report
        review = send("declinereview", id=plan)
        assert send("decline", id=plan, binding=review["binding"], typed=plan)
        send(id=plan, rejected=True)
        cli(refused=True)
        assert not send("approvals")["approvals"]
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    print("Offline pending estimate parity, privacy, vault removal and settled refusal passed")
