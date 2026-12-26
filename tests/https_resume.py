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
        p=subprocess.run([BIN,"--json","--vault",vault,*args,"--yes"],env=env,
                         capture_output=True,timeout=90)
        assert b"secret-sentinel" not in p.stdout+p.stderr and b"private-path" not in p.stdout+p.stderr
        assert p.returncode==code,(code,p.returncode,p.stdout[:300],p.stderr[-600:])
        return json.loads(p.stdout).get("data")
    cli("vault","create")
    def save(name,code=0):
        return cli("save",f"https://fixture.invalid/private-path/{name}.bin","--name",name,
                   "--sha256",digest,code=code)
    for mode,status in (("deny",10),("changed",4),("unsatisfied",4),("swap",4),("wrong",2)):
        requests.clear()
        heads.clear()
        save("sample",status)
        if mode=="unsatisfied":
            assert heads[-1] > requests[-1][-1]
        assert len(requests)==(2 if mode=="deny" else 1)
        assert not list((vault/"models").iterdir())
    mode="ok"
    requests.clear()
    assert save("sample")["reused_bytes"]==chunk
    assert len(requests)==1 and requests[0][1].startswith(f"bytes={chunk}-")
    for mode in ("cut","ignore"):
        requests.clear()
        save(mode)
        assert len(requests)==3
        if mode=="cut":
            assert requests[-1][1]==requests[-2][1] and requests[-1][2]-requests[-2][2]>=1
        else:
            assert requests[-1][1] is None
    mode="deny"
    old=set(vault.rglob("web-pinned-*"))
    save("corrupt",10)
    new,=set(vault.rglob("web-pinned-*"))-old
    with (new/"data.part").open("r+b") as partial:
        partial.write(b"!")
    mode="throttle"
    heads.clear()
    requests.clear()
    save("corrupt")
    assert heads[1]-heads[0]>=2
    assert len(requests)==1 and requests[0][1] is None
    for name in ("sample","cut","ignore","corrupt"):
        folder,=(vault/"models"/name).iterdir()
        assert (folder/"files"/(name+".bin")).read_bytes()==data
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
