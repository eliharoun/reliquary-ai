"""Private provider comparison with a TLS Hub and inert single-file GGUF."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import platform
import struct
import sys
import subprocess
import tempfile
import threading

from https_gate import BIN,REPO,REV,tls
from fit import text

def gguf(elements=1,split=None,layers=2,limit=4096):
    ints={"llama.block_count":layers,"llama.embedding_length":4096,"llama.attention.head_count":32,
          "llama.attention.head_count_kv":8,"llama.context_length":limit}
    if split is not None:
        ints.update({"split.no":split,"split.count":2})
    strings={"general.architecture":"llama","tokenizer.ggml.model":"fixture",
             "tokenizer.chat_template":"inert"}
    b=struct.pack("<4sIQQ",b"GGUF",3,1,len(ints)+len(strings))
    for k,v in strings.items():
        b+=text(k)+struct.pack("<I",8)+text(v)
    for k,v in ints.items():
        b+=text(k)+(struct.pack("<IH",2,v) if k.startswith("split.") else struct.pack("<II",4,v))
    b+=text("tensor"+("" if split is None else str(split)))+struct.pack("<IQIQ",1,elements,0,0)
    return b+bytes(-len(b)%32+4*elements)

NAME="sample-Q4_K_M.gguf"
LARGE = sys.argv[1:] == ["--read-sample"]
DATA=gguf(1 << 26 if LARGE else 1)
INFERENCE=sys.argv[1:] == ["--ollama-inference"]
if INFERENCE:
    if not __debug__:
        raise RuntimeError("Live provider checks require assertions")
    from contracts.tiny_llama import gguf as tiny
    NAME="tiny-F32.gguf"
    DATA=tiny()
HASH=sha256(DATA).hexdigest()
SPLIT=sys.argv[1:]==["--split"]
FILES=({f"sample-Q4_K_M-0000{i+1}-of-00002.gguf":gguf(split=i) for i in (1,0)}
       if SPLIT else {NAME:DATA})
SECOND_REV="2"*40
SMALL={"small-Q4_K_M.gguf":gguf()}
class Origin(BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass
    def do_GET(self):
        assert "Authorization" not in self.headers
        revision,files=(SECOND_REV,SMALL) if SECOND_REV in self.path else (REV,FILES)
        if self.path==f"/api/models/{REPO}/revision/{revision}?blobs=true":
            data=json.dumps(dict(id=REPO,sha=revision,private=False,gated=False,siblings=[
                dict(rfilename=name,size=len(raw),lfs=dict(size=len(raw),sha256=sha256(raw).hexdigest())) for name,raw in files.items()])).encode()
            self.send_response(200)
        else:
            name=self.path.rsplit("/",1)[-1]
            assert self.path==f"/{REPO}/resolve/{revision}/{name}"
            raw=files[name]
            first,last=map(int,self.headers["Range"].removeprefix("bytes=").split("-"))
            assert first>=0 and first % (8<<20)==0 and last+1==min(first+(8<<20),len(raw))
            data=memoryview(raw)[first:last+1]
            self.send_response(206)
            self.send_header("Content-Range",f"bytes {first}-{last}/{len(raw)}")
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def trial(root, *, generation=False, pair=False):
    vault=root/"vault"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"))
    private_fingerprints=[]
    def run(*args,code=0,binary=BIN,where=vault):
        r=subprocess.run([binary,"--json","--vault",where,*args],env=env,
                         capture_output=True,timeout=60)
        assert all(value not in r.stdout+r.stderr for value in private_fingerprints)
        assert r.returncode==code,(args,r.returncode,r.stdout[:480],r.stderr[:200])
        if "run" in args:
            assert str(root).encode() not in r.stdout+r.stderr
        if "--drill" in args and code == 6:
            assert str(root).encode() not in r.stdout+r.stderr
            error=json.loads(r.stdout)["error"]
            assert error["code"]=="DRILL_INCOMPLETE"
            return error["inspection"]
        return json.loads(r.stdout).get("data")
    run("vault","create","--yes")
    with ThreadingHTTPServer(("127.0.0.1",0),Origin) as server:
        server.socket=tls(root).wrap_socket(server.socket,server_side=True)
        env.update(RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
        thread=threading.Thread(target=server.serve_forever,daemon=True)
        thread.start()
        try:
            run("save",REPO,"--name","sample","--revision",REV,"--variant","gguf","--yes")
            if SPLIT:
                # The provider digests match each individual file. A duplicate
                # name across files still cannot define a single weight set.
                SMALL.clear()
                SMALL.update({n:b.replace(b"tensor1",b"tensor0") for n,b in FILES.items()})
                run("save",REPO,"--name","duplicate","--revision",SECOND_REV,"--variant","gguf","--yes",code=6)
                assert not list(vault.glob("models/*/duplicate*"))
            if LARGE or pair:
                run("save",REPO,"--name","small","--revision",SECOND_REV,"--variant","gguf","--yes")
        finally:
            server.shutdown()
            thread.join()
    env["RELIQUARY_OFFLINE"]="1"
    before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    report=run("run","sample","--dry-run")
    assert report["status"]=="missing_runtime"
    expected=[["files/"+name,len(data),sha256(data).hexdigest()] for name,data in sorted(FILES.items())]
    if INFERENCE:
        from contracts.live_ollama import exercise
        assert report["inputs"]["weight_bytes"] == len(DATA)
        assert report["inputs"]["inputs_sha256"] == sha256(
            json.dumps(expected, separators=(",", ":")).encode()).hexdigest()
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        return exercise(root, vault, report["model_id"], NAME, DATA)
    assert report["inputs"]==dict(context=4096,weight_files=len(expected),weight_bytes=sum(len(v) for v in FILES.values()),
                                  template_sha256=sha256(b"inert").hexdigest(),
                                  inputs_sha256=sha256(json.dumps(expected,separators=(",",":")).encode()).hexdigest())
    assert not any(name in json.dumps(report) for name in FILES)
    if pair:
        assert run("run","small","--dry-run")["status"]=="missing_runtime"
        from runtime_selection import exercise
        key,_=exercise(root,vault,run,generation=True)
        return report["model_id"],key
    if SPLIT:
        assert run("check","--drill",code=6)["outcomes"]==[report]
        short=run("run","sample","--context","512","--dry-run")
        assert short["inputs"]==dict(report["inputs"],context=512)
        run("run","sample","--context","4097","--dry-run",code=2)
        human=subprocess.run(["target/debug/reliquary","--vault",vault,"run","sample","--dry-run"],
                             env=env,capture_output=True,check=True,timeout=30)
        assert report["inputs"]["inputs_sha256"].encode() in human.stdout
        assert report["inputs"]["template_sha256"].encode() in human.stdout
        assert b"Context in tokens  4096" in human.stdout
        assert b"Verified weight files  2" in human.stdout and str(root).encode() not in human.stdout
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        pin,=(root/"state").glob("*.pin")
        pin.rename(root/"held-pin")
        unconfirmed,=run("check","--drill",code=6)["outcomes"]
        assert "inputs" not in unconfirmed
        (root/"held-pin").rename(pin)
        assert run("run","sample","--dry-run")==report
        tail,=vault.glob("models/*/*/files/*00002-of-00002.gguf")
        saved=tail.read_bytes()
        tail.write_bytes(saved.replace(b"tensor1",b"tensor0"))
        run("fit","sample","--on","16GB Mac",code=6)
        tail.write_bytes(saved[:-1]+b"x")
        failed,=run("check","--drill",code=6)["outcomes"]
        assert failed["status"]=="failed_verification" and "inputs" not in failed
        print("Two ordered signed GGUF shards, input digest, no path leakage and damaged tail rejection passed")
        return
    if LARGE:
        sample=report["drive_read"]
        assert sample["same_volume"] and isinstance(sample["local_space_sufficient"],bool)
        assert sample["sample_bytes"]==256<<20 and sample["bytes_per_second"]>0
        assert sample["below_threshold"]==(sample["bytes_per_second"]<200_000_000)
        assert sample["copy_bytes"]==len(DATA) and sample["copy_peak_bytes"]==2*len(DATA)+(64<<20)
        assert not report["execution"] and before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        assert sample["required_local_bytes"]==sample["copy_peak_bytes"]+(2<<30)
        assert sample["local_space_sufficient"]==(sample["local_shortfall_bytes"]==0)
        assert "runtime_peak_bytes" not in sample
        rows=run("check","--drill",code=6)["outcomes"]
        assert len(rows)==2 and all(r["status"]=="missing_runtime" for r in rows)
        row,other=sorted(rows,key=lambda r:r["drive_read"]["copy_bytes"],reverse=True)
        observed=row["drive_read"]
        assert other["drive_read"]["bytes_per_second"]==observed["bytes_per_second"]
        assert other["drive_read"]["copy_bytes"]==len(gguf())
        assert "drive_read" not in run("run","small","--dry-run")
        assert observed["sample_bytes"]==256<<20 and observed["bytes_per_second"]>0
        assert observed["copy_bytes"]==len(DATA) and observed["required_local_bytes"]==sample["required_local_bytes"]
        assert not row["execution"] and before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        if sys.platform=="darwin" and platform.machine()=="arm64":
            from runtime_selection import exercise
            exercise(root,vault,run,budget=True)
        file,=vault.glob("models/*/*/files/"+NAME)
        with file.open("r+b") as f:
            f.seek(-1,2)
            f.write(b"x")
        before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        damaged=run("check","--drill",code=6)["outcomes"]
        assert sorted(r["status"] for r in damaged)==["failed_verification","missing_runtime"]
        assert all("drive_read" not in r for r in damaged)
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        print("One 256 MiB sample across models, checked copy budget and rejection of damaged samples passed")
        return
    assert "drive_read" not in report
    if sys.argv[1:] == ["--lmstudio-loaded"]:
        from contracts.lmstudio_loaded import exercise
        return exercise(root, vault, report, DATA, BIN)
    if sys.argv[1:] == ["--ollama-chat"]:
        from contracts.ollama_chat import exercise
        return exercise(root,vault,run,report,DATA,BIN)
    if sys.argv[1:] == ["--ollama-import"]:
        from contracts.ollama_import import exercise
        exercise(root,vault,run,report,NAME,DATA)
        # Model a 32 MiB KV cache per layer at 8192 tokens. The inert
        # header makes the default exceed physical RAM without allocating it.
        ram = int(subprocess.check_output(["/usr/sbin/sysctl", "-n", "hw.memsize"]))
        source = root / "context-bound"
        source.mkdir()
        (source / NAME).write_bytes(gguf(layers=ram // (32 << 20) + 1, limit=8192))
        model = run("add", source, "--source", "folder-chat", "--yes")["model_id"]
        check = ("run", model, "--engine", "ollama", "--dry-run")
        assert run(*check)["status"] == "too_large"
        assert run(*check, "--context", "512")["inputs"]["context"] == 512
        store = root / "short-context-store"
        store.mkdir(mode=0o700)
        for folder in ("blobs", "manifests"):
            (store / folder).mkdir(mode=0o700)
        env.pop("RELIQUARY_OFFLINE")
        preview = ("import-ollama", model, "--provider-folder", store, "--dry-run")
        run(*preview, code=2)
        plan = run(*preview, "--context", "512")
        assert plan["input"]["context"] == 512
        for binary in ("target/debug/rlq", "target/debug/reliquary"):
            human = subprocess.run([binary, "--plain", "--vault", vault, *preview, "--context", "512"],
                                   stdin=subprocess.DEVNULL, env=env, capture_output=True,
                                   check=True, timeout=45)
            assert b"Context in tokens  512" in human.stdout
            assert str(root).encode() not in human.stdout
        assert not any(store.glob("*/*"))
        print("Short import context fits when default exceeds physical RAM")
        return
    if generation:
        from runtime_selection import exercise
        return exercise(root, vault, run, generation=True)
    if sys.argv[1:] == ["--runtime-selection"]:
        from runtime_selection import exercise
        exercise(root, vault, run)
        return
    if sys.argv[1:] == ["--linux-runtime-selection"]:
        from runtime_selection import exercise
        exercise(root, vault, run, linux_selection=True)
        return
    lm=root/"external"
    lm.mkdir()
    file=lm/NAME
    file.write_bytes(DATA)
    ollama=root/"ollama"
    item="manifests/registry.example/user/sample/latest"
    manifest=ollama/item
    manifest.parent.mkdir(parents=True)
    (ollama/"blobs").mkdir()
    def blob(media,data):
        key=sha256(data).hexdigest()
        (ollama/"blobs"/("sha256-"+key)).write_bytes(data)
        return dict(mediaType=media,digest="sha256:"+key,size=len(data))
    model="application/vnd.ollama.image.model"
    config=blob("application/vnd.oci.image.config.v1+json",b"{}")
    layer=blob(model,DATA)
    def set_manifest(config,layer):
        manifest.write_text(json.dumps(dict(schemaVersion=2,config=config,layers=[layer])))
    set_manifest(config,layer)
    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    def review(engine,*flags,code=0):
        before=snapshot()
        data=run("run","sample","--dry-run","--engine",engine,*flags,code=code)
        assert before==snapshot()
        if code==0:
            assert not data["execution"] and not data["history"]
            return data["provider"]
    assert review("lmstudio")["weight_copy_bytes"]==len(DATA)
    placement=dict(repository="reliquary/"+report["model_id"],mode="copy",source_sha256=HASH,compared_sha256=None)
    assert review("lmstudio")["lmstudio"]==placement
    linked=review("lmstudio","--connected-drive")
    assert linked["lmstudio"]==dict(placement,mode="connected")
    assert linked["requires_drive"] and linked["weight_copy_bytes"]==0
    review("ollama","--connected-drive",code=2)
    review("lmstudio","--provider-folder",vault,code=2)
    opts=["--provider-folder",lm]
    assert review("lmstudio",*opts)["weight_match"] is True
    assert review("lmstudio",*opts)["lmstudio"]==dict(placement,compared_sha256=HASH)
    alias=Path("target/debug/reliquary")
    human=subprocess.run([alias,"--vault",vault,"run","sample","--engine","lmstudio",*opts,"--dry-run"],
                         env=env,capture_output=True,timeout=60)
    assert human.returncode==0 and b"matches the saved SHA-256" in human.stdout
    assert str(root).encode() not in human.stdout
    assert human.stdout.count(HASH.encode())==2
    file.write_bytes(DATA[:-1]+b"x")
    assert review("lmstudio",*opts)["lmstudio"]==dict(placement,compared_sha256=sha256(file.read_bytes()).hexdigest())
    assert review("lmstudio",*opts)["weight_match"] is False
    assert review("lmstudio",*opts)["weight_copy_bytes"]==len(DATA)
    flags=["--provider-folder",ollama,"--provider-item",item]
    assert "lmstudio" not in review("ollama",*flags)
    assert review("ollama",*flags)["weight_match"] is True
    assert review("ollama",*flags)["weight_copy_bytes"]==0
    # CI runners without Ollama can still compare a local copy. A matching
    # weight gives no permission to contact a service or change residency.
    imported="manifests/registry.ollama.ai/reliquary/0193a000-1111-7000-8000-1111ccdd1234/latest"
    (ollama/imported).parent.mkdir(parents=True)
    (ollama/imported).write_bytes(manifest.read_bytes())
    before=snapshot()
    find=["--provider-folder",ollama,"--find-copy","--dry-run"]
    quick=run("run",report["model_id"],"--engine","ollama",*find,binary="target/debug/rlq")
    assert quick["provider"]["weight_match"] and not quick["execution"]
    run("run","sample","--engine","ollama",*find,code=2,binary="target/debug/rlq")
    for action in ("load","unload"):
        args=["ollama-memory",action,report["model_id"],"--provider-folder",ollama,
              "--provider-item",imported,"--context","512"]
        preview=run(*args,"--dry-run")
        assert preview==run(*args[:3],*find,"--context","512",binary="target/debug/rlq")
        assert preview["provider"]["weight_match"] and preview["inputs"]["context"]==512
        assert not preview["execution"] and not preview["history"]
        assert str(root) not in json.dumps(preview)
        run(*args,code=5)
        run(*args,"--yes",code=2)
    assert before==snapshot()
    set_manifest(layer,blob(model,b"other"))
    assert review("ollama",*flags)["weight_match"] is False
    set_manifest(config,layer)
    (ollama/"blobs"/("sha256-"+HASH)).write_bytes(b"fake")
    review("ollama",*flags,code=6)
    run("run","sample","--engine","ollama","--yes",code=6)
    assert next((vault/"models").rglob(NAME)).read_bytes()==DATA
    # Fit alerts are a separate approved change, never part of a plain look.
    def media():
        return {p:p.lstat().st_mtime_ns for p in vault.rglob("*")}
    before=media()
    prior=snapshot()
    run("fit","--remember","--on","32GB Mac","--yes",code=2)
    run("fit","sample","--remember","--yes",code=2)
    run("fit","--remember","--context","256","--yes",code=2)
    run("fit","--remember",code=4)
    preview=run("fit","--remember","--dry-run")
    assert not preview["network"] and not preview["execution"] and prior==snapshot()
    assert "fitting_models" not in preview and report["model_id"] not in json.dumps(preview)
    plan=root/"private-plan"
    plan.write_text(json.dumps(preview))
    result=run("--apply-plan",plan,"--yes")
    assert result["newly_fitting"]==["sample"]
    saved,=(m for m in run("list")["models"] if m["id"]==report["model_id"])
    assert result["fitting_models"]==[dict(model_id=saved["id"],name="sample",content_id=saved["content_id"])]
    assert result["operation_id"]==preview["plan_id"] and result["vault_id"]==preview["vault_id"]
    assert str(root) not in json.dumps(result) and "rlq --offline" not in json.dumps(result)
    run("--apply-plan",plan,"--yes",code=4)
    unchanged=run("fit","--remember","--yes")
    assert unchanged["newly_fitting"]==[] and "fitting_models" not in unchanged
    private=root/"state/drives.json"
    state=json.loads(private.read_bytes())
    entry,=state["capacity"].values()
    assert len(entry["fingerprint"])==64 and len(entry["eligible"])==1
    assert entry["eligible"]==[report["model_id"]]
    assert entry["fingerprint"] not in json.dumps(result)
    assert entry["fingerprint"] not in json.dumps(run("vault","list"))
    assert entry["fingerprint"] not in json.dumps(run("log"))
    private_fingerprints.append(entry["fingerprint"].encode())
    vault_id=preview["vault_id"]
    assert state["capacity"]=={vault_id:entry}
    clear=("fit","--clear-remembered")
    prior=snapshot()
    run(*clear,code=4)
    pending=run(*clear,"--dry-run")
    assert pending["input"]=={"action":"clear_fit"} and pending["vault_id"]==vault_id
    assert pending["destination"]=="RELIQUARY_HOME/drives.json"
    assert not any(pending[key] for key in ("network","execution","disclosure","trust_change","permanent"))
    assert str(root) not in json.dumps(pending) and report["model_id"] not in json.dumps(pending)
    assert prior==snapshot()
    # Simulate an older machine's private baseline in this disposable profile.
    # No catalogue field other than the saved capacity changes.
    plan.write_text(json.dumps(pending))
    prior_host=sha256(b"synthetic previous capacity").hexdigest()
    private_fingerprints.append(prior_host.encode())
    state["capacity"][vault_id]=dict(fingerprint=prior_host,eligible=[])
    private.write_text(json.dumps(state))
    prior=snapshot()
    run("--apply-plan",plan,"--yes",code=4)
    assert prior==snapshot()
    human=subprocess.run([alias,"--vault",vault,"--plain","fit","--remember","--yes"],
                         env=env,capture_output=True,check=True,timeout=30)
    command=f'rlq --offline --vault PATH run {saved["id"]} --dry-run --no-history'
    assert human.stdout.splitlines().count(command.encode())==1
    assert b"does not confirm that chat works" in human.stdout
    for private_value in [str(root).encode(),*private_fingerprints]:
        assert private_value not in human.stdout+human.stderr
    prior=snapshot()
    followup=subprocess.run([BIN,"--json",*(vault if arg=="PATH" else arg for arg in command.split()[1:])],
                            env=env,capture_output=True,check=True,timeout=60)
    checked=json.loads(followup.stdout)["data"]
    assert checked["model_id"]==saved["id"] and not checked["history"] and not checked["execution"]
    assert snapshot()==prior
    assert json.loads(private.read_bytes())["capacity"]=={vault_id:entry}
    assert run("fit","--remember","--yes")["newly_fitting"]==[]
    # A direct clear must also invalidate an earlier pending remember.
    remember=root/"pending-remember"
    remember.write_text(json.dumps(run("fit","--remember","--dry-run")))
    plan.write_text(json.dumps(run(*clear,"--dry-run")))
    run("--apply-plan",plan,"--yes")
    cleared=json.loads(private.read_bytes())
    assert "capacity" not in cleared
    assert cleared["history"][-1]==[json.loads(plan.read_text())["plan_id"],"fit.clear",vault_id]
    prior=snapshot()
    run("--apply-plan",plan,"--yes",code=4)
    run("--apply-plan",remember,"--yes",code=4)
    run(*clear,"--dry-run",code=3)
    run("fit","sample")
    assert prior==snapshot()
    assert run("fit","--remember","--yes")["newly_fitting"]==["sample"]
    assert run("fit","--remember","--yes")["newly_fitting"]==[]
    assert json.loads(private.read_bytes())["capacity"]=={vault_id:entry}
    assert before==media()
    # The same vault contains a declared small model and two local archives.
    for label, layers, limit in [("heavy",256,8192),("tiny",1,4096)]:
        folder=root/label
        folder.mkdir()
        (folder/(label+".gguf")).write_bytes(gguf(32,layers=layers,limit=limit))
        run("add",folder,"--yes")
    def compare(*args):
        rows=run("fit",*args,"--on","4GB")["estimates"]
        return {r["name"]:r for r in rows}
    prior=snapshot()
    opts=["--context","4096"]
    rows=compare(*opts)
    large=rows["heavy"]
    small=rows["sample"]
    assert large["estimate"]["rating"]=="too_large"
    assert rows["tiny"]["chat_input"]=="archive_only"
    assert large["smaller_model"]==dict(model_id=small["model_id"],name="sample",
        context=4096,minimum_bytes=small["estimate"]["minimum_bytes"])
    assert "smaller_model" not in small
    assert "smaller_model" not in compare()["heavy"]
    assert "smaller_model" not in compare("heavy",*opts)["heavy"]
    human=subprocess.run([alias,"--vault",vault,"--plain","fit","--on","4GB",*opts],
                         env=env,capture_output=True,check=True,timeout=30)
    assert b"Smaller saved chat model" in human.stdout
    assert ("rlq fit "+small["model_id"]+" --context 4096").encode() in human.stdout
    assert snapshot()==prior
    print("Same-context fit suggestions, archive exclusion and scoped read passed")
    print("Fit baseline changes, approved clear, one-time notices after reset, privacy and stale plan refusal passed")
    print("Provider checks, same-name mismatch, config-only match refusal and no mutation passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
