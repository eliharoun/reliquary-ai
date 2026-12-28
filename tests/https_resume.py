"""Only a pinned HTTPS object may reuse verified checkpoints. Disposable TLS."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from https_gate import BIN, tls
from hashlib import sha256
import threading
import tempfile
import subprocess
import json
import time
import sys
import shlex

chunk = 8 << 20
data = b'x'*chunk + b'y'*32768
digest = sha256(data).hexdigest()
tag = '"sealed-v1"'
requests = []
heads = []
mode = "deny"


class Origin(BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass

    def do_HEAD(self):
        heads.append(time.monotonic())
        if mode=="throttle" and len(heads)==1:
            self.send_response(429)
            self.send_header("Retry-After","2")
            self.end_headers()
            return
        self.send_response(200)
        self.headers_for(len(data))

    def headers_for(self,n,etag=tag):
        self.send_header("ETag",etag)
        self.send_header("Content-Length",str(n))
        self.send_header("Content-Type","application/octet-stream")
        self.send_header("Accept-Ranges","bytes")
        self.end_headers()

    def do_GET(self):
        assert not any(name in self.headers for name in ("Cookie","Authorization"))
        raw = self.headers.get("Range")
        requests.append((self.path,raw,time.monotonic()))
        if not raw:
            assert self.headers["If-Match"] == tag
            self.send_response(200)
            self.headers_for(len(data))
            self.wfile.write(data)
            return
        assert self.headers["If-Range"] == tag
        start,end = map(int,raw.removeprefix("bytes=").split("-"))
        assert end == min(start+chunk,len(data))-1
        if mode=="budget" and len(requests)<=2:
            self.send_response(206)
            self.send_header("Content-Range",f"bytes {start}-{end}/{len(data)}")
            self.headers_for(end-start+1)
            self.wfile.write(data[:6<<20])
            return
        if start and mode=="ignoredgate":
            self.send_response(200)
            self.headers_for(len(data))
            self.wfile.write(b"<html>Sign in to continue</html>")
            return
        if start and mode in ("htmlgate", "jsongate"):
            self.send_response(206)
            self.send_header("Content-Range",f"bytes {start}-{end}/{len(data)}")
            self.headers_for(end-start+1)
            denial = (b"  <!doctype html><title>Login</title>" if mode=="htmlgate" else
                      b'{"error":"You must accept the terms to access this repository"}')
            self.wfile.write(denial.ljust(end-start+1))
            return
        if start and mode.startswith("errorgate"):
            self.send_response(int(mode.removeprefix("errorgate")))
            self.end_headers()
            self.wfile.write(br'{"detail":"Please sign\u0020in"}')
            return
        if start and mode=="retrygate":
            self.send_response(429)
            self.send_header("Retry-After","9"*80)
            self.end_headers()
            self.wfile.write(b'{"code":403,"error":"Sign in to continue"}')
            return
        if start and mode=="overflow":
            self.send_response(429)
            self.send_header("Retry-After","18446744073709551616")
            self.end_headers()
            return
        if start and mode.isdigit():
            self.send_response(int(mode))
            self.end_headers()
            return
        if start and mode in ("compressed","shortlength","weak","proxy","duplicate","end","total"):
            self.send_response(206)
            expected = f"bytes {start}-{end+int(mode=='end')}/{len(data)+int(mode=='total')}"
            self.send_header("Content-Range",expected)
            if mode=="compressed":
                self.send_header("Content-Encoding","gzip")
            if mode=="duplicate":
                self.send_header("Content-Range",expected)
            if mode=="proxy":
                self.send_header("Proxy-Authenticate","Basic")
            self.headers_for(end-start+1-int(mode=="shortlength"),"W/"+tag if mode=="weak" else tag)
            self.wfile.write(data[start:end+1])
            return
        if start and mode=="deny":
            self.send_response(503)
            self.send_header("WWW-Authenticate","Bearer")
            self.end_headers()
            return
        if start and mode in ("changed","unsatisfied"):
            self.send_response(412 if mode=="changed" else 416)
            self.end_headers()
            return
        if start and mode=="ignore":
            self.send_response(200)
            self.headers_for(len(data))
            return
        if start and mode=="cut" and len(requests)==2:
            self.send_response(206)
            self.send_header("Content-Range",f"bytes {start}-{end}/{len(data)}")
            self.headers_for(end-start+1)
            self.wfile.write(data[start:start+7])
            return
        self.send_response(206)
        self.send_header("Content-Range",f"bytes {start+int(mode=='wrong' and start>0)}-{end}/{len(data)}")
        self.headers_for(end-start+1,'"different"' if start and mode=="swap" else tag)
        self.wfile.write(data[start:end+1])


def exercise(root,port):
    global mode
    vault=root/"vault"
    env=dict(HOME=str(root), RELIQUARY_HOME=str(root/"home"),RLQ_FIXTURE_PORT=str(port),
             RLQ_FIXTURE_CA=(root/"ca.pem").read_text(),HF_TOKEN="secret-sentinel")
    def cli(*args,code=0):
        p=subprocess.run([BIN,"--json","--vault",vault,*args,*([] if "list" in args or "--dry-run" in args else ["--yes"])],env=env,
                         capture_output=True,timeout=8 if mode=="overflow" else 90)
        assert b"secret-sentinel" not in p.stdout+p.stderr and b"private-path" not in p.stdout+p.stderr
        assert p.returncode==code,(code,p.returncode,p.stdout[:300],p.stderr[-600:])
        return json.loads(p.stdout).get("data")
    cli("vault","create")
    def save(name,code=0):
        return cli("save",f"https://fixture.invalid/private-path/{name}.bin","--name",name,
                   "--sha256",digest,code=code)
    def unfinished():
        before = (len(heads), len(requests))
        result = cli("list","--offline")
        assert before == (len(heads), len(requests))
        return result["unfinished"]
    assert not unfinished()
    for mode,status in (("deny",10),("htmlgate",10),("jsongate",10),("ignoredgate",10),("retrygate",10),
                        ("errorgate404",10),("errorgate410",10),("errorgate412",10),("errorgate416",10),("overflow",5),("changed",4),("unsatisfied",4),("swap",4),("wrong",2),
                        ("401",10),("403",10),("404",5),("410",5),("451",10),
                        ("compressed",2),("shortlength",2),("weak",4),("duplicate",2),
                        ("end",2),("total",2),("407",10),("proxy",10)):
        requests.clear()
        heads.clear()
        save("sample",status)
        pending, = unfinished()
        assert set(pending) == {"operation_id","action"} and pending["action"]=="download"
        assert unfinished() == [pending]
        plain = subprocess.run([BIN,"--plain","--vault",vault,"list","--offline"],env=env,
                               capture_output=True,timeout=20,check=True)
        assert b"Unfinished download" in plain.stdout
        assert pending["operation_id"].encode() in plain.stdout
        assert all(value not in plain.stdout + plain.stderr for value in (b"private-path", b"secret-sentinel"))
        if mode.startswith("errorgate"):
            assert heads[-1]<requests[-1][-1]
        if mode=="unsatisfied":
            assert heads[-1] > requests[-1][-1]
        assert len(requests)==(2 if mode=="deny" else 1)
        assert requests[-1][1]==f"bytes={chunk}-{len(data)-1}",mode
        assert not list((vault/"models").iterdir())
    mode="ok"
    requests.clear()
    assert save("sample")["reused_bytes"]==chunk
    assert not unfinished()
    assert len(requests)==1 and requests[0][1].startswith(f"bytes={chunk}-")
    for mode in ("cut","ignore"):
        requests.clear()
        save(mode)
        assert len(requests)==3
        if mode=="cut":
            assert requests[-1][1]==requests[-2][1] and requests[-1][2]-requests[-2][2]>=1
        else:
            assert requests[-1][1] is None
    mode="budget"
    requests.clear()
    save("budget",5)
    assert len(requests)==2 and all(raw.startswith("bytes=0-") for _,raw,_ in requests)
    assert not (vault/"models"/"budget").exists()
    mode="ok"
    save("budget")
    assert not unfinished()
    mode="deny"
    old=set(vault.rglob("web-pinned-*"))
    save("corrupt",10)
    pending, = unfinished()
    save("sample")
    assert unfinished() == [pending]
    for marker in (root/"home").glob("work-*pending"):
        assert b"private-path" not in marker.read_bytes() and b"secret-sentinel" not in marker.read_bytes()
    new,=set(vault.rglob("web-pinned-*"))-old
    with (new/"data.part").open("r+b") as partial:
        partial.write(b"!")
    mode="throttle"
    heads.clear()
    requests.clear()
    save("corrupt")
    assert not unfinished()
    assert heads[1]-heads[0]>=2
    assert len(requests)==1 and requests[0][1] is None
    mode="deny"
    old=set(vault.rglob("web-pinned-*"))
    save("shortened",10)
    stage,=set(vault.rglob("web-pinned-*"))-old
    checkpoint, = json.loads((stage/"data.part.json").read_bytes())
    previous = checkpoint["transfer"]
    assert previous["generation"]==1 and previous["size"]==len(data)
    assert previous["revision"]==digest and previous["validator"]==sha256(tag.encode()).hexdigest()
    assert previous["job_id"]==unfinished()[0]["operation_id"]
    with (stage/"data.part").open("r+b") as partial:
        partial.truncate(chunk-1)
    mode="ok"
    requests.clear()
    assert save("shortened")["reused_bytes"]==0
    first,last = json.loads((stage/"data.part.json").read_bytes())
    assert "transfer" not in first and last["transfer"]["generation"]==3
    assert last["transfer"]["job_id"]!=previous["job_id"]
    assert [r for _,r,_ in requests]==[f"bytes=0-{chunk-1}",f"bytes={chunk}-{len(data)-1}"]
    assert not unfinished()
    for name in ("sample","cut","ignore","corrupt","shortened"):
        folder,=(vault/"models"/name).iterdir()
        assert (folder/"files"/(name+".bin")).read_bytes()==data
    mode="deny"
    old=set(vault.rglob("web-pinned-*"))
    save("oversized",10)
    stage,=set(vault.rglob("web-pinned-*"))-old
    tail=b"unapproved trailing bytes"
    with (stage/"data.part").open("ab") as partial:
        partial.write(bytes(len(data)-chunk)+tail)
    mode="ok"
    requests.clear()
    assert save("oversized")["reused_bytes"]==chunk
    assert [r for _,r,_ in requests]==[f"bytes={chunk}-{len(data)-1}"]
    folder,=(vault/"models"/"oversized").iterdir()
    assert (folder/"files"/"oversized.bin").read_bytes()==data
    assert (stage/"data.part").read_bytes()==data+tail
    assert not unfinished()
    if sys.platform in ("darwin", "linux"):
        # Limit only the disposable child. Permit the first checkpoint but
        # force its next write to fail with EFBIG without filling any drive.
        mode="ok"
        cap = """
