"""Whole-pack approval against two pinned synthetic repositories."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from hashlib import sha1, sha256
from pathlib import Path
import json
import subprocess
import tempfile
import threading
import tomllib
from https_gate import BIN, REV, tls

REPOS = ["synthetic/first", "synthetic/second"]
def body(repo):
    return repo.encode()

def entry(repo):
    data = body(repo)
    return f"""
[[models]]
source = "huggingface"
repo = "{repo}"
revision = "{REV}"
variant = "archive"
notes = "fixture"
files = [{{ path="sample.bin", size={len(data)}, sha256="{sha256(data).hexdigest()}" }}]
"""

class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def do_GET(self):
        assert "Authorization" not in self.headers
        repo, = [r for r in REPOS if r in self.path]
        data = body(repo)
        if self.path == f"/api/models/{repo}/revision/{REV}?blobs=true":
            if self.server.denied == repo:
                self.send_error(403)
                return
            digest = sha256(data).hexdigest() if self.server.changed != repo else "f"*64
            evidence = dict(lfs=dict(size=len(data), sha256=digest))
            if repo == REPOS[0]:
                evidence = dict(blobId=sha1(f"blob {len(data)}\0".encode()+data).hexdigest())
            data = json.dumps(dict(id=repo, sha=REV, private=False, gated=False,
                cardData=dict(license=self.server.label if repo == REPOS[0] else "apache-2.0"),
                siblings=[dict(rfilename="notes.txt",size=9,lfs=dict(size=9,sha256="0"*64)),
                dict(rfilename="more.txt",size=12,lfs=dict(size=12,sha256="1"*64)),
                dict(rfilename="sample.bin",
                size=len(data), **evidence)])).encode()
            self.send_response(200)
        else:
            assert self.path == f"/{repo}/resolve/{REV}/sample.bin"
            self.server.payloads.append(repo)
            if repo == self.server.corrupt:
                data = bytes(len(data))
            self.send_response(206)
            self.send_header("Content-Range", f"bytes 0-{len(data)-1}/{len(data)}")
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def trial(root,server):
    server.label = "custom"
    file = root/"pack.toml"
    file.write_text('format=1\nname="trial"\ndescription="local"\n'+''.join(map(entry, REPOS)))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RLQ_FIXTURE_PORT=str(server.server_port),
               RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    drive = root/"vault"
    def run(*args, fail=False):
        p = subprocess.run([BIN,"--json","--vault",drive,*args],env=env,capture_output=True,timeout=45)
        assert (p.returncode!=0)==fail, (args,p.returncode,p.stdout[:500],p.stderr[-400:],server.payloads)
        return json.loads(p.stdout)
    run("vault","create","--yes")
    save = ["pack","save",file]
    run(*save,"--offline","--yes",fail=True)
    one = run(*save,"--index","2","--dry-run")["data"]
    assert one["input"]["repo"]==REPOS[1]
    preview = run(*save,"--dry-run")["data"]
    assert preview["network"] and len(preview["pack_items"])==2
    assert preview["download_bytes"]==sum(map(len,REPOS))
    left,right = preview["pack_items"]
    assert left["licence"]=="custom" and right["licence"]=="apache-2.0"
    assert left["licence_review"]["reference"] is None
    assert "Custom or unknown" in left["licence_review"]["summary"]
    assert right["licence_review"]["reference"]=="https://www.apache.org/licenses/LICENSE-2.0"
    for item in (left,right):
        assert sorted(item["excluded"])==[["more.txt",12,"unselected"],["notes.txt",9,"unselected"]]
    for details in ([],["--details"]):
        text=subprocess.run([BIN,"--plain","--vault",drive,*save,"--dry-run",*details],
            env=env,capture_output=True,text=True,check=True,timeout=45).stdout
        assert text.count("Outside the selection  2  21 B")==2, text[:1000]
        assert ("notes.txt" in text)==bool(details)
        assert "Custom or unknown licence" in text and right["licence_review"]["reference"] in text
        assert left["source_url"] in text and right["source_url"] in text
    assert not server.payloads
    plan = root/"plan.json"
    plan.write_text(json.dumps(preview))
    apply = ["--apply-plan",plan,"--yes"]
    server.label = "mit"
    run(*apply,fail=True)
    server.label = "custom"
    filtered=subprocess.run([BIN,"--plain","--vault",drive,"save",REPOS[0],"--revision",REV,
                             "--exclude","*.txt","--dry-run"],env=env,capture_output=True,
                            text=True,check=True,timeout=45).stdout
    assert "Excluded by filter  2  21 B" in filtered
    assert "Custom or unknown licence" in filtered
    server.denied = REPOS[1]
    run(*apply,fail=True)
    server.denied = None
    server.changed = REPOS[1]
    run(*apply,fail=True)
    server.changed = None
    assert not server.payloads
    assert not list((drive/"models").glob("*/*"))
    applied = run(*apply)
    assert any("recovery export ID" in w for w in applied["warnings"])
    result = applied["data"]
    assert len(set(result["model_ids"]))==2
    assert server.payloads==REPOS
    run(*apply,fail=True)
    assert sorted(p.read_bytes() for p in (drive/"models").glob("*/*/files/sample.bin"))==list(map(body,REPOS))
    assert len(run("list")["data"]["models"])==2
    assert run(*save,"--dry-run")["data"]["download_bytes"]==0
    assert run(*save,"--index","1","--dry-run")["data"]["remote"]["reuse"]
    individual = ["save",REPOS[0],"--revision",REV,"--include","sample.bin"]
    assert run(*individual,"--dry-run")["data"]["download_bytes"]==0
    reused = run(*individual,"--yes")["data"]
    assert reused["model_id"]==result["model_ids"][0] and reused["reused_bytes"]==len(REPOS[0])
    bad = root/"bad.toml"
    bad.write_text(file.read_text().replace(sha256(body(REPOS[0])).hexdigest(),"a"*64))
    assert "DAMAGED" in str(run("pack","save",bad,"--dry-run",fail=True))
    server.label = "mit"
    run(*save,"--dry-run",fail=True)
    server.label = "custom"
    assert server.payloads==REPOS
    exported = root/"export.toml"
    export = ["pack","export",exported,"--offline"]
    apply = ["--offline","--apply-plan",plan,"--yes"]

    def refuse(parent):
        path = parent/"protected.toml"
        for mode in ("--dry-run", "--yes"):
            before = parent.stat().st_mtime_ns
            error = run("pack","export",path,"--offline",mode,fail=True)["error"]
            assert error["code"] == "INVALID_INPUT", error
            assert not path.exists() and parent.stat().st_mtime_ns == before

    # A disconnected drive's remembered location is protected even after a
    # blank, writable directory appears at the old mount point.
    drive = root/"remembered"
    run("vault","create","--offline","--yes")
    remembered = drive
    drive = root/"vault"
    remembered.rename(root/"disconnected")
    remembered.mkdir(mode=0o700)
    refuse(remembered)

    # A second profile's vault cannot be identified from our private records.
    other = root/"other"
    subprocess.run([BIN,"--json","--vault",other,"vault","create","--offline","--yes"],
                   env=dict(env, RELIQUARY_HOME=str(root/"other-state")),
                   check=True, capture_output=True, timeout=45)
    refuse(other/"models")

    # Preview in an ordinary directory. Add a surviving backup seal above
    # that same directory without replacing the reviewed destination inode.
    detached = root/"detached"
    folder = detached/"files"
    folder.mkdir(parents=True, mode=0o700)
    output = folder/"protected.toml"
    clean = run("pack","export",output,"--offline","--dry-run")["data"]
    assert not clean["network"] and not output.exists()
    plan.write_text(json.dumps(clean))
    marker = "repair/model.json.sig.copy"
    (detached/"repair").mkdir()
    (detached/marker).write_bytes(next((drive/"models").glob("*/*/"+marker)).read_bytes())
    before = folder.stat().st_mtime_ns
    assert run(*apply,fail=True)["error"]["code"] == "PLAN_CHANGED"
    assert not output.exists() and folder.stat().st_mtime_ns == before
    refuse(folder)

    reviewed = run(*export,"--dry-run")["data"]
    assert not reviewed["network"] and not exported.exists()
    plan.write_text(json.dumps(reviewed))
    payload = next((drive/"models").glob("*/*/files/sample.bin"))
    replacement = root/"replacement"
    replacement.write_bytes(payload.read_bytes())
    replacement.replace(payload)
    assert run(*apply,fail=True)["error"]["code"]=="PLAN_CHANGED"
    assert not exported.exists()
    fresh = run(*export,"--dry-run")["data"]
    assert reviewed["baseline"] != fresh["baseline"]
    plan.write_text(json.dumps(fresh))
    run(*apply)
    raw = exported.read_text()
    assert str(root) not in raw and fresh["baseline"] not in raw
    models = tomllib.loads(raw)["models"]
    assert [m["repo"] for m in models] == REPOS
    for model in models:
        item, = model["files"]
        assert item["sha256"] == sha256(body(model["repo"])).hexdigest()
    assert run(*apply,fail=True)["error"]["code"]=="PLAN_USED"
    assert exported.read_text()==raw
    rejected = root/"damaged.toml"
    review = run("pack","export",rejected,"--offline","--dry-run")["data"]
    plan.write_text(json.dumps(review))
    payload.write_bytes(bytes(payload.stat().st_size))
    assert run(*apply,fail=True)["error"]["code"]=="DAMAGED"
    assert not rejected.exists() and exported.read_text()==raw
    print("Offline export bound to reviewed file identities and fresh approval passed")
    drive = root/"partial"
    run("vault","create","--yes")
    server.corrupt = REPOS[1]
    run(*save,"--yes",fail=True)
    assert server.payloads == REPOS + [REPOS[0],REPOS[1],REPOS[1]]
    pending, = run("list","--offline")["data"]["unfinished"]
    assert pending["action"] == "download"
    failed, = drive.rglob("failed-*/data.part")
    checkpoint, = json.loads(failed.with_name("data.part.json").read_bytes())
    evidence = json.dumps({"Sha256":sha256(body(REPOS[1])).hexdigest()},separators=(",",":")).encode()
    assert checkpoint["transfer"] == dict(job_id=pending["operation_id"],revision=REV,
        size=len(body(REPOS[1])),generation=1,validator=sha256(evidence).hexdigest())
    assert failed.read_bytes()==bytes(len(REPOS[1]))
    assert [p.read_bytes() for p in (drive/"models").glob("*/*/files/sample.bin")]==[body(REPOS[0])]
    c = json.loads((root/"state/drives.json").read_bytes())
    op,action,vault = c["history"][-1]
    assert action=="pack.entry" and len(c["drives"][vault]["models"])==1
    server.corrupt = None
    run(*save,"--yes")
    assert len(run("list")["data"]["models"])==2
    assert not run("list","--offline")["data"]["unfinished"]
    assert server.payloads[-1]==REPOS[1] and len(server.payloads)==6
    assert failed.read_bytes()==bytes(len(REPOS[1]))
    print("Whole pack passed totals, restricted and changed preflight, replay, both seals and corrupt tail refusal")

with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0), Origin) as server:
    root=Path(tmp).resolve()
    server.socket=tls(root).wrap_socket(server.socket,server_side=True)
    server.changed=server.denied=server.corrupt=None
    server.payloads=[]
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        trial(root,server)
    finally:
        server.shutdown()
