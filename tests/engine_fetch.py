"""Run with the isolated fixture-hub CLI. Only inert signed archives."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from engine_add import KEY, FIX, OTHER
from https_gate import BIN, tls

VERSION, TARGET, COMMIT = "v1.2.3", "macos-arm64-metal", "a"*40
ASSET = json.loads((FIX/"stage/tar.json").read_bytes())["asset"]
SOURCE = (FIX/"source/source.tar.gz").read_bytes()
ARCHIVE = (FIX/"stage/tar.bin").read_bytes()
API = "/repos/ggml-org/llama.cpp/"
PATH = f"/ggml-org/llama.cpp/releases/download/{VERSION}/{ASSET}"
CDN = "/github-production-release-asset/123/file"
SRC = "/ggml-org/llama.cpp/tar.gz/"+COMMIT

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        s = self.server
        assert not self.headers.get("Authorization") and not self.headers.get("Referer")
        kind = "application/json"
        if self.path == API+"releases/latest":
            asset = dict(name=ASSET, size=len(ARCHIVE), browser_download_url="https://github.com"+PATH,
                         digest="sha256:"+sha256(ARCHIVE).hexdigest())
            if s.mode == "mismatch":
                asset["digest"] = "sha256:"+"c"*64
            if s.mode=="lost-checksum":
                asset["digest"]=None
            data = json.dumps(dict(tag_name=VERSION, draft=False, prerelease=s.mode=="unstable",
                              target_commitish=COMMIT, assets=[] if s.mode=="missing" else [asset])).encode()
        elif self.path == API+"git/ref/tags/"+VERSION:
            data = json.dumps({"ref":"refs/tags/"+VERSION,"object":{"type":"commit",
                              "sha":"f"*40 if s.mode=="tag" else COMMIT}}).encode()
        elif self.path == SRC:
            s.requests.append("source")
            data, kind = SOURCE, "application/x-gzip"
        elif self.path == PATH:
            s.requests.append("github")
            self.send_response(302)
            host = "outside.invalid" if s.mode=="redirect" else "release-assets.githubusercontent.com"
            query = "?prompt=login" if s.mode=="login" else "?sig=private-sentinel"
            self.send_header("Location","https://"+host+CDN+query)
            self.end_headers()
            return
        else:
            assert self.path == CDN+"?sig=private-sentinel", self.path
            s.requests.append("delivery")
            data, kind = ARCHIVE, "application/octet-stream"
            if s.mode=="bodygate":
                data=b"<html>sign in to continue".ljust(len(data))
            if s.mode=="corrupt":
                data=bytes(len(data))
            if s.mode=="extra":
                data+=b"x"
            if s.mode=="gate":
                self.send_error(403)
                return
        self.send_response(200)
        self.send_header("Content-Type",kind)
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def exercise(root,s):
    src, dest, vault = root/"signed", root/"output"/"download", root/"vault"
    dest.parent.mkdir(mode=0o700)
    (src/TARGET).mkdir(parents=True)
    for name in ["source.json","source.json.sig"]:
        (src/name).write_bytes((FIX/"source"/name).read_bytes())
    (src/TARGET/"engine.json").write_bytes((FIX/"stage/tar.json").read_bytes())
    (src/TARGET/"engine.json.sig").write_bytes((FIX/"source/tar.sig").read_bytes())
    env=dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RLQ_FIXTURE_CA=(root/"ca.pem").read_text(),
             RLQ_FIXTURE_PORT=str(s.server_port))
    def call(*args, fail=False):
        p=subprocess.run([BIN,"--vault",vault,"--json",*args],env=env,capture_output=True,timeout=40)
        assert (p.returncode!=0)==fail,(args[:2],p.returncode,p.stdout[:500],p.stderr[:250])
        for secret in [b"private-sentinel",KEY.encode(),str(src).encode()]:
            assert secret not in p.stdout+p.stderr
        return json.loads(p.stdout)
    call("vault","create","--yes")
    args=["engines","fetch",VERSION,"--from",src,"--to",dest,"--target",TARGET,"--verify-key",KEY]
    s.mode="ok"
    s.requests=[]
    before={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    plan=call(*args,"--dry-run")["data"]
    assert plan["network"] and not plan["execution"] and plan["download_bytes"]==len(SOURCE)+len(ARCHIVE)
    assert plan["peak_bytes"]>plan["download_bytes"]
    call(*args,"--offline","--yes",fail=True)
    call(*args[:-1],OTHER,"--yes",fail=True)
    call(*args,fail=True)
    call(*args[:7],"--all","--verify-key",KEY,"--yes",fail=True)
    shown=subprocess.run([BIN,"--vault",vault,"--plain",*args,"--dry-run"],env=env,
                         capture_output=True,check=True,timeout=40).stdout
    assert b"codeload.github.com" in shown and b"Expected SHA-256" in shown and b"Download" in shown, shown[:600]
    assert before=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    saved=root/"fetch.json"
    saved.write_text(json.dumps(plan))
    record=src/TARGET/"engine.json"
    raw=record.read_bytes()
    record.write_bytes(raw+b" ")
    call("--apply-plan",saved,"--yes",*args,fail=True)
    record.write_bytes(raw)
    for s.mode in ["mismatch","unstable","missing","tag","lost-checksum"]:
        call("--apply-plan",saved,"--yes",*args,fail=True)
    assert not s.requests and not dest.exists()
    for s.mode in ["redirect","login","corrupt","extra","gate","bodygate"]:
        s.requests=[]
        error=call(*args,"--yes",fail=True)["error"]
        if s.mode in ("login","redirect","gate","bodygate"):
            assert error["code"]=="SOURCE_RESTRICTED", error
        assert not dest.exists() and not (vault/"engines").exists()
        assert s.requests==["source","github"]+([] if s.mode in ("redirect","login") else ["delivery"])
    s.mode="ok"
    s.requests=[]
    call("--apply-plan",saved,"--yes",*args)
    assert s.requests==["source","github","delivery"]
    assert (dest/"source.tar.gz").read_bytes()==SOURCE and (dest/TARGET/ASSET).read_bytes()==ARCHIVE
    assert all(not p.stat().st_mode & 0o177 for p in dest.rglob("*") if p.is_file())
    assert not (vault/"engines").exists()
    held=dest.with_name("held")
    dest.rename(held)
    replay=call("--apply-plan",saved,"--yes",*args,fail=True)
    assert replay["error"]["code"]=="PLAN_USED",replay
    held.rename(dest)
    call(*args,"--yes",fail=True)
    call("engines","add",VERSION,"--from",dest,"--target",TARGET,"--verify-key",KEY,"--offline","--yes")
    assert s.requests==["source","github","delivery"]
    assert (vault/"engines/llama.cpp"/VERSION/TARGET/"payload/bin/llama-server").is_file()
    print("Signed fetch, gates, tampering, replay, exclusive publication and separate offline install passed")

with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Handler) as server:
    root=Path(tmp).resolve()
    server.socket=tls(root).wrap_socket(server.socket,server_side=True)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        exercise(root,server)
    finally:
        server.shutdown()
