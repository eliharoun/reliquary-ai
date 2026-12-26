"""F04 direct HTTPS contract against a private, disposable test origin."""
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from pathlib import Path
from https_gate import BIN, tls
import hashlib
import json
import subprocess
import tempfile
import threading

body = b"test-only" * 16384
digest = hashlib.sha256(body).hexdigest()
requests = []
etag = '"first"'
cut = True


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_HEAD(self):
        self.reply(False)

    def do_GET(self):
        self.reply(True)

    def reply(self, send):
        requests.append((self.command, self.path))
        assert not any(h in self.headers for h in ["Authorization", "Cookie", "Range"])
        self.send_response(302 if self.path.endswith("redirect") else 200)
        self.send_header("Content-Type", "application/octet-stream")
        if self.path.endswith("redirect"):
            self.send_header("Location", "https://fixture.invalid/unexpected")
        if self.path.endswith("gate"):
            self.send_header("X-Error-Code", "GatedRepo")
        if not self.path.endswith("unbounded"):
            self.send_header("Content-Length", str(len(body)))
        if not self.path.endswith("absent.bin"):
            self.send_header("ETag", 'W/"weak"' if self.path.endswith("weak.bin") else etag)
        self.end_headers()
        if send:
            if self.path.endswith(("weak.bin","absent.bin")):
                assert "If-Match" not in self.headers
            else:
                assert self.headers["If-Match"] == etag
            data = body
            if self.path.endswith("login.bin"):
                data = b"\xef\xbb\xbf  <html>sign in</html>".ljust(4096, b" ")
            self.wfile.write(data[:1024] if cut and self.path.endswith("file.bin") else data)


def run(base, port):
    global cut, etag
    vault = base/"vault"
    env = dict(HOME=str(base), RELIQUARY_HOME=str(base/"home"), HF_TOKEN="synthetic-sentinel",
               RLQ_FIXTURE_PORT=str(port), RLQ_FIXTURE_CA=(base/"ca.pem").read_text())
    url = "https://fixture.invalid/private-segment/"
    def invoke(*args, expected=0):
        p = subprocess.run([BIN, "--json", "--vault", vault, *args], env=env,
                           capture_output=True, timeout=60)
        assert b"synthetic-sentinel" not in p.stdout+p.stderr
        assert b"private-segment" not in p.stdout+p.stderr
        result = json.loads(p.stdout)
        assert p.returncode == expected, (p.returncode, result.get("error", {}).get("code"))
        return result.get("data")

    invoke("vault", "create", "--yes")
    args = ["save", url+"file.bin", "--name", "trial", "--sha256", digest]
    invoke("--offline", *args, "--dry-run", expected=5)
    invoke("save", url+"file.bin?token=hidden", "--yes", expected=2)
    invoke(*args,"--limit","0MB/s","--dry-run",expected=2)
    invoke("save",url+"file.bin","--between","00:01-12:00","--dry-run",expected=2)
    invoke(*args,"--between","12:00-12:00","--dry-run",expected=2)
    assert not requests
    invoke(*args,"--between","01:00-02:00","--dry-run",expected=2)
    assert [kind for kind,_ in requests]==["HEAD"]
    for case, status in (("gate", 10), ("redirect", 10), ("unbounded", 2)):
        invoke("save", url+case, "--yes", expected=status)
    assert all(method == "HEAD" for method, _ in requests)
    for etag in ['"first", "second"', '"first", *', 'bare', '"bad space"']:
        invoke(*args, "--dry-run", expected=2)
    etag = '"first"'
    plan = invoke(*args, "--dry-run")
    limited=invoke(*args,"--limit","1MB/s","--dry-run")
    assert limited["input"]["limit"]=="1MB/s"
    assert plan["network"] and plan["download_bytes"] == len(body)
    assert not plan["execution"] and not plan["disclosure"]
    preview = base/"preview"
    preview.write_text(json.dumps(plan))
    etag = '"changed"'
    invoke("--apply-plan", preview, "--yes", *args, expected=4)
    assert all(method == "HEAD" for method, _ in requests)
    etag = '"first"'
    invoke("--apply-plan", preview, "--yes", *args, expected=5)
    cut = False
    invoke("save", url+"login.bin", "--yes", expected=10)
    invoke("save", url+"wrong.bin", "--sha256", "0"*64, "--yes", expected=6)
    assert not list((vault/"models").iterdir())
    invoke(*args, "--limit","1MB/s","--yes")
    assert invoke("--offline","check","trial","--no-repair")["intact"]
    folder, = (vault/"models/trial").iterdir()
    assert (folder/"files/file.bin").read_bytes() == body
    record = (folder/"model.json").read_bytes()
    assert b"private-segment" not in record and b"fixture.invalid" not in record
    assert json.loads(record)["source"]["kind"] == "web"
    assert sum(method == "GET" and path.endswith("file.bin") for method,path in requests)==2
    other = ["save", url+"other.bin", "--name", "other"]
    before = len(requests)
    invoke("--apply-plan", preview, "--yes", *other, expected=4)
    assert not any(m == "GET" for m, _ in requests[before:])
    unsigned = invoke(*other, "--dry-run")
    assert unsigned["input"].get("sha256") is None
    preview.write_text(json.dumps(unsigned))
    invoke("--apply-plan", preview, "--yes", *other)
    assert invoke("--offline", "check", "other", "--no-repair")["intact"]
    assert requests.count(("GET","/private-segment/wrong.bin")) == 2
    for label in ("weak","absent"):
        invoke("save",url+label+".bin","--name",label,"--yes")
        assert invoke("--offline","check",label,"--no-repair")["intact"]
    print("Offline denial, gate, redirect, length, ETag, restart, HTML, digest and seal OK")


if __name__ == "__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as d, ThreadingHTTPServer(("127.0.0.1",0), Handler) as server:
        base=Path(d).resolve()
        server.socket=tls(base).wrap_socket(server.socket, server_side=True)
        thread=threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        try:
            run(base, server.server_port)
        finally:
            server.shutdown()
            thread.join()
