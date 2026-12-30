"""Installed macOS Ollama create contract with a disposable, inert GGUF."""
from hashlib import sha256
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import time

BIN = "/Applications/Ollama.app/Contents/Resources/ollama"
DIGEST = "5f0e245e8369a66b7b24654c51c8ec95f3eab9a1e263f6e95e20d2d4374b8e26"
REQUIREMENT = 'anchor apple generic and identifier "ai.ollama.ollama" and certificate leaf[subject.OU] = "3MU9H2V9Y9"'


def exercise(root, vault, run, report, name, data):
    assert sha256(Path(BIN).read_bytes()).hexdigest()==DIGEST
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "-R="+REQUIREMENT, BIN],
                   check=True, timeout=15)
    home = root/"isolated"
    home.mkdir(mode=0o700)
    models = home/"models"
    models.mkdir(mode=0o700)
    source, = vault.glob("models/*/*/files/"+name)
    original = source.stat()
    assert source.read_bytes() == data
    digest = sha256(data).hexdigest()
    model = report["model_id"]
    slug = "reliquary/"+model
    manifest = models/"manifests/registry.ollama.ai"/slug/"latest"
    args = ["run","sample","--engine","ollama","--dry-run"]
    preview = run(*args)["provider"]
    assert preview["weight_copy_bytes"] == len(data) and not preview["import_approved"]
    assert preview["installation_checked"] and preview["tested_cli_version"]=="0.35.1"
    human=subprocess.run(["target/debug/rlq","--vault",vault,*args],
                         env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),RELIQUARY_OFFLINE="1"),
                         capture_output=True,check=True,timeout=30)
    assert all(term in human.stdout for term in
               (b"Ollama CLI", b"llama-server", b"0.35.1", b"cannot identify the running service"))
    assert str(root).encode() not in human.stdout
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port = sock.getsockname()[1]
    env = dict(HOME=str(home),TMPDIR=str(home),PATH="/usr/bin:/bin",
               OLLAMA_NO_CLOUD="1",OLLAMA_NOPRUNE="1",OLLAMA_MODELS=str(models),
               OLLAMA_HOST=f"127.0.0.1:{port}")
    policy = f"""(version 1)
(allow default)
(deny network-outbound network-inbound network-bind)
(allow network-bind network-inbound (local ip "localhost:{port}"))
(allow network-outbound (remote ip "localhost:{port}"))
(deny file-write* (subpath "/"))
(allow file-write* (subpath (param "HOME")) (literal "/dev/null"))
(deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath "/private/var/root"))
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.secd"))
(deny process-exec)
(allow process-exec (literal (param "BIN")))
"""
    command = ["/usr/bin/sandbox-exec","-D","BIN="+BIN,"-D","HOME="+str(home),"-p",policy,BIN]
    opts = dict(cwd=home,env=env,stdin=subprocess.DEVNULL)
    help_text = subprocess.run([*command,"create","--help"],**opts,check=True,
                               capture_output=True,timeout=15).stdout
    assert b"ollama create MODEL" in help_text and b"-f, --file" in help_text
    (home/"Modelfile").write_text(f"FROM {source}\n")
    with subprocess.Popen([*command,"serve"],**opts,stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as server:
        try:
            for _ in range(100):
                assert server.poll() is None
                conn = http.client.HTTPConnection("127.0.0.1",port,timeout=2)
                try:
                    conn.request("GET","/api/version")
                    version=json.loads(conn.getresponse().read(4096))["version"]
                    assert version=="0.35.1",version
                    break
                except ConnectionRefusedError:
                    time.sleep(.1)
                finally:
                    conn.close()
            else:
                raise TimeoutError()
            assert server.poll() is None and not manifest.exists()
            assert not (models/"blobs"/("sha256-"+digest)).exists()
            store_probe(models,port)
            gallery = os.environ.get("RLQ_GALLERY_IMPORT") == "1"
            if gallery:
                from contracts.gallery_ollama import gallery_import
                gallery_import(root, vault, models, port, model, data, server, apply=False)
            product_import(root,vault,models,port,source,data,original)
            if gallery:
                gallery_import(root, vault, models, port, model, data, server, apply=True)
            assert (models/"blobs"/("sha256-"+digest)).read_bytes()==data
            result=subprocess.run([*command,"create",slug,"-f","Modelfile"],**opts,
                                  capture_output=True,timeout=30)
            assert result.returncode==0,result.stderr[-500:]
            assert server.poll() is None
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait(timeout=5)
            assert source.stat().st_ino==original.st_ino and source.read_bytes()==data
    assert sha256(Path(BIN).read_bytes()).hexdigest()==DIGEST
    layer, = [x for x in json.loads(manifest.read_bytes())["layers"]
              if x["mediaType"]=="application/vnd.ollama.image.model"]
    assert layer["digest"]=="sha256:"+digest and layer["size"]==len(data)
    blob=models/"blobs"/("sha256-"+digest)
    assert not blob.is_symlink() and not blob.samefile(source) and blob.read_bytes()==data
    flags=["--provider-folder",models,"--provider-item",manifest.relative_to(models)]
    matched=run(*args,*flags)["provider"]
    assert matched["weight_match"] and matched["weight_copy_bytes"]==0
    blob.write_bytes(data[:-1]+b"x")
    run(*args,*flags,code=6)
    assert source.read_bytes()==data
    print("Ollama",version,"isolated create, independent GGUF copy, exact match and tamper refusal passed")

def product_import(root,vault,models,port,source,data,original):
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"state"),RLQ_FIXTURE_OLLAMA=str(port))
    def cli(*args,code=0,where=models,context=None,error=None):
        flags=[] if context is None else ["--context",str(context)]
        r=subprocess.run(["target/fixture-rlq","--json","--vault",vault,*args,
                          "import-ollama","sample","--provider-folder",where,*flags],
                         env=env,capture_output=True,timeout=60)
        assert r.returncode==code,(r.returncode,r.stdout[:350],r.stderr[-240:])
        assert str(root).encode() not in r.stdout
        reply=json.loads(r.stdout)
        if error:
            assert reply["error"]["code"]==error
        return reply.get("data")
    with source.open("rb") as extra:
        probe=subprocess.run(["target/fixture-rlq","--import-channel-probe"],env=env,pass_fds=(extra.fileno(),),timeout=5)
        assert probe.returncode==1
    cli("--offline","--dry-run",code=5)
    cli("--dry-run",where=vault,code=2)
    before={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    plan=cli("--dry-run")
    assert "context" not in plan["input"]
    for invalid in (0,4097,2**32):
        cli("--dry-run",context=invalid,code=2,error="INVALID_INPUT")
    explicit=cli("--dry-run",context=512)
    assert type(explicit["input"]["context"]) is int and explicit["input"]["context"]==512
    assert explicit["input"]==dict(plan["input"],context=512)
    assert plan["input"]["store_probe_bytes"]==32
    assert plan["network"] and plan["execution"] and plan["disclosure"]
    assert plan["copy_bytes"]==len(data) and plan["peak_bytes"]>=2*len(data)
    assert plan["files"][0]["sha256"]==sha256(data).hexdigest()
    assert plan["destination"]==f"127.0.0.1:{port}/reliquary/"+plan["plan_id"]
    cli(code=4)
    cli("--yes",code=2)
    assert before=={p:p.stat().st_mtime_ns for p in root.rglob("*")}
    saved=root/"apply.json"
    apply=["--apply-plan",saved,"--yes"]
    saved.write_text(json.dumps(explicit))
    cli(*apply,code=4,error="PLAN_CHANGED")
    cli(*apply,context=1024,code=4,error="PLAN_CHANGED")
    assert not (root/"state"/(explicit["plan_id"]+".receipt")).exists()
    saved.write_text(json.dumps(plan))
    cli(*apply,context=512,code=4,error="PLAN_CHANGED")
    cli(*apply,where=root/"isolated",code=4)
    # Substitute an empty private directory at the same path before approval.
    # No request may be sent, and the original plan must still work once restored.
    moved=models.with_name("prior-models")
    models.rename(moved)
    try:
        models.mkdir(mode=0o700)
        cli(*apply,code=4)
        models.rmdir()
    finally:
        moved.rename(models)
    legacy=dict(plan,input=dict(plan["input"]))
    del legacy["input"]["store_probe_bytes"]
    saved.write_text(json.dumps(legacy))
    cli(*apply,code=4)
    assert not (root/"state"/(plan["plan_id"]+".receipt")).exists()
    saved.write_text(json.dumps(dict(plan,execution=False)))
    cli(*apply,code=4)
    saved.write_text(json.dumps(plan))
    dest=models/"manifests/registry.ollama.ai/reliquary"/plan["plan_id"]/"latest"
    dest.parent.mkdir(parents=True,exist_ok=True)
    dest.write_bytes(b"keep")
    cli(*apply,code=4)
    assert dest.read_bytes()==b"keep"
    dest.unlink()
    # A separately approved but incorrect store must fail before any upload.
    wrong=root/"unused-store"
    wrong.mkdir(mode=0o700)
    (wrong/"blobs").mkdir()
    mismatch=cli("--dry-run",where=wrong)
    saved.write_text(json.dumps(mismatch))
    cli(*apply,where=wrong,code=4)
    assert not list((wrong/"blobs").iterdir())
    assert not (models/"blobs"/("sha256-"+sha256(data).hexdigest())).exists()
    assert not list((root/"state").glob("session-*"))
    saved.write_text(json.dumps(plan))
    out=cli(*apply)
    assert out["operation_id"]==plan["plan_id"] and out["ollama_tag"]=="reliquary/"+plan["plan_id"]
    cli(*apply,code=4)
    dest=models/"manifests/registry.ollama.ai/reliquary"/plan["plan_id"]/"latest"
    assert dest.is_file() and source.read_bytes()==data
    conn=http.client.HTTPConnection("127.0.0.1",port,timeout=3)
    try:
        conn.request("GET","/api/tags")
        tags=json.loads(conn.getresponse().read(65536))["models"]
        entry,=[e for e in tags if e["name"]==out["ollama_tag"]+":latest"]
        assert entry["digest"]==sha256(dest.read_bytes()).hexdigest()
    finally:
        conn.close()
    assert not list((root/"state").glob("session-*"))
    assert source.stat()==original
    # The digest alone cannot authorize a different source inode.
    next_plan=cli("--dry-run")
    saved.write_text(json.dumps(next_plan))
    held=source.with_name("prior.gguf")
    source.rename(held)
    try:
        source.write_bytes(data)
        source.chmod(0o600)
        copy=root/"prior-file"
        held.rename(copy)
        cli(*apply,code=4)
        assert not (root/"state"/(next_plan["plan_id"]+".receipt")).exists()
        assert not (models/"manifests/registry.ollama.ai/reliquary"/next_plan["plan_id"]).exists()
    finally:
        source.unlink()
        (root/"prior-file").rename(source)
    print("Approved CLI import, changed source and destination refusal, cleanup and replay passed")

def store_probe(models,port):
    # Establish the installed service's behavior independently of the CLI.
    import secrets
    nonce=secrets.token_bytes(32)
    digest=sha256(nonce).hexdigest()
    def visible(code):
        conn=http.client.HTTPConnection("127.0.0.1",port,timeout=3)
        try:
            conn.request("HEAD","/api/blobs/sha256:"+digest)
            response=conn.getresponse()
            assert response.status==code,response.status
            assert not response.read(1)
        finally:
            conn.close()
    visible(404)
    blob=models/"blobs"/("sha256-"+digest)
    assert blob.parent.is_dir()
    with blob.open("xb") as out:
        out.write(nonce)
    visible(200)
    blob.unlink()
    visible(404)
    print("Ollama blob visibility 404/200/404 passed")
