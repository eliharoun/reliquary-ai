"""Exercise consent and daily throttling against a private HTTPS Hub."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading
from https_gate import BIN, REPO, REV, tls

class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.calls.append(self.path)
        if getattr(self.server, "db", None):
            db=self.server.db
            db.rename(db.with_suffix(".previous"))
            db.write_bytes(db.with_suffix(".previous").read_bytes())
            db.chmod(0o600)
            self.server.substitute=(db.stat().st_ino, db.read_bytes())
        assert "Authorization" not in self.headers
        assert self.path == f"/api/models/{REPO}/revision/main?blobs=true"
        data = json.dumps(dict(id=REPO, sha=self.server.rev, private=False, gated=False,
            siblings=[dict(rfilename="test.bin", size=1, lfs=dict(size=1, sha256="a"*64))])).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def trial(root, server):
    drive = root/"drive"
    state = root/"state"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state), RLQ_FIXTURE_PORT=str(server.server_port),
               RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    def run(*args, code=0):
        p = subprocess.run([BIN, "--vault", drive, "--json", *args], capture_output=True,
                           env=env, timeout=30)
        assert p.returncode == code, (args, p.stdout[:500], p.stderr[:200])
        return json.loads(p.stdout)
    run("vault", "create", "--yes")
    run("save", "--later", REPO, "--yes")
    before = {p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    run("open", code=6)
    opt = ("settings", "set", "source-alerts")
    plan = run(*opt, "on", "--dry-run")["data"]
    assert not plan["network"] and plan["disclosure"]
    assert plan["input"]["targets"] == [dict(repo=REPO, pin=None)]
    assert not run("settings")["data"]["source_alerts"]
    path = root/"plan.json"
    path.write_text(json.dumps(plan))
    run("--apply-plan", path, "--yes")
    run("--apply-plan", path, "--yes", code=4)
    db = state/"drives.json"
    frozen = db.read_bytes()
    run("open", "--dry-run")
    run("open", "--offline", code=6)
    env["RELIQUARY_OFFLINE"] = "1"
    run("open", code=6)
    del env["RELIQUARY_OFFLINE"]
    run("list")
    assert not server.calls and db.read_bytes() == frozen
    run("open", code=6)
    assert len(server.calls) == 1 and json.loads(db.read_bytes())["source_state"]
    run("open", code=6)
    run(*opt, "off", "--yes")
    assert not run("settings")["data"]["source_alerts"]
    run(*opt, "on", "--yes")
    run("open", code=6)
    assert len(server.calls) == 1
    def stamp(value):
        c = json.loads(db.read_bytes())
        key, = c["alert_attempts"]
        c["alert_attempts"][key] = value
        db.write_text(json.dumps(c))
    stamp(4102444800)
    run("open", code=6)
    assert len(server.calls) == 1
    stamp(1)
    server.rev = "2"*40
    assert REPO in str(run("open", code=6)["warnings"])
    assert len(server.calls) == 2
    assert not run("open", code=6)["warnings"]
    assert len(run("settings")["data"]["notices"]) == 1
    stamp(1)
    run(*opt, "off", "--yes")
    run("open", code=6)
    assert len(server.calls) == 2
    run(*opt, "on", "--yes")
    run("save", "--later", "z-other/private", "--yes")
    assert run("open", code=6)["warnings"]
    assert len(server.calls) == 2
    run(*opt, "off", "--offline", "--yes")
    run(*opt, "on", "--yes")
    server.db=db
    server.calls.clear()
    run("open",code=6)
    assert len(server.calls)==1,server.calls
    assert (db.stat().st_ino,db.read_bytes())==server.substitute
    server.db=None
    db.with_suffix(".previous").replace(db)
    run("open",code=6)
    assert len(server.calls)==1
    assert before == {p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    print("Daily alerts, exact consent, private history, offline, rollback and revocation passed")

with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0), Origin) as server:
    root = Path(tmp).resolve()
    server.socket = tls(root).wrap_socket(server.socket, server_side=True)
    server.calls = []
    server.rev = REV
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        trial(root, server)
    finally:
        server.shutdown()
