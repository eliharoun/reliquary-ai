"""Interrupt Ollama preflight and check the attempted tag locally. Never complete the probe."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import shutil
import signal
import subprocess
import tempfile
import threading

from gallery_helper_live import offline
from gallery_loaded import write_loaded_ollama
from local_chat import weights

ADDRESS = "127.0.0.1:11434"


def snapshot(folder):
    return {
        path.relative_to(folder): (path.stat().st_ino, path.stat().st_mtime_ns,
                                   path.read_bytes() if path.is_file() else None)
        for path in folder.rglob("*")
    }


def check_recovery(worker, send, plan, store, data, case):
    def response():
        while True:
            reply = json.loads(worker.stdout.readline())
            if "event" not in reply:
                return reply

    assert response() == {"error": "CANCELLED", "recoverable": True}
    drive, model, attempt = plan["vault_id"], plan["input"]["model"], plan["plan_id"]
    request = dict(drive=drive, model=model, attempt=attempt, folder=str(store))
    # Emulate leftovers after an uncertain import. A different matching tag
    # must never substitute for the attempted tag, even when it is unique.
    write_loaded_ollama(store, model, data)
    if case != "missing":
        payload = data if case != "different" else data[:-1] + bytes([data[-1] ^ 1])
        write_loaded_ollama(store, attempt, payload)
    if case == "corrupt":
        blob = store / "blobs" / ("sha256-" + sha256(data).hexdigest())
        blob.write_bytes(b"x" * len(data))
    elif case == "malformed":
        (store / "manifests/registry.ollama.ai/reliquary" / attempt / "latest").write_bytes(b"{")
    submitted = request.copy()
    if case == "wrong-folder":
        submitted["folder"] = str(shutil.copytree(store, store.with_name("other")))
    elif case == "wrong-drive":
        submitted["drive"] = attempt
    elif case == "wrong-model":
        submitted["model"] = attempt
    elif case == "pin":
        pin, = (store.parent / "state").glob("*-" + model + ".pin")
        held = pin.rename(pin.with_suffix(".held"))
        shutil.copy2(held, pin)
    elif case == "vault":
        vault = store.parent / "vault"
        held = vault.rename(store.parent / "held-vault")
        shutil.copytree(held, vault)
    elif case == "wrong-attempt":
        submitted["attempt"] = model
    elif case == "replaced":
        moved = store.rename(store.with_name("moved"))
        shutil.copytree(moved, store)
    elif case == "cancel":
        send("cancel")
        assert response() == {"result": None}

    before = snapshot(store.parent)
    send("ollamarecover", **submitted)
    reply = response()
    expected = dict(drive=drive, model=model, attempt=attempt, matched=case in ("match", "replay"))
    if case in ("match", "replay"):
        assert reply == {"result": expected}, reply.get("error")
    elif case in ("missing", "corrupt", "malformed", "different"):
        assert reply == {"result": expected} or set(reply) == {"error"}
    else:
        assert set(reply) == {"error"}

    # A local check cannot continue into a provider review or replay approval.
    if case == "match":
        send("providercheck", drive=drive, model=model, engine="ollama", mode="copy",
             context=512, index="0")
        assert set(response()) == {"error"}
    send("ollamarecover", **request)
    assert set(response()) == {"error"}
    send("approve", hash=plan["plan_hash"], confirmation=ADDRESS)
    assert set(response()) == {"error"}
    assert snapshot(store.parent) == before


def exercise(root, stop, recovery=None):
    vault, state, store = root / "vault", root / "state", root / "models"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state))
    drive = offline(vault, env, "vault", "create", "--yes")["vault_id"]
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "sample.gguf").write_bytes(data)
    model = offline(vault, env, "add", source, "--source", "folder-chat", "--yes")["model_id"]
    blobs = store / "blobs"
    store.mkdir(mode=0o700)
    blobs.mkdir(mode=0o700)
    waiting, closed = threading.Event(), threading.Event()
    seen = []

    class Listener(ThreadingHTTPServer):
        allow_reuse_port = False
        connections = 0

        def get_request(self):
            connection = super().get_request()
            self.connections += 1
            return connection

        def handle_error(self, request, client_address):
            seen.append("invalid")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def respond(self, kind, code, payload=b""):
            assert self.headers.get("Host") == ADDRESS
            assert not any(self.headers.get(k) for k in ("Authorization", "Cookie", "Transfer-Encoding"))
            seen.append(kind)
            if len(seen) == stop:
                self.connection.settimeout(10)
                waiting.set()
                try:
                    assert self.connection.recv(1) == b""
                except ConnectionResetError:
                    pass
                closed.set()
                return
            assert len(seen) < stop
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def do_GET(self):
            payload = {"/api/version": b'{"version":"0.35.1"}', "/api/tags": b'{"models":[]}'}[self.path]
            self.respond(self.path, 200, payload)

        def do_HEAD(self):
            assert re.fullmatch("/api/blobs/sha256:[0-9a-f]{64}", self.path)
            digest = self.path.split(":")[1]
            blob = blobs / ("sha256-" + digest)
            if blob.exists():
                nonce = blob.read_bytes()
                assert len(nonce) == 32 and sha256(nonce).hexdigest() == digest
                self.respond("present", 200)
            else:
                self.respond("absent", 404)

    with Listener(("127.0.0.1", 11434), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
                try:
                    def send(op, **fields):
                        print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
                    send("list", drive=drive)
                    assert json.loads(worker.stdout.readline())["result"]["collection"]["id"] == drive
                    send("ollamaimport", drive=drive, model=model, folder=str(store), context=512)
                    review = json.loads(worker.stdout.readline())
                    assert "result" in review, review.get("error")
                    plan = review["result"]
                    assert plan["destination"] == ADDRESS + "/reliquary/" + plan["plan_id"]
                    assert plan["files"] == [dict(path="weights.gguf", sha256=sha256(data).hexdigest(), size=len(data))]
                    assert plan["input"]["model"] == model and plan["vault_id"] == drive and not seen
                    send("approve", hash=plan["plan_hash"], confirmation=ADDRESS)
                    assert waiting.wait(timeout=15) and not closed.is_set()
                    if recovery is None:
                        worker.stdin.close()
                    else:
                        worker.send_signal(signal.SIGUSR1)
                    assert closed.wait(timeout=2), "Import continued after interruption"
                    if recovery is not None:
                        check_recovery(worker, send, plan, store, data, recovery)
                        worker.stdin.close()
                    assert worker.wait(timeout=10) == 0
                    replies = [json.loads(line) for line in worker.stdout]
                    if recovery is None:
                        assert [r for r in replies if "event" not in r] == [{"error": "CANCELLED"}]
                    else:
                        assert not replies and server.connections == 1
                finally:
                    if worker.poll() is None:
                        worker.kill()
                        worker.wait(timeout=5)
        finally:
            server.shutdown()
            thread.join()
    assert seen == ["/api/version", "/api/tags", "absent", "present", "absent", "/api/version"][:stop]
    if recovery is None:
        assert list(store.rglob("*")) == [blobs]
    assert not list(state.glob("session-*"))
    assert offline(vault, env, "check", model, "--no-repair")["intact"]


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Requires enabled assertions")
    for phase in (1, 4, 6):
        with tempfile.TemporaryDirectory() as folder:
            exercise(Path(folder).resolve(), phase)
    print("Lost gallery owner cancelled import before copy, during nonce check and after staging")
    for case in ("match", "replay", "missing", "different", "corrupt", "malformed", "wrong-folder", "wrong-attempt",
                 "wrong-drive", "wrong-model", "pin", "vault", "replaced", "cancel"):
        with tempfile.TemporaryDirectory() as folder:
            exercise(Path(folder).resolve(), 1, case)
    print("Interrupted import allowed only a one-use local comparison of the exact attempted tag")
