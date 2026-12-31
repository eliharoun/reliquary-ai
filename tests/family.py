"""Pinned family selection using disposable HTTPS, GGUF and safetensors."""
import json
import struct
import subprocess
import sys
import tempfile
import threading
import tomllib
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from https_gate import BIN, tls

def text(value):
    return struct.pack("<Q",len(value))+value

def fixture():
    prefix=struct.pack("<4sIQQ",b"GGUF",3,1,1)
    prefix+=text(b"general.architecture")+struct.pack("<I",8)+text(b"llama")
    prefix+=text(b"data")+struct.pack("<IQIQ",1,1,0,0)
    return prefix+bytes(-len(prefix)%32+4)

def run(root, server):
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"private"),HF_TOKEN="sentinel",
             RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    def cli(*args,code=0,plain=False):
        p=subprocess.run([BIN,"--plain" if plain else "--json","--vault",root/"vault",*args],
                         env=env,capture_output=True,timeout=30)
        assert p.returncode==code,(args,p.returncode,p.stdout[:400],p.stderr[-400:])
        return p.stdout.decode() if plain else json.loads(p.stdout)
    before=set(root.rglob("*"))
    flags=[BIN,"--json","save","qwen"]
    result=subprocess.run(flags,env=env,capture_output=True,timeout=30,check=True)
    assert json.loads(result.stdout)["data"]["family"]["alias"]=="qwen"
    assert not server.payloads
    server.calls.clear()
    for args,options,code in [
        (["example"],dict(env,RELIQUARY_OFFLINE="1"),5),
        (["qwen","--offline"],env,5),
        (["qwen","--use-hf-token"],env,2),
        (["example","--yes"],env,2),
        ([r"C:\private\model.gguf"],env,2),
    ]:
        denied=subprocess.run([BIN,"--json","save",*args],env=options,capture_output=True,timeout=30)
        assert denied.returncode==code and json.loads(denied.stdout)["action"]=="search"
        assert b"sentinel" not in denied.stdout+denied.stderr
        assert not server.calls and not server.payloads
    assert set(root.rglob("*"))==before
    server.calls.clear()
    cli("vault","create","--yes")
    cli("save","qwen","--offline",code=5)
    cli("save","qwen","--use-hf-token",code=2)
    cli("save","qwen","--variant","invalid",code=2)
    assert not server.calls
    generic=cli("save","example")["data"]["choices"]
    assert [item["repo"] for item in generic]==["other/example","Qwen/trial","first/gguf"]
    assert all(item["creator"] is None and item["unofficial"] for item in generic)
    vision=cli("save","smolvlm","--variant","images","--dry-run")["data"]["pack_items"][0]
    assert vision["creator"]=="HuggingFaceTB" and vision["uploader"]=="ggml-org"
    assert {item["role"] for item in vision["selected"]}=={"weights","projector"}
    server.swap=True
    cli("save","smolvlm","--variant","images","--dry-run",code=4)
    server.swap=False
    info=cli("save","QWEN")["data"]
    assert len(info["choices"])==2
    assert info["family"]["alias"]=="qwen"
    assert info["family"]["both_bytes"]==sum(i["bytes"] for i in info["choices"])
    assert all(i["creator"]==i["uploader"]=="Qwen" for i in info["choices"])
    assert all(i["revision"]==server.entries[i["repo"]][0] for i in info["choices"])
    assert "For chat" in cli("save","qwen",plain=True)
    for variant in ["chat","original"]:
        single=cli("save","qwen","--variant",variant,"--dry-run")["data"]
        assert len(single["pack_items"])==1
    cmd=["save","qwen","--variant","both"]
    plan=cli(*cmd,"--dry-run")["data"]
    assert plan["download_bytes"]==info["family"]["both_bytes"] and len(plan["pack_items"])==2
    assert not server.payloads
    path=root/"plan"
    path.write_text(json.dumps(plan))
    apply=["--apply-plan",path,"--yes"]
    server.denied=True
    cli(*apply,code=10)
    assert not server.payloads
    server.denied=False
    server.corrupt=True
    failure=cli(*apply,code=6)
    assert failure["error"]["code"]=="DAMAGED" and failure["incomplete"]
    assert len(failure["sealed"])==1 and len(cli("list")["data"]["models"])==1
    server.corrupt=False
    # Evict the first transfer cache without touching the sealed copy.
    staging=root/"vault/.reliquary/staging"
    first,=[p for p in staging.glob("transfer-*") if any(f.read_bytes()==fixture() for f in p.rglob("data.part"))]
    first.rename(root/"evicted")
    payloads=list(server.payloads)
    retry=cli(*cmd,"--dry-run")["data"]
    kept,missing=retry["pack_items"]
    assert kept["reuse"]["model_id"]==cli("list")["data"]["models"][0]["id"]
    assert "reuse" not in missing and retry["download_bytes"]==missing["bytes"]
    assert retry["peak_bytes"]==single["peak_bytes"]
    assert kept["retry_allowance_bytes"]==0 and kept["bytes"]==len(fixture())
    assert "Already verified" in cli(*cmd,"--dry-run",plain=True)
    fresh=root/"retry"
    fresh.write_text(json.dumps(retry))
    server.denied=True
    cli("--apply-plan",fresh,"--yes",code=10)
    server.denied=False
    weight,=(root/"vault/models").glob("*/*/files/*.gguf")
    weight.write_bytes(bytes(len(fixture())))
    cli("--apply-plan",fresh,"--yes",code=6)
    assert server.payloads==payloads
    weight.write_bytes(fixture())
    cli("--apply-plan",fresh,"--yes",code=4)
    assert server.payloads==payloads
    result=cli(*cmd,"--yes")["data"]
    assert result["reused_bytes"]==len(fixture()) and server.payloads==payloads+[server.original]
    again=cli(*cmd,"--dry-run")["data"]
    assert again["download_bytes"]==again["peak_bytes"]==0
    assert all(item["reuse"] for item in again["pack_items"])
    original=cli("save","qwen","--variant","original","--yes")["data"]
    assert original["model_ids"]==result["model_ids"][1:]
    assert server.payloads==payloads+[server.original]
    assert len(set(result["model_ids"]))==2
    assert len(cli("list")["data"]["models"])==2
    cli(*apply,code=4)
    print("Family metadata, combined plan, denial, corrupt second item, independent seals and replay passed")

