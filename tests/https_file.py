"""F04 direct HTTPS contract against a private, disposable test origin."""
from email.utils import formatdate
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from pathlib import Path
from https_gate import BIN, tls
from profile_change import change_host
import hashlib
import json
import signal
import shlex
import shutil
import subprocess
import tempfile
import threading
import time

body = b"test-only" * 16384
digest = hashlib.sha256(body).hexdigest()
requests = []
times = []
throttled=threading.Event()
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
        if send:
            times.append(time.monotonic())
        previous = requests.count(("GET",self.path))
        if send and self.path.endswith("challenge.bin"):
            self.send_response(503)
            self.send_header("Retry-After","9"*80)
            self.end_headers()
            self.wfile.write(b"Authentication required")
            return
        if self.path.endswith("overflow-head.bin") or (send and self.path.endswith("overflow-get.bin")):
            self.send_response(429)
            self.send_header("Retry-After", "9" * 80)
            self.end_headers()
            return
        if send and previous == 1 and self.path.endswith("dated.bin"):
            self.send_response(503)
            self.send_header("Retry-After", formatdate(time.time()+4, usegmt=True))
            self.end_headers()
            return
        if send and self.path.endswith("pause.bin"):
            self.send_response(429)
            self.send_header("Retry-After","120")
            self.end_headers()
            throttled.set()
            return
        if send and previous==1 and self.path.endswith("mixed.bin"):
            self.send_response(503)
            self.send_header("Retry-After","2")
            self.end_headers()
            return
        if not send and previous and self.path.endswith("blocked.bin"):
            self.send_response(403)
            self.end_headers()
            return
        assert not any(h in self.headers for h in ["Authorization", "Cookie", "Range"])
        self.send_response(302 if self.path.endswith("redirect") else 200)
        self.send_header("Content-Type", "application/octet-stream")
        if self.path.endswith("redirect"):
            self.send_header("Location", "https://fixture.invalid/unexpected")
        if self.path.endswith("gate"):
            self.send_header("X-Error-Code", "GatedRepo")
        if not self.path.endswith("unbounded"):
            self.send_header("Content-Length", str(len(body)))
        weak = self.path.startswith("/private-segment/weak")
        if weak:
            self.send_header("Accept-Ranges", "bytes")
            changed = (send and self.path.endswith("weak-get.bin")) or (
                not send and previous and self.path.endswith("weak-drift.bin"))
            self.send_header("ETag", 'W/"weak-changed"' if changed else 'W/"weak-private"')
        elif not self.path.endswith("absent.bin"):
            self.send_header("ETag", '"changed"' if not send and previous and self.path.endswith("drift.bin") else etag)
        self.end_headers()
        if send:
            if weak or etag.startswith("W/") or self.path.endswith("absent.bin"):
                assert "If-Match" not in self.headers and "If-Range" not in self.headers
                if self.path.endswith("weak-get.bin"):
                    return  # The changed validator must stop the client before reading the body.
            else:
                assert self.headers["If-Match"] == etag
            data = body
            if self.path.endswith("incomplete.bin"):
                data = br'{"id":17,"detail":"Authentication\u0020required'
            if self.path.endswith("login.bin"):
                data = b"\xef\xbb\xbf  <html>sign in</html>".ljust(4096, b" ")
            if cut and self.path.endswith("file.bin"):
                data=data[:len(data)*3//4]
            if previous==1 and self.path.endswith(("short.bin","weak.bin","weak-pin.bin","blocked.bin","drift.bin")):
                data=b"!"*(1024 if self.path.endswith("short.bin") else 8192)
            if previous==2 and self.path.endswith("mixed.bin"):
                data=b"!"*8192
            self.wfile.write(data)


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
        assert b"weak-private" not in p.stdout+p.stderr
        result = json.loads(p.stdout)
        assert p.returncode == expected, (p.returncode, result.get("error", {}).get("code"))
        if expected == 4:
            assert result["error"]["code"] == "PLAN_CHANGED"
        return result.get("data")

    invoke("vault", "create", "--yes")
    other_vault=base/"other-vault"
    subprocess.run([BIN,"--json","--vault",other_vault,"vault","create","--yes"],env=env,capture_output=True,check=True)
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
    etag = 'W/"weak-private"'
    weak_preview = base/"weak-preview"
    weak_preview.write_text(json.dumps(invoke(*args, "--dry-run")))
    etag = 'W/"weak-changed"'
    invoke("--apply-plan", weak_preview, "--yes", *args, expected=4)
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
    assert requests.count(("GET","/private-segment/file.bin"))==2
    assert times[-1]-times[-2]>=1
    cut = False
    for label, status in (("blocked",10),("drift",4),("weak-get",4),("weak-drift",4)):
        invoke("save",url+label+".bin","--yes",expected=status)
        assert requests.count(("GET","/private-segment/"+label+".bin"))==1
    invoke("save", url+"challenge.bin", "--yes", expected=10)
    assert requests.count(("GET","/private-segment/challenge.bin"))==1
    invoke("save", url+"incomplete.bin", "--yes", expected=10)
    assert requests.count(("GET","/private-segment/incomplete.bin"))==1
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
    assert sum(method == "GET" and path.endswith("file.bin") for method,path in requests)==3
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
    assert unsigned["web_retry_bytes"]==len(body)
    for label in ("weak","weak-pin","absent","short"):
        pin = ["--sha256", digest] if label == "weak-pin" else []
        invoke("save",url+label+".bin","--name",label,"--yes",*pin)
        assert invoke("--offline","check",label,"--no-repair")["intact"]
        folder,=(vault/"models"/label).iterdir()
        assert b"weak-private" not in (folder/"model.json").read_bytes()
        assert (folder/"files"/(label+".bin")).read_bytes()==body
        assert requests.count(("GET","/private-segment/"+label+".bin"))==(1 if label=="absent" else 2)
    for phase in ("head", "get"):
        name = f"overflow-{phase}.bin"
        result = subprocess.run([BIN,"--json","--vault",vault,"save",url+name,"--yes"],
                                env=env,capture_output=True,timeout=8)
        assert result.returncode == 5 and json.loads(result.stdout)["error"]["code"] == "TRANSFER_PAUSED"
        assert requests.count((phase.upper(), "/private-segment/"+name)) == 1
        assert b"private-segment" not in result.stdout+result.stderr
        assert b"synthetic-sentinel" not in result.stdout+result.stderr
    invoke("save",url+"dated.bin","--name","dated","--yes")
    assert requests.count(("GET","/private-segment/dated.bin")) == 2
    assert times[-1]-times[-2] >= 3
    invoke("save",url+"mixed.bin","--name","mixed","--yes")
    assert times[-1]-times[-2]>=2 and times[-2]-times[-3]>=2
    folder,=(vault/"models/mixed").iterdir()
    assert (folder/"files/mixed.bin").read_bytes()==body
    fresh = base/"fresh"
    env["RELIQUARY_HOME"] = str(fresh)
    assert not fresh.exists()
    p=subprocess.Popen([BIN,"--json","--vault",vault,"save",url+"pause.bin","--yes"],
                       env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    try:
        assert throttled.wait(10)
        time.sleep(0.2)
        start=time.monotonic()
        p.send_signal(signal.SIGINT)
        output,errors=p.communicate(timeout=2)
        assert p.returncode==130 and time.monotonic()-start<2
        command,=json.loads(output)["error"]["next"]
        assert "--yes" not in command and "--dry-run" in command and "RELIQUARY_SOURCE" in command
        args=shlex.split(command)[1:]
        previous=len(requests)
        def substitute(value):
            return [value if arg=="$RELIQUARY_SOURCE" else arg for arg in args]
        for value in [url+"other.bin","short",str(base),"other/repo"]:
            invoke(*substitute(value),expected=4)
            assert len(requests)==previous
        same=substitute(url+"pause.bin")
        saved = base/"held"
        fresh.rename(saved)
        shutil.copytree(saved,fresh)
        invoke(*same,expected=4)
        assert len(requests)==previous
        fresh.rename(base/"clone")
        saved.rename(fresh)
        refusal=subprocess.run([BIN,"--json","--vault",other_vault,*same],capture_output=True,env=env,timeout=10)
        assert refusal.returncode==4 and len(requests)==previous
        before={p:p.lstat().st_mtime_ns for p in base.rglob("*")}
        assert invoke(*substitute(url+"pause.bin"))["input"]["file"]=="pause.bin"
        assert before=={p:p.lstat().st_mtime_ns for p in base.rglob("*")}
        assert len(requests)==previous+1 and requests[-1][0]=="HEAD"
        assert b"private-segment" not in output+errors
        assert requests.count(("GET","/private-segment/pause.bin"))==1
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    env["RELIQUARY_HOME"] = str(base/"home")
    change_host(env, other_vault, other_vault, "save", url+"revoke.bin", "--name", "revoke",
                "--sha256", digest, binary=BIN)
    assert not list((other_vault/"models").rglob("model.json"))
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
