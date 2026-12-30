"""Disposable signed look-only grants for the offline helper evaluation."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from unittest.mock import patch
from uuid import UUID

import delegation
from https_gate import BIN, REV, tls


REPO = "maker/demo"


def _env(root):
    return dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RELIQUARY_OFFLINE="1", NO_COLOR="1")


def _cli(root, vault, *args):
    result = subprocess.run([BIN, "--json", "--vault", vault, *args], env=_env(root),
                            stdin=subprocess.DEVNULL, capture_output=True, timeout=45, check=True)
    return json.loads(result.stdout)["data"]


def _job(root, model):
    env = _env(root)
    with delegation.client(env, root / "drive", "--level", "save", "--copy-to", root / "past-copy") as (call, _):
        saved, = call("list_models", {})["models"]
        assert saved["model_id"] == model
        ticket = call("plan_copy", dict(model_id=model))["plan_id"]
        call("request_approval", dict(plan_id=ticket))
        delegation.approve(env, ticket, ticket, 0)
        job = call("apply_plan", dict(plan_id=ticket))
        deadline = time.monotonic() + 30
        while True:
            state = call("get_job", job)["state"]
            if state == "succeeded":
                break
            assert state in ("preflight", "applying") and time.monotonic() < deadline
            time.sleep(.05)
        delegation.wait_for_worker_exit(root / "home", ticket)
        # The live MCP job ID is session-scoped. Ask takes the signed ticket.
        assert set(job) == {"job_id"} and job["job_id"] != ticket
    return ticket


def _cached(root):
    endpoint = f"/api/models/{REPO}/revision/{REV}?blobs=true"
    calls = []
    body = b"fixture archive metadata only"

    class Metadata(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            calls.append((self.path, "Authorization" in self.headers))
            if calls[-1] != (endpoint, False):
                self.send_error(403)
                return
            item = dict(rfilename="example.bin", size=len(body),
                        lfs=dict(size=len(body), sha256=sha256(body).hexdigest()))
            raw = json.dumps(dict(id=REPO, sha=REV, private=False, gated=False,
                                  cardData=dict(license="custom"), siblings=[item])).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

    with tempfile.TemporaryDirectory(dir=root) as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Metadata) as origin:
        certs = Path(tmp)
        origin.socket = tls(certs).wrap_socket(origin.socket, server_side=True)
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"), RLQ_FIXTURE_PORT=str(origin.server_port),
                   RLQ_FIXTURE_CA=(certs / "ca.pem").read_text())
        thread = threading.Thread(target=origin.serve_forever, daemon=True)
        thread.start()
        try:
            with delegation.client(env, root / "drive", "--level", "save", "--allow-save",
                                   f"{REPO}@{REV}", "--disclose-to", "huggingface.co") as (call, _):
                ticket = call("plan_save", dict(repo=REPO, revision=REV))["plan_id"]
                call("request_approval", dict(plan_id=ticket))
        finally:
            origin.shutdown()
            thread.join(timeout=5)
        assert not thread.is_alive() and calls and set(calls) == {(endpoint, False)}
    return ticket


def prepare(root: Path):
    if not __debug__ or not BIN.is_file() or b"RLQ_FIXTURE_PORT" not in BIN.read_bytes():
        raise RuntimeError("Requires enabled assertions and target/fixture-rlq built with fixture-hub")
    if root.resolve(strict=True) != root or root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o077:
        raise RuntimeError("Expected a private disposable root")
    scenario = root / "scenario"
    scenario.mkdir(mode=0o700)
    for name in ("drive", "backup", "past-copy"):
        _cli(scenario, scenario / name, "vault", "create", "--name", name, "--yes")
    for name in ("sample", "selected"):
        folder = scenario / name
        folder.mkdir(mode=0o700)
        (folder / "fixture.txt").write_text(name, encoding="utf-8")
    model = _cli(scenario, scenario / "drive", "add", scenario / "sample", "--name", "sample", "--yes")["model_id"]
    with patch.object(delegation, "BIN", BIN):
        job = _job(scenario, model)
        save = _cached(scenario)
    assert len({model, job, save}) == 3
    assert all(str(UUID(value)) == value and UUID(value).version == 7 for value in (model, job, save))
    return dict(RLQ_TRIAL_MODEL=model, RLQ_TRIAL_JOB=job, RLQ_TRIAL_SAVE=save)


def exercise():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        ids = prepare(root)
        scenario = root / "scenario"
        grants = ["--allow-inventory", "--allow-log", "--copy-to", scenario / "backup",
                  "--add-from", scenario / "selected", "--allow-job", ids["RLQ_TRIAL_JOB"],
                  "--cached-save", ids["RLQ_TRIAL_SAVE"]]
        report = _cli(scenario, scenario / "drive", "ask", "sample", "--with", "lmstudio",
                      "--local-model", "demo", "--disclose-to", "127.0.0.1:1234", "--dry-run", *grants)
        assert not report["execution"] and not report["disclosed"]
        assert {"get_job", "get_log", "plan_copy", "plan_save", "plan_add"} <= set(report["permitted"])
        with delegation.client(_env(scenario), scenario / "backup") as (call, _):
            assert call("list_models", {})["models"] == []
        try:
            prepare(root)
        except FileExistsError:
            pass
        else:
            raise AssertionError("Reused a trial directory")
        print("Fresh backup, completed signed job and offline helper grants verified")


if __name__ == "__main__":
    exercise()
