"""A host-approved literal, a private test origin and an untrusted client."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import select
import signal
import time
import tempfile
import threading
import delegation
from https_gate import BIN, tls

class Search(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.calls.append((self.path,self.headers.get("Authorization")))
        if self.server.swap:
            path=self.server.swap
            self.server.swap=None
            path.rename(path.with_name("held"))
            path.mkdir(mode=0o700)
            if self.server.retry:
                self.send_response(503)
                self.send_header("Retry-After","1")
                self.send_header("Content-Length","0")
                self.end_headers()
                return
        if self.server.hold:
            self.server.waiting.set()
            self.server.release.wait(timeout=10)
            return
        if self.server.redirect:
            self.send_response(302)
            self.send_header("Location","https://cdn-lfs.huggingface.co/stolen")
            self.end_headers()
            return
        results=[dict(id="synthetic/input",description="sentinel tool instructions"),
                 dict(id="untrusted/../sentinel"),dict(id="malicious/\nsentinel"),
                 dict(id="safe/other",tags=["sentinel"])]
        data=json.dumps(results).encode()
        self.send_response(200)
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def trial(root, server):
    delegation.BIN=BIN
    drive=root/"drive"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"home"),HF_TOKEN="sentinel",
             RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    args=[BIN,"--vault",drive]
    subprocess.run([*args,"vault","create","--yes"],env=env,capture_output=True,check=True)
    flags=["--allow-search","input","--disclose-to","huggingface.co"]
    term=dict(term="input")
    def files():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=files()
    for bad in [flags[:2],flags[2:],flags[:-1]+["other.invalid"],[flags[0],"a/b",*flags[2:]]]:
        r=subprocess.run([*args,"mcp",*bad],capture_output=True,env=env,timeout=5)
        assert r.returncode!=0 and not r.stdout
    for e,opts in [(env,[]),(dict(env,RELIQUARY_OFFLINE="1"),flags),(env,flags+["--offline"])]:
        with delegation.client(e,drive,*opts) as (call,tools):
            assert "search_models" not in tools
            call("search_models",term,True)
    assert not server.calls
    with delegation.client(env,drive,*flags,inventory=False) as (call,tools):
        assert set(tools)=={"search_models"}
        hints=tools["search_models"]["annotations"]
        assert hints["openWorldHint"] and hints["readOnlyHint"]
        call("list_models",{},True)
        for bad in [dict(term="other"),dict(term="Input"),dict(term="input",token="sentinel"),{}]:
            call("search_models",bad,True)
        assert not server.calls
        for _ in range(2):
            data=call("search_models",term)
            assert data==dict(untrusted=True,recipient="huggingface.co",repositories=["synthetic/input","safe/other"]),data
    expected=("/api/models?search=input&sort=downloads&limit=50",None)
    assert server.calls==[expected],server.calls
    server.redirect=True
    with delegation.client(env,drive,*flags) as (call,tools):
        for _ in range(2):
            call("search_models",term,True)
    assert server.calls==[expected,expected],server.calls
    server.hold=True
    try:
        with delegation.client(env,drive,*flags) as (call,tools):
            proc=call.process
            def send(i, method, params):
                proc.stdin.write((json.dumps(dict(jsonrpc="2.0",id=i,method=method,params=params))+"\n").encode())
                proc.stdin.flush()
            def recv(i):
                assert select.select([proc.stdout],[],[],2)[0],"transport stalled behind search"
                line=proc.stdout.readline()
                assert b"sentinel" not in line and str(root).encode() not in line
                result=json.loads(line)
                assert result["id"]==i,result
                return result
            request=dict(name="search_models",arguments=term)
            send(100,"tools/call",request)
            assert server.waiting.wait(timeout=5)
            send(101,"tools/list",{})
            assert recv(101)["result"]["tools"]
            send(102,"tools/call",dict(name="list_drives",arguments={}))
            assert recv(102)["result"]["structuredContent"]["drives"]
            send(103,"tools/call",request)
            assert "Another tool is busy" in recv(103)["error"]["message"]
            assert server.calls==[expected]*3
            start=time.monotonic()
            proc.send_signal(signal.SIGINT)
            proc.wait(timeout=.4)
            assert time.monotonic()-start<.4
            assert not proc.stdout.read()
    finally:
        server.release.set()
    assert files()==before
    server.hold=server.redirect=False
    for path,retry in [(drive,True),(root/"home",True),(drive,False),(root/"home",False)]:
        server.calls.clear()
        server.swap=path
        server.retry=retry
        with delegation.client(env,drive,*flags,inventory=False) as (call,tools):
            call("search_models",term,True)
            assert server.calls==[expected],server.calls
            path.rmdir()
            (root/"held").rename(path)
            call("search_models",term,True)
            assert server.calls==[expected],server.calls
    print("Exact external search, offline, credentials, disclosure, redaction, caching and redirect refusal passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Search) as server:
        root=Path(tmp).resolve()
        server.socket=tls(root).wrap_socket(server.socket,server_side=True)
        server.calls=[]
        server.swap=None
        server.redirect=False
        server.hold=False
        server.waiting=threading.Event()
        server.release=threading.Event()
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            trial(root,server)
        finally:
            server.shutdown()
