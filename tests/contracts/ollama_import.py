"""Installed macOS Ollama create contract with a disposable, inert GGUF."""
from hashlib import sha256
import http.client
import json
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
    models.mkdir()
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
    assert b"Ollama CLI" in human.stdout and b"0.35.1" in human.stdout and str(root).encode() not in human.stdout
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
            assert source.stat()==original and source.read_bytes()==data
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
