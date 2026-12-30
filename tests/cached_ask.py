"""Private Hub metadata and provider fixtures, no external traffic or model."""
from http.server import BaseHTTPRequestHandler, HTTPServer, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading
import delegation
from agent_save import Origin,BODY
from https_gate import BIN,REV,REPO,tls


def trial(root,origin):
    delegation.BIN=BIN
    vault=root/"drive"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"home"),HF_TOKEN="sentinel",
             RLQ_FIXTURE_PORT=str(origin.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    subprocess.run([BIN,"--vault",vault,"vault","create","--yes"],env=env,capture_output=True,check=True)
    with delegation.client(env,vault,"--level","save","--allow-save",REPO+"@"+REV,
                           "--disclose-to","huggingface.co") as (call,_):
        pid=call("plan_save",dict(repo=REPO,revision=REV))["plan_id"]
        call("request_approval",dict(plan_id=pid))
    count=len(origin.requests)
    assert count and not origin.payloads
    origin.denied=True
    mode="original"
    requests=[]
    class Local(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def do_GET(self):
            assert self.path=="/api/ps"
            if mode=="revoked":
                request.rename(root/"withheld")
            self.respond(dict(models=[dict(model="demo",size=100,digest="b"*64)]))
        def do_POST(self):
            assert self.path=="/api/chat"
            raw=self.rfile.read(int(self.headers["Content-Length"]))
            assert all(value.encode() not in raw for value in [pid,str(root),"sentinel","file.bin"])
            body=json.loads(raw)
            assert body["think"] is False
            ctx=json.loads(body["messages"][1]["content"])
            tool,=[s for s in ctx["permitted"] if s["action"]=="plan_save"]
            assert tool["input"]["properties"]["repo"]["const"]==REPO
            args=dict(repo=REPO)
            if mode=="other":
                args["repo"]="other/input"
            if mode=="original":
                args["variant"]="original"
            requests.append(ctx)
            if any("result" in obs for obs in ctx["observations"]):
                reply={"answer":"ok"}
            else:
                reply=dict(action="plan_save",input=args)
            self.respond(dict(model="demo",done=True,message=dict(role="assistant",content=json.dumps(reply))))
        def respond(self,obj):
            data=json.dumps(obj).encode()
            self.send_response(200)
            self.send_header("Content-Type","application/json")
            self.send_header("Content-Length",str(len(data)))
            self.end_headers()
            self.wfile.write(data)
    def run(*args,code=0):
        requests.clear()
        cmd=[BIN,"--json","--vault",vault,"ask","estimate","--with","ollama","--local-model","demo",
             "--allow-inventory","--disclose-to","127.0.0.1:11434","--cached-save",pid,*args]
        p=subprocess.run(cmd,capture_output=True,env=env,timeout=15)
        assert p.returncode==code,(p.stdout[:320],p.stderr[:200])
        assert pid.encode() not in p.stdout and len(origin.requests)==count and not origin.payloads
        return json.loads(p.stdout).get("data")
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    with HTTPServer(("127.0.0.1",11434),Local) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            assert "plan_save" in run("--dry-run")["permitted"] and not requests
            for mode in ("original","default"):
                result=run()["inspections"][0]["result"]
                assert result["cached"] and result["preview_only"] and result["refresh_required"]
                assert not result["network"] and result["download_bytes"]==len(BODY)
                assert result["revision"]==REV and len(requests)==2
            mode="other"
            run(code=10)
            assert len(requests)==2 and before==snapshot()
            request=root/"home"/f"agent-{pid}.request"
            mode="revoked"
            run(code=4)
            assert not requests and (root/"withheld").exists()
            (root/"withheld").rename(request)
            request.write_bytes(request.read_bytes()[:-1])
            run(code=6)
            assert not requests
        finally:
            server.shutdown()
    print("Signed cached archive estimate, scope, tamper refusal and no source traffic passed")

with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Origin) as origin:
    root=Path(tmp).resolve()
    origin.socket=tls(root).wrap_socket(origin.socket,server_side=True)
    origin.requests=[]
    origin.stall=origin.denied=origin.changed=False
    origin.payloads=0
    threading.Thread(target=origin.serve_forever,daemon=True).start()
    try:
        trial(root,origin)
    finally:
        origin.shutdown()
