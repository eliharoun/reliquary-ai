"""Observe a sealed public revision through a disposable TLS origin."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls

HEADER = json.dumps(dict(weights=dict(dtype="F16", shape=[2], data_offsets=[0,4]))).encode()
BODY = len(HEADER).to_bytes(8, "little") + HEADER + bytes(4)
MAIN = "2" * 40


class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        s = self.server
        s.calls.append((self.path, self.headers.get("Authorization")))
        if len(s.calls)==1 and getattr(s,"detach",None):
            s.detach.rename(getattr(s,"moved",s.detach.with_suffix(".detached")))
            if s.mode=="same-copy":
                shutil.copytree(s.moved,s.detach)
        if len(s.calls)==getattr(s,"replace_at",None):
            s.db.rename(s.db.with_suffix(".original"))
            s.db.write_bytes(s.db.with_suffix(".original").read_bytes())
            s.db.chmod(0o600)
            s.replaced = (s.db.stat().st_ino, s.db.read_bytes())
            if s.mode=="retry-swap":
                self.send_response(503)
                self.send_header("Content-Length","0")
                self.end_headers()
                return
        prefix = f"/api/models/{REPO}/revision/"
        if self.path == f"/{REPO}/resolve/{REV}/model.safetensors":
            self.send_response(206)
            self.send_header("Content-Range", f"bytes 0-{len(BODY)-1}/{len(BODY)}")
            data = BODY
        elif self.path in (prefix+"main?blobs=true", prefix+REV+"?blobs=true"):
            revision = MAIN if self.path == prefix+"main?blobs=true" else REV
            if revision == REV and s.mode not in ("available", "conflict"):
                self.send_response(302 if s.mode == "redirect" else 404)
                if s.mode == "redirect":
                    self.send_header("Location", prefix+"main?blobs=true")
                if s.mode != "generic":
                    self.send_header("X-Error-Code", "RevisionNotFound")
                if s.mode == "duplicate":
                    self.send_header("X-Error-Code", "RevisionNotFound")
                if s.mode == "html":
                    self.send_header("Content-Type", "text/html")
                if s.mode == "retry":
                    self.send_header("Retry-After", "0")
                if s.mode == "message":
                    self.send_header("X-Error-Message", "access required")
                if s.mode == "challenge":
                    self.send_header("WWW-Authenticate", "Bearer")
                data = {
                    "typed":b'{"error":"Revision not found"}',
                    "prompt":br'{"error":"Sign\u0020in to continue"}',
                    "oversized":b" "*4097+b"Access denied",
                    "malformed":b'{"error":',
                    "duplicate-key":b'{"error":"a","error":"b"}',
                    "gated":b'{"gated":true}',
                }.get(s.mode,b"")
            else:
                self.send_response(200)
                if revision == REV and s.mode == "conflict":
                    self.send_header("X-Error-Code", "RevisionNotFound")
                data = json.dumps(dict(id=REPO, sha=revision, private=False, gated=False, cardData=dict(license="mit"),
                    siblings=[dict(rfilename="model.safetensors", size=len(BODY),
                    lfs=dict(size=len(BODY), sha256=sha256(BODY).hexdigest()))])).encode()
        else:
            self.send_error(403)
            return
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def trial(root, s):
    drive = root/"vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), HF_TOKEN="sentinel",
               RLQ_FIXTURE_PORT=str(s.server_port), RLQ_FIXTURE_CA=(root/"ca.pem").read_text())

    def cli(*args, plain=False):
        p = subprocess.run([BIN, "--plain" if plain else "--json", "--vault", drive, *args],
                           env=env, capture_output=True, timeout=30)
        assert p.returncode == 0, (args, p.stdout[:450], p.stderr[:200])
        return p.stdout.decode() if plain else json.loads(p.stdout)["data"]

    cli("vault", "create", "--yes")
    cli("save", REPO, "--revision", REV, "--variant", "original", "--yes")
    snapshot = {p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    check = ("check", "--sources", "--yes")

    def observe(mode):
        s.mode = mode
        s.calls.clear()
        row, = cli(*check)["observations"]
        assert len(s.calls) == 2 and all(not a and p.startswith("/api/") for p,a in s.calls)
        assert row["target"]["pin"] == REV and row["revision"] == MAIN
        return row

    assert observe("available")["pin_available"] is True
    row = observe("missing")
    assert row["pin_available"] is False and row["changed"] and not row["uncertain"], row
    display = cli(*check, plain=True)
    assert "reports the saved revision missing" in display, display
    assert REV in display and MAIN in display and "Licence label mit" in display
    for mode in ("prompt", "oversized", "malformed", "duplicate-key", "gated", "generic", "duplicate", "challenge", "redirect", "html", "retry", "message", "conflict"):
        row = observe(mode)
        assert row["uncertain"] and row["pin_available"] is None and not row["changed"], (mode,row)
    assert observe("typed")["pin_available"] is False
    assert not observe("missing")["changed"]
    assert observe("available")["changed"]
    assert not observe("available")["changed"]
    assert [n["pin_available"] for n in cli("settings")["notices"]] == [False, True]
    s.db=root/"state"/"drives.json"
    for replace_at,s.mode in [(1,"available"),(2,"available"),(1,"retry-swap"),(2,"retry-swap")]:
        s.calls.clear()
        s.replace_at=replace_at
        r=subprocess.run([BIN,"--json","--vault",drive,*check],env=env,capture_output=True,timeout=30)
        assert len(s.calls)==replace_at, s.calls
        assert r.returncode!=0 and (s.db.stat().st_ino,s.db.read_bytes())==s.replaced
        s.db.with_suffix(".original").replace(s.db)
    s.replace_at=None
    original=s.db.read_bytes()
    for path in [drive,root/"state"]:
        s.calls.clear()
        s.detach=path
        try:
            r=subprocess.run([BIN,"--json","--vault",drive,*check],env=env,capture_output=True,timeout=30)
            assert r.returncode!=0 and len(s.calls)==1 and not path.exists(),s.calls
        finally:
            s.detach=None
            path.with_suffix(".detached").rename(path)
        assert s.db.read_bytes()==original
    assert snapshot == {p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    # Remove just the supplying model while the current revision request
    # is in flight. A second lookup would reveal the sealed revision.
    model, = (drive/"models").glob("*/*")
    for s.mode in ("available","same-copy"):
        s.calls.clear()
        s.detach=model
        s.moved=root/"offline-model"
        try:
            r=subprocess.run([BIN,"--json","--vault",drive,*check],env=env,capture_output=True,timeout=30)
            assert r.returncode!=0 and len(s.calls)==1 and s.moved.exists(),s.calls
            assert model.exists()==(s.mode=="same-copy")
            assert s.db.read_bytes()==original
        finally:
            s.detach=None
            if s.moved.exists():
                if model.exists():
                    shutil.rmtree(model)
                s.moved.rename(model)
    print("Pinned revision loss, ambiguous replies, origin scope, recovery and deduplication passed")


with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
    root = Path(tmp).resolve()
    server.socket = tls(root).wrap_socket(server.socket, server_side=True)
    server.calls = []
    server.mode = "available"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        trial(root, server)
    finally:
        server.shutdown()