class Origin(BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass
    def do_GET(self):
        assert "Authorization" not in self.headers
        s=self.server
        s.calls.append(self.path)
        if self.path=="/api/models?search=example&filter=gguf&sort=downloads&limit=50":
            data=json.dumps([dict(id=name,downloads=count) for name,count in [
                ("last/gguf",99),("first/gguf",99),("other/example",1),
                ("other/example",1),("Qwen/trial",5),("../invalid",2000)]]).encode()
            self.send_response(200)
            self.send_header("Content-Length",str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if self.path==f"/api/models/{s.vision['repo']}/revision/{s.vision['revision']}?blobs=true":
            siblings=[dict(rfilename=f["path"],size=f["size"],lfs=dict(size=f["size"],
                sha256="0"*64 if s.swap and f["role"]=="projector" else f["hash"]))
                for f in s.vision["files"] if f["algorithm"]=="sha256"]
            data=json.dumps(dict(id=s.vision["repo"],sha=s.vision["revision"],private=False,
                                 gated=False,siblings=siblings)).encode()
            self.send_response(200)
            self.send_header("Content-Length",str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        for repo,(rev,name,data) in s.entries.items():
            if self.path==f"/api/models/{repo}/revision/{rev}?blobs=true":
                data=json.dumps(dict(id=repo,sha="a"*40 if rev=="main" else rev,private=False,gated=s.denied and repo==s.original,
                    cardData=dict(license="custom"),siblings=[dict(rfilename=name,size=len(data),
                    lfs=dict(size=len(data),sha256=sha256(data).hexdigest()))])).encode()
                self.send_response(200)
                break
            if self.path==f"/{repo}/resolve/{rev}/{name}":
                s.payloads.append(repo)
                if s.corrupt and repo==s.original:
                    data=bytes(len(data))
                self.send_response(206)
                self.send_header("Content-Range",f"bytes 0-{len(data)-1}/{len(data)}")
                break
        else:
            self.send_error(400)
            return
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)

if not __debug__ or sys.argv[1:] not in ([], ["--gallery"], ["--native"]):
    raise SystemExit("Enable assertions and optionally choose --gallery or --native")

with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Origin) as server:
    root=Path(tmp).resolve()
    server.socket=tls(root).wrap_socket(server.socket,server_side=True)
    server.calls=[]
    server.payloads=[]
    server.vision=next(m for m in tomllib.loads(Path("data/models.toml").read_text())["models"] if m["reason"]=="vision")
    server.swap=server.corrupt=server.denied=False
    model=next(m for m in tomllib.loads(Path("data/models.toml").read_text())["models"]
               if m["reason"]=="multilingual")
    server.original="Qwen/Qwen2.5-1.5B-Instruct"
    header=b'{"x":{"dtype":"U8","shape":[1],"data_offsets":[0,1]}}'
    server.entries={model["repo"]:(model["revision"],model["files"][-1]["path"],fixture()),
                    server.original:("989aa7980e4cf806f80c7fef2b1adb7bc71aa306","model.safetensors",text(header)+b"x")}
    for repo in ["other/example","Qwen/trial","first/gguf"]:
        server.entries[repo]=("main","archive.gguf",fixture())
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        if sys.argv[1:]:
            from gallery_family import exercise
            exercise(root, server, model["repo"], native=sys.argv[1] == "--native")
        else:
            run(root,server)
    finally:
        server.shutdown()
