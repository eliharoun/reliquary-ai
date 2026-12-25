"""macOS isolated CLI routing only. No real credentials, task execution or model."""
from http.server import BaseHTTPRequestHandler,HTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from fit import shard

def exercise(root):
    requests=[]
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def do_POST(self):
            n=int(self.headers.get("Content-Length",0))
            assert 0<n<4_194_304
            doc=json.loads(self.rfile.read(n))
            requests.append((self.path,doc.get("model"),self.headers.get("Authorization")=="Bearer synthetic-only"))
            self.send_error(400)
    env={"PATH":"/usr/bin:/bin","HOME":str(root),"CODEX_HOME":str(root/"cx"),
         "RELIQUARY_HOME":str(root/"home"),"RELIQUARY_OFFLINE":"1"}
    (root/"cx").mkdir()
    src=root/"sample"
    src.mkdir()
    for i in range(2):
        (src/f"model-0000{i+1}-of-00002.gguf").write_bytes(shard(i))
    def run(*args):
        p=subprocess.run(["target/debug/rlq","--vault",root/"drive","--json",*args],
                         env=env,capture_output=True,check=True,timeout=15)
        return json.loads(p.stdout)["data"]
    run("vault","create","--yes")
    run("add",src,"--yes")
    with HTTPServer(("127.0.0.1",0),Handler) as server:
        port=server.server_port
        route=run("serve","sample","--for","codex","--port",str(port),"--dry-run")["routing"]
        env[route["credential_variable"]]="synthetic-only"
        profile=f'(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:{port}"))'
        cmd=["/usr/bin/sandbox-exec","-p",profile,"/opt/homebrew/bin/codex","exec",
             "--skip-git-repo-check","--ephemeral","--ignore-user-config","--sandbox","read-only",
             *route["arguments"],"Respond with OK. Do not use tools."]
        with subprocess.Popen(cmd,cwd=root,env=env,stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,stderr=subprocess.PIPE) as proc:
            try:
                server.timeout=10
                server.handle_request()
                if not requests and proc.poll() is not None:
                    print(proc.stderr.read(320).decode(errors="replace").replace(str(root),"<test>"))
                assert requests==[("/v1/responses","sample",True)],requests
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=5)
        print("Codex request path, model and synthetic key confirmed. No generation.")

with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
