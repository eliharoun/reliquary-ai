"""Private Hub metadata and provider fixtures, no external traffic or model."""
from http.server import BaseHTTPRequestHandler, HTTPServer, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import sys
import tempfile
import threading
import delegation
from agent_save import Origin,BODY
from https_gate import BIN,REV,REPO,tls
from contracts.cpu_rehearsal import check_format


def trial(root,origin):
    delegation.BIN=BIN
    vault=root/"drive"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"home"),HF_TOKEN="sentinel",
             RLQ_FIXTURE_PORT=str(origin.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    subprocess.run([BIN,"--vault",vault,"vault","create","--yes"],env=env,capture_output=True,check=True)
    other=root/"other-drive"
    subprocess.run([BIN,"--vault",other,"vault","create","--yes"],env=env,capture_output=True,check=True)
    with delegation.client(env,vault,"--level","save","--allow-save",REPO+"@"+REV,
                           "--disclose-to","huggingface.co") as (call,_):
        pid=call("plan_save",dict(repo=REPO,revision=REV))["plan_id"]
        call("request_approval",dict(plan_id=pid))
    count=len(origin.requests)
    assert count and not origin.payloads
    origin.denied=True
    mode="original"
    requests=[]
    calls=[]
    request=root/"home"/f"agent-{pid}.request"
    class Local(BaseHTTPRequestHandler):
        def log_message(self,*args):
            pass
        def do_GET(self):
            calls.append(self.path)
            assert self.path==inventory
            if mode=="revoked":
                request.rename(root/"withheld")
            item=(dict(model="demo",size=100,digest="b"*64) if provider=="ollama" else
                  dict(type="llm",key="owner/demo",loaded_instances=[dict(id="demo")]))
            self.respond(dict(models=[item]))
        def do_POST(self):
            calls.append(self.path)
            assert self.path==chat
            raw=self.rfile.read(int(self.headers["Content-Length"]))
            assert all(value.encode() not in raw for value in [pid,str(root),"sentinel","file.bin"])
            body=json.loads(raw)
            ctx=json.loads(body["messages"][1]["content"])
            if provider=="ollama":
                assert body["think"] is False
                assert "response_format" not in body
                schema=body["format"]
            else:
                assert "format" not in body and "think" not in body
                assert body["response_format"]["json_schema"]["strict"] is True
                schema=body["response_format"]["json_schema"]["schema"]
                assert body["response_format"]==dict(type="json_schema",
                    json_schema=dict(name="reply",strict=True,schema=schema))
            check_format(schema,ctx["permitted"],ctx["request"])
            # The grammar must retain both constants on every retry without
            # reflecting the rejected tool's arguments back to the provider.
            save,=[branch["properties"] for branch in schema["anyOf"]
                   if branch["properties"].get("action",{}).get("const")=="plan_save"]
            assert save["input"]["properties"]=={
                "repo":{"type":"string","const":REPO}, "variant":{"type":"string","const":"original"}}
            assert b"other/input" not in raw
            if only and not ctx["observations"]:
                guide=body["messages"][0]["content"]
                assert 'plan_save' in guide and '"variant":"original"' in guide
                assert REPO not in guide and "list_models" not in guide
            if only:
                assert [t["action"] for t in ctx["permitted"]]==["plan_save"]
                assert all(obs == {"error":"INVALID_RESPONSE"} or obs.get("action")=="plan_save"
                           for obs in ctx["observations"])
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
            elif mode in ("list_models","list_drives"):
                reply=dict(action=mode,input={})
            else:
                reply=dict(action="plan_save",input=args)
            message=dict(role="assistant",content=json.dumps(reply))
            if provider=="ollama":
                self.respond(dict(model="demo",done=True,done_reason="stop",message=message))
            else:
                self.respond(dict(model="demo",choices=[dict(finish_reason="stop",message=message)]))
        def respond(self,obj):
            data=json.dumps(obj).encode()
            self.send_response(200)
            self.send_header("Content-Type","application/json")
            self.send_header("Content-Length",str(len(data)))
            self.end_headers()
            self.wfile.write(data)
    def run(*args,code=0,omit=None,drive=vault):
        requests.clear()
        calls.clear()
        cmd=[BIN,"--json","--vault",drive,"ask","estimate","--with",provider]
        if omit not in ("model","both"):
            cmd.extend(["--local-model","demo"])
        if omit not in ("recipient","both"):
            cmd.extend(["--disclose-to",f"127.0.0.1:{port}"])
        cmd.extend(["--cached-save-only",pid] if only else ["--allow-inventory","--cached-save",pid])
        p=subprocess.run([*cmd,*args],capture_output=True,env=env,timeout=15)
        assert p.returncode==code,(p.returncode,code)
        assert pid.encode() not in p.stdout and len(origin.requests)==count and not origin.payloads
        if code==2:
            assert not calls
            return
        return json.loads(p.stdout).get("data")
    def snapshot():
        return {p:(p.stat().st_mtime_ns,p.stat().st_ino,p.stat().st_size) for p in root.rglob("*")}
    for provider,port,inventory,chat in (
        ("ollama",11434,"/api/ps","/api/chat"),
        ("lmstudio",1234,"/api/v1/models","/v1/chat/completions"),
    ):
        with HTTPServer(("127.0.0.1",port),Local) as server:
            threading.Thread(target=server.serve_forever,daemon=True).start()
            try:
                only=True
                before=snapshot()
                run(drive=other,code=10)
                assert not calls
                for omit in ("model","recipient","both"):
                    run(omit=omit,code=2)
                for conflict in (("--allow-models",),("--allow-drives",),("--allow-inventory",),
                                 ("--cached-save",pid),("--allow-log",),("--allow-job",pid),
                                 ("--copy-to",vault),("--add-from",root)):
                    run(*conflict,code=2)
                assert before==snapshot()
                for only in (False,True):
                    before=snapshot()
                    preview=run("--dry-run","--offline") if only else run("--dry-run")
                    assert "plan_save" in preview["permitted"] and not calls
                    expected = ["plan_save"] if only else ["list_models", "list_drives", "plan_save"]
                    assert preview["first_actions"] == expected
                    if only:
                        assert preview["permitted"]==["plan_save"] and not preview["disclosed"]
                        run("--offline",code=5)
                        assert not calls
                    for mode in ("original","default"):
                        data=run()
                        assert requests[0]["observations"] == []
                        offered = [tool["action"] for tool in requests[0]["permitted"]]
                        assert data["first_actions"] == offered == preview["first_actions"]
                        assert data["permitted"] == preview["permitted"]
                        if only:
                            assert data["permitted"]==["plan_save"]
                        step,=data["inspections"]
                        assert step["action"]=="plan_save"
                        result=step["result"]
                        assert result["cached"] and result["preview_only"] and result["refresh_required"]
                        assert not result["network"] and result["download_bytes"]==len(BODY)
                        assert result["revision"]==REV and len(requests)==2
                        assert calls==[inventory,chat,inventory]*2
                    for mode in (("other","list_models","list_drives") if only else ("other",)):
                        run(code=10)
                        assert len(requests)==2 and requests[1]["observations"]==[{"error":"INVALID_RESPONSE"}]
                        assert requests[0]["permitted"]==requests[1]["permitted"]
                        assert calls==[inventory,chat,inventory]*2
                    assert before==snapshot()
                    mode="revoked"
                    run(code=4)
                    assert calls==[inventory] and not requests and (root/"withheld").exists()
                    (root/"withheld").rename(request)
                    original=request.read_bytes()
                    try:
                        request.write_bytes(original[:-1])
                        run(code=6)
                        assert not calls
                    finally:
                        request.write_bytes(original)
            finally:
                server.shutdown()
    from contracts.pending_estimate import verify
    verify(root,vault,pid,REPO,REV,len(BODY),native=sys.argv[1:]==["--native"])
    assert len(origin.requests)==count and not origin.payloads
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
