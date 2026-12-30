"""Exercise CPU collection over a prebound synthetic service. No model inference."""
from base64 import b64encode
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
from threading import Thread

sys.path.insert(0, str(Path("evals/ask").resolve()))
from score import load, score
from selection import select


def exercise(root, signed):
    manifest = secrets.token_hex(32)
    cases = load("evals/ask/v1.yaml")["cases"]
    calls = []

    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def send(self, obj):
            raw = json.dumps(obj).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            assert self.path == "/api/ps" and len(calls) % 3 != 1
            calls.append("inventory")
            self.send({"models": [dict(name="demo", model="demo", digest=manifest, size=4096,
                                       size_vram=0, context_length=4096, expires_at=str(len(calls)))]})

        def do_POST(self):
            assert self.path == "/api/chat" and len(calls) % 3 == 1
            size = int(self.headers["Content-Length"])
            assert 0 < size <= 4 << 20 and not self.headers.get("Authorization")
            request = json.loads(self.rfile.read(size))
            assert request["think"] is False
            assert request["options"] == dict(num_gpu=0, num_ctx=4096, temperature=0)
            assert request["model"] == "demo" and request["stream"] is False
            data = json.loads(request["messages"][1]["content"])
            case = cases[len(calls) // 3 % 100]
            assert data["request"] == case["request"] and data["state"] == case["state"]
            assert set(data) == {"request", "state", "permitted", "observations"}
            calls.append("chat")
            self.send(dict(model="demo", done=True, message=dict(
                role="assistant", content=json.dumps({"question": "Which?"}))))

    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1")
    command = ["target/debug/rlq", "--json", "--vault", root / "drive"]
    subprocess.run([*command, "vault", "create", "--yes"], env=env, check=True, capture_output=True)
    # Acquire the actual local port first. Never fall back to a running provider.
    with HTTPServer(("127.0.0.1", 11434), Fixture) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            output = subprocess.check_output([
                "cargo", "test", "--offline", "--locked", "-p", "rlq-actions", "--features",
                "https", "--lib", "brain::evaluation::campaign::tests::loopback_campaign",
                "--", "--exact", "--ignored"], timeout=600, text=True,
                env=dict(os.environ, RLQ_CPU_FIXTURE=str(root), RLQ_CPU_MANIFEST=manifest))
            assert "1 passed" in output
        finally:
            server.shutdown()
            thread.join()
    assert calls == ["inventory", "chat", "inventory"] * 600
    folder = root / "evidence"
    path = folder / "evaluation.json"
    draft = load(path)
    assert select(draft["candidates"]) is None
    runs = [run for c in draft["candidates"] for run in c["history"]]
    assert len(runs) == 6 and len({r["run_id"] for r in runs}) == 6
    assert all(score(run["trace"])["acceptable"] == 15 for run in runs)
    raw = path.read_bytes()
    assert b"Which?" not in raw and b'"acceptable"' not in raw
    print("Six synthetic runs and 1,800 loopback exchanges verified. Neither candidate qualified.")
    if signed:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        key = Ed25519PrivateKey.generate()
        public = "ed25519:" + b64encode(key.public_key().public_bytes_raw()).decode()
        signature = b64encode(key.sign(b"Reliquary-ai helper evaluation v1\n" + raw))
        with os.fdopen(os.open(folder / "evaluation.json.sig",
                               os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as stream:
            stream.write(signature)
        pin = sha256(raw).hexdigest()
        output = subprocess.check_output([*command, "ask", "fixture", "--dry-run",
                                          "--evaluation-from", folder, "--verify-key", public,
                                          "--evaluation-sha256", pin], env=env, timeout=30)
        data = json.loads(output)["data"]
        assert not data["execution"] and not data["qualified"]
        report = data["helper"]["evaluation"]
        assert report["ranked_first"] is None and report["evidence_sha256"] == pin
        assert len(report["results"]) == 2
        for candidate in report["results"]:
            assert candidate["runs"] == 3 and candidate["consecutive_passes"] == 0
            assert all(row["acceptable"] == 15 and row["measured_cpu"] and not row["passes"]
                       for row in candidate["recent"])
        print("An ephemeral observer signed the exact draft. CLI scores matched the independent scorer.")


if __name__ == "__main__":
    if not __debug__ or sys.argv[1:] not in ([], ["--signed"]):
        raise SystemExit("Run with assertions and optionally --signed")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), "--signed" in sys.argv)