import os, resource, signal, sys
signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
resource.setrlimit(resource.RLIMIT_FSIZE, (8 << 20, 8 << 20))
os.execv(sys.argv[1], sys.argv[1:])
"""
        p=subprocess.run([sys.executable,"-I","-S","-c",cap,BIN,"--json","--vault",vault,
                          "save","https://fixture.invalid/private-path/limited.bin","--name","limited",
                          "--sha256",digest,"--yes"],env=env,capture_output=True,timeout=90)
        assert p.returncode==8,(p.returncode,p.stdout[:300],p.stderr[-300:])
        error=json.loads(p.stdout)["error"]
        assert error["code"]=="NOT_ENOUGH_SPACE"
        command,=error["next"]
        assert "--resume-check" in command and "--dry-run" in command and "--yes" not in command
        assert b"private-path" not in p.stdout+p.stderr and b"secret-sentinel" not in p.stdout+p.stderr
        preview=shlex.split(command)[1:]
        assert "$RELIQUARY_SOURCE" in preview
        def review(filename,code):
            target="https://fixture.invalid/private-path/"+filename
            return cli(*(target if arg=="$RELIQUARY_SOURCE" else arg for arg in preview),code=code)
        before=(len(heads),len(requests))
        review("different.bin",4)
        assert before==(len(heads),len(requests))
        plan=review("limited.bin",0)
        assert plan["input"]["sha256"]==digest
        assert len(heads)==before[0]+1 and len(requests)==before[1]
        assert not (vault/"models"/"limited").exists()
        assert len(unfinished())==1
        requests.clear()
        assert save("limited")["reused_bytes"]==chunk
        assert [r for _,r,_ in requests]==[f"bytes={chunk}-{len(data)-1}"]
        folder,=(vault/"models"/"limited").iterdir()
        assert (folder/"files"/"limited.bin").read_bytes()==data
        assert not unfinished()
    print("Direct ranges, gate precedence, changed validators, offset refusal, retry and sealed bytes passed")


if __name__=="__main__":
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    with tempfile.TemporaryDirectory() as tmp,ThreadingHTTPServer(("127.0.0.1",0),Origin) as server:
        root=Path(tmp).resolve()
        server.socket=tls(root).wrap_socket(server.socket,server_side=True)
        thread=threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        try:
            exercise(root,server.server_port)
        finally:
            server.shutdown()
            thread.join()
