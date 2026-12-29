"""Run with the isolated fixture-hub CLI. Only inert signed archives."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import shutil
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
        if self.path.startswith(API):
            s.metadata.append(self.path)
        if self.path == API+"releases/latest":
            if s.mode=="replace-records" and len(s.metadata)==1:
                original=s.records.with_name("original-records")
                s.records.rename(original)
                shutil.copytree(original,s.records)
            if s.mode=="resume-metadata":
                (s.resume/TARGET/ASSET).write_bytes(ARCHIVE[:13])
            if s.mode=="metadata-host":
                (s.profile/"host.id").write_text("018f7c60-2222-7777-9999-111111111111")
            asset = dict(name=ASSET, size=len(ARCHIVE), browser_download_url="https://github.com"+PATH,
                         digest="sha256:"+sha256(ARCHIVE).hexdigest())
            if s.mode == "mismatch":
                asset["digest"] = "sha256:"+"c"*64
            if s.mode=="lost-checksum":
                asset["digest"]=None
            data = json.dumps(dict(tag_name=VERSION, draft=False, prerelease=s.mode=="unstable",
                              target_commitish=COMMIT, assets=[] if s.mode=="missing" else [asset])).encode()
        elif self.path == API+"git/ref/tags/"+VERSION:
            if s.mode=="annotation-withdraw":
                (s.records/"source.json.sig").rename(s.records/"withdrawn")
            data = json.dumps({"ref":"refs/tags/"+VERSION,"object":{"type":"tag" if s.mode=="annotation-withdraw" else "commit",
                              "sha":"f"*40 if s.mode=="tag" else COMMIT}}).encode()
        elif self.path == API+"git/tags/"+COMMIT:
            data = b"{}"
        elif self.path == SRC:
            s.requests.append("source")
            data, kind = SOURCE, "application/x-gzip"
            if s.mode=="host-change":
                (s.profile/"host.id").write_text("018f7c60-2222-7777-9999-111111111111")
            if s.mode=="withdraw":
                (s.records/"source.json.sig").rename(s.records/"withdrawn")
        elif self.path == PATH:
            s.requests.append("github")
            if s.mode=="move-output":
                s.output.rename(s.output.with_name("moved-output"))
                s.output.mkdir(mode=0o700)
            if s.mode=="mark-output":
                (s.output/".reliquary").mkdir()
            if s.mode=="expose-output":
                s.output.chmod(0o755)
            if s.mode=="resume-redirect":
                (s.resume/"unlisted").write_bytes(b"extra")
            if s.mode=="redirect-stage":
                stage,=set(s.output.iterdir())-s.prior
                stage.rename(stage.with_name("displaced.partial"))
                stage.mkdir(mode=0o700)
            if s.mode=="redirect-withdraw":
                (s.records/"source.json.sig").rename(s.records/"withdrawn")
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
            if s.mode=="resume-delivery":
                (s.resume/"source.json.sig").rename(s.resume/"withdrawn")
            if s.mode=="lock-change":
                lock=s.profile/"lock"
                lock.rename(s.profile/"held")
                lock.write_bytes((s.profile/"held").read_bytes())
                lock.chmod(0o600)
            if s.mode=="late-edit":
                record=s.records/TARGET/"engine.json"
                record.write_bytes(record.read_bytes()+b" ")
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
    def call(*args, fail=False, drive=vault, profile=env):
        p=subprocess.run([BIN,"--vault",drive,"--json",*args],env=profile,capture_output=True,timeout=40)
        assert (p.returncode!=0)==fail,(args[:2],p.returncode,p.stdout[:500],p.stderr[:250])
        for secret in [b"private-sentinel",KEY.encode(),str(src).encode()]:
            assert secret not in p.stdout+p.stderr
        return json.loads(p.stdout)
    call("vault","create","--yes")
    args=["engines","fetch",VERSION,"--from",src,"--to",dest,"--target",TARGET,"--verify-key",KEY]
    s.mode="ok"
    s.metadata=[]
    s.requests=[]

    s.records=src
    s.output=dest.parent
    s.mode="replace-records"
    error=call(*args,"--dry-run",fail=True)["error"]
    assert error["code"]=="PLAN_CHANGED" and s.metadata==[API+"releases/latest"],error
    src.rename(root/"replacement-records")
    (root/"original-records").rename(src)
    for s.mode in ("move-output","mark-output","expose-output"):
        s.requests=[]
        error=call(*args,"--yes",fail=True)["error"]
        assert error["code"]=="PLAN_CHANGED" and s.requests==["source","github"],(error,s.requests)
        if s.mode=="move-output":
            assert not list(s.output.iterdir())
            s.output.rmdir()
            (root/"moved-output").rename(s.output)
        if s.mode=="mark-output":
            (s.output/".reliquary").rmdir()
        s.output.chmod(0o700)
        assert not dest.exists()
        assert all(p.name.endswith(".partial") for p in s.output.iterdir())
    s.mode="ok"
    s.metadata=[]
    s.requests=[]

    def protected(folder):
        fetch=[*args[:6],folder/"download",*args[7:]]
        for mode in ["--dry-run","--yes"]:
            before=folder.stat().st_mtime_ns
            error=call(*fetch,mode,fail=True)["error"]
            assert error["code"]=="INVALID_INPUT",error
            assert not s.metadata and not s.requests
            assert folder.stat().st_mtime_ns==before and not (folder/"download").exists()

    # A blank mount point still belongs to the disconnected drive.
    remembered=root/"remembered"
    call("vault","create","--yes",drive=remembered)
    remembered.rename(root/"disconnected")
    remembered.mkdir(mode=0o700)
    protected(remembered)

    # An unregistered vault must also be recognised without the private profile.
    other=root/"other"
    profile=dict(env,RELIQUARY_HOME=str(root/"other-state"))
    call("vault","create","--yes",drive=other,profile=profile)
    protected(other/"models")

    # A damaged detached seal appears above the unchanged output directory
    # after review. Never contact even the release metadata endpoint.
    sample=root/"sample"
    sample.mkdir()
    (sample/"data").write_bytes(b"example")
    call("add",sample,"--yes",drive=other,profile=profile)
    model,=(other/"models/sample").iterdir()
    detached=root/"detached"
    folder=detached/"files"
    folder.mkdir(parents=True,mode=0o700)
    fetch=[*args[:6],folder/"download",*args[7:]]
    stale=root/"detached-fetch.json"
    stale.write_text(json.dumps(call(*fetch,"--dry-run")["data"]))
    s.metadata=[]
    (detached/"repair").mkdir()
    marker="repair/model.json.sig.copy"
    (detached/marker).write_bytes((model/marker).read_bytes())
    modified=folder.stat().st_mtime_ns
    error=call("--apply-plan",stale,"--yes",*fetch,fail=True)["error"]
    assert error["code"]=="PLAN_CHANGED",error
    assert not s.metadata and not s.requests
    assert folder.stat().st_mtime_ns==modified and not list(folder.iterdir())
    protected(folder)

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
    s.metadata=[]
    old=record.with_name("original")
    record.rename(old)
    record.write_bytes(raw)
    error=call("--apply-plan",saved,"--yes",*args,fail=True)["error"]
    assert error["code"]=="PLAN_CHANGED" and not s.metadata and not s.requests,error
    old.replace(record)
    record.write_bytes(raw+b" ")
    call("--apply-plan",saved,"--yes",*args,fail=True)
    record.write_bytes(raw)
    # Refresh the saved approval after the deliberate record changes so
    # publisher failures exercise the online check rather than a stale plan.
    saved.write_text(json.dumps(call(*args,"--dry-run")["data"]))
    for s.mode in ["mismatch","unstable","missing","tag","lost-checksum"]:
        s.metadata=[]
        call("--apply-plan",saved,"--yes",*args,fail=True)
        assert s.metadata and s.metadata[0]==API+"releases/latest",s.mode
    assert not s.requests and not dest.exists()
    s.records=src
    s.profile=root/"state"
    host=(s.profile/"host.id").read_bytes()
    s.metadata=[]
    s.mode="metadata-host"
    error=call("engines","list","--check",fail=True)["error"]
    assert error["code"]=="PLAN_CHANGED" and s.metadata==[API+"releases/latest"],(error,s.metadata)
    (s.profile/"host.id").write_bytes(host)
    for s.mode in ("metadata-host","annotation-withdraw"):
        s.metadata=[]
        error=call(*args,"--dry-run",fail=True)["error"]
        assert error["code"]=="PLAN_CHANGED",error
        expected=[API+"releases/latest"]
        if s.mode=="metadata-host":
            (s.profile/"host.id").write_bytes(host)
        else:
            expected.append(API+"git/ref/tags/"+VERSION)
            (src/"withdrawn").rename(src/"source.json.sig")
        assert s.metadata==expected and not s.requests and not dest.exists(),s.metadata
    s.mode="redirect-stage"
    s.requests=[]
    s.output=dest.parent
    s.prior=set(dest.parent.iterdir())
    error=call(*args,"--yes",fail=True)["error"]
    assert error["code"]=="PLAN_CHANGED" and not dest.exists(),error
    assert s.requests==["source","github"],s.requests
    for s.mode in ("host-change","lock-change","late-edit","withdraw","redirect-withdraw"):
        s.requests=[]
        prior=set(dest.parent.iterdir())
        error=call(*args,"--yes",fail=True)["error"]
        assert error["code"]=="PLAN_CHANGED",error
        partial,=set(dest.parent.iterdir())-prior
        assert partial.name.endswith(".partial") and not dest.exists()
        assert not (vault/"engines").exists()
        if s.mode=="host-change":
            assert s.requests==["source"]
            (s.profile/"host.id").write_bytes(host)
        elif s.mode=="lock-change":
            assert s.requests==["source","github","delivery"]
            (s.profile/"held").replace(s.profile/"lock")
        elif s.mode in ("withdraw","redirect-withdraw"):
            assert s.requests==(["source"] if s.mode=="withdraw" else ["source","github"]),s.requests
            (src/"withdrawn").rename(src/"source.json.sig")
        else:
            assert s.requests==["source","github","delivery"]
            record.write_bytes(raw)
    interrupted={}
    for s.mode in ["redirect","login","corrupt","extra","gate","bodygate"]:
        prior=set(dest.parent.iterdir())
        s.requests=[]
        error=call(*args,"--yes",fail=True)["error"]
        interrupted[s.mode],=set(dest.parent.iterdir())-prior
        if s.mode in ("login","redirect","gate","bodygate"):
            assert error["code"]=="SOURCE_RESTRICTED", error
        assert not dest.exists() and not (vault/"engines").exists()
        assert s.requests==["source","github"]+([] if s.mode in ("redirect","login") else ["delivery"])
    s.mode="ok"
    s.requests=[]
    original=interrupted["gate"]
    retry=dest.with_name("retried")
    resume=[*args[:6],retry,*args[7:],"--resume-from",original.name]
    preview=call(*resume,"--dry-run")["data"]
    shown=subprocess.run([BIN,"--vault",vault,"--plain",*resume,"--dry-run"],env=env,
                         capture_output=True,check=True,timeout=40).stdout
    assert original.name.encode() in shown and b"New staging folder" in shown
    assert b"Copy this verified archive" in shown
    assert preview["input"]["reused_archives"]==["source.tar.gz"]
    assert preview["download_bytes"]==len(ARCHIVE)
    assert preview["copy_bytes"]==plan["copy_bytes"]+len(SOURCE)
    assert preview["peak_bytes"]==plan["peak_bytes"] and preview["network"]
    for bad in ["../"+original.name,original,interrupted["corrupt"].name]:
        call(*resume[:-1],bad,"--yes",fail=True)
    part=original/TARGET/ASSET
    part.write_bytes(ARCHIVE[:29])
    assert call(*resume,"--dry-run")["data"]["download_bytes"]==len(ARCHIVE)
    part.write_bytes(ARCHIVE+b"x")
    call(*resume,"--dry-run",fail=True)
    part.write_bytes(b"")
    alias=root/"linked"
    alias.hardlink_to(original/"source.tar.gz")
    call(*resume,"--dry-run",fail=True)
    alias.unlink()
    extra=original/"unknown"
    extra.write_bytes(b"x")
    call(*resume,"--dry-run",fail=True)
    extra.unlink()
    stale=root/"stale.json"
    stale.write_text(json.dumps(preview))
    # A resume plan covers all observed members, including the short
    # archive that cannot be reused. Any change requires a fresh review.
    s.resume=original
    for file in [part, original/"source.json.sig", original/TARGET/"engine.json"]:
        stale.write_text(json.dumps(call(*resume,"--dry-run")["data"]))
        s.metadata=[]
        previous=file.with_name("previous")
        file.rename(previous)
        file.write_bytes(previous.read_bytes())
        file.chmod(0o600)
        previous.unlink()
        error=call("--apply-plan",stale,"--yes",*resume,fail=True)["error"]
        assert error["code"]=="PLAN_CHANGED" and not s.metadata,error
        assert not retry.exists() and not s.requests
    for s.mode in ["resume-metadata","resume-redirect","resume-delivery"]:
        s.requests=[]
        s.metadata=[]
        error=call(*resume,"--yes",fail=True)["error"]
        assert error["code"]=="PLAN_CHANGED" and not retry.exists(),error
        if s.mode=="resume-metadata":
            assert s.metadata==[API+"releases/latest"] and not s.requests
            part.write_bytes(b"")
        elif s.mode=="resume-redirect":
            assert s.requests==["github"]
            (original/"unlisted").unlink()
        else:
            assert s.requests==["github","delivery"]
            (original/"withdrawn").rename(original/"source.json.sig")
    s.mode="ok"
    s.requests=[]
    stale.write_text(json.dumps(call(*resume,"--dry-run")["data"]))
    first=original/"source.tar.gz"
    first.write_bytes(bytes(len(SOURCE)))
    call(*resume,"--dry-run",fail=True)
    first.write_bytes(SOURCE)
    call("--apply-plan",stale,"--yes",*resume,fail=True)
    assert not retry.exists() and not s.requests
    snapshot={p:p.stat().st_mtime_ns for p in original.rglob("*")}
    result=call(*resume,"--yes")["data"]
    assert result["reused_bytes"]==len(SOURCE)
    assert s.requests==["github","delivery"]
    assert snapshot=={p:p.stat().st_mtime_ns for p in original.rglob("*")}
    assert (retry/"source.tar.gz").read_bytes()==SOURCE
    assert (retry/TARGET/ASSET).read_bytes()==ARCHIVE
    s.requests=[]
    assert call("--apply-plan",saved,"--yes",*args,fail=True)["error"]["code"]=="PLAN_CHANGED"
    # Simulate interruption after the last archive, before final promotion.
    complete=retry.with_name(".fetch-"+result["operation_id"]+".partial")
    retry.rename(complete)
    full=[*resume[:-1],complete.name]
    ready=call(*full,"--dry-run")["data"]
    assert ready["network"] and ready["download_bytes"]==0
    assert set(ready["input"]["reused_archives"])=={"source.tar.gz",TARGET+"/"+ASSET}
    assert ready["copy_bytes"]==plan["copy_bytes"]+len(SOURCE)+len(ARCHIVE)
    s.mode="mismatch"
    call(*full,"--yes",fail=True)
    s.mode="ok"
    assert call(*full,"--yes")["data"]["reused_bytes"]==len(SOURCE)+len(ARCHIVE)
    assert not s.requests and (retry/TARGET/ASSET).read_bytes()==ARCHIVE
    saved.write_text(json.dumps(call(*args,"--dry-run")["data"]))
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

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Handler) as server:
        root=Path(tmp).resolve()
        server.socket=tls(root).wrap_socket(server.socket,server_side=True)
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            exercise(root,server)
        finally:
            server.shutdown()
