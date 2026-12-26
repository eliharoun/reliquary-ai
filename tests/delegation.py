"""A real terminal, a private disposable vault and untrusted stdio clients."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time
from contextlib import contextmanager

BIN = Path("target/debug/rlq").resolve()
@contextmanager
def client(env,drive,*flags):
    args=[BIN,"--vault",drive,"mcp","--allow-inventory",*flags]
    with subprocess.Popen(args,env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as p:
        try:
            seq=0
            def send(method,params,notification=False):
                nonlocal seq
                seq+=1
                msg=dict(jsonrpc="2.0",method=method,params=params)
                if not notification:
                    msg["id"]=seq
                p.stdin.write((json.dumps(msg)+"\n").encode())
                p.stdin.flush()
                if not notification:
                    assert select.select([p.stdout],[],[],8)[0]
                    raw=p.stdout.readline()
                    assert raw and b"sentinel" not in raw and str(drive.parent).encode() not in raw,raw
                    return json.loads(raw)
            send("initialize",dict(protocolVersion="2025-11-25",capabilities={},clientInfo=dict(name="full",version="1")))
            send("notifications/initialized",{},True)
            def call(name,args,fail=False):
                r=send("tools/call",dict(name=name,arguments=args))
                assert ("error" in r)==fail,r
                return None if fail else r["result"]["structuredContent"]
            yield call,{t["name"]:t for t in send("tools/list",{})["result"]["tools"]}
        finally:
            p.terminate()
            p.wait(timeout=3)

def approve(env,plan,answer,expected):
    m,s=pty.openpty()
    try:
        with subprocess.Popen([BIN,"approve",plan],env=env,stdin=s,stdout=s,stderr=s) as p:
            try:
                data=bytearray()
                deadline=time.monotonic()+10
                sent=False
                while time.monotonic()<deadline:
                    if select.select([m],[],[],.1)[0]:
                        data.extend(os.read(m,4096))
                        if not sent and b"Type this plan ID" in data:
                            assert plan.encode() in data and b"mcp.save." in data
                            os.write(m,answer.encode()+b"\n")
                            sent=True
                    elif p.poll() is not None:
                        break
                assert p.poll()==expected,bytes(data)
                return bytes(data)
            finally:
                if p.poll() is None:p.kill()
    finally:
        os.close(m)
        os.close(s)

def trial(root):
    drive=root/"vault"
    home=root/"state"
    env=dict(RELIQUARY_HOME=str(home),HOME=str(root),RELIQUARY_OFFLINE="1",NO_COLOR="1")
    source=root/"sentinel-folder"
    source.mkdir()
    (source/"sentinel.txt").write_bytes(b"sentinel")
    def cli(*args):
        p=subprocess.run([BIN,"--vault",drive,"--json",*args],env=env,capture_output=True,check=True,timeout=20)
        return json.loads(p.stdout)["data"]
    cli("vault","create","--yes")
    model=cli("add",source,"--yes")["model_id"]
    files=lambda:{p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=files()
    with client(env,drive,"--level","save") as (call,tools):
        assert not tools["request_approval"]["annotations"]["readOnlyHint"]
        plan=call("plan_check",dict(model_id=model))["plan_id"]
        args=dict(plan_id=plan)
        assert files()==before
        call("request_approval",dict(args,yes=True),True)
        with client(env,drive,"--level","save") as (foreign,_):
            foreign("request_approval",args,True)
        assert files()==before
        assert call("request_approval",args)["status"]=="awaiting_human"
        call("request_approval",args,True)
        for flags in [["--yes"],["--json"],[]]:
            r=subprocess.run([BIN,"approve",plan,*flags],env=env,capture_output=True,stdin=subprocess.DEVNULL)
            assert r.returncode!=0
        approve(env,plan,"yes",130)
        approve(env,plan,"",130)
        approve(env,plan,plan,0)
        approve(env,plan,plan,4)
        assert not (home/(plan+".receipt")).exists()
        for item in ("agent-signing.key",f"agent-{plan}.request",f"agent-{plan}.approved"):
            assert (home/item).stat().st_mode & 0o777 == 0o600
        swapped=call("plan_check",dict(model_id=model))["plan_id"]
        call("request_approval",dict(plan_id=swapped))
        (home/f"agent-{swapped}.request").write_bytes((home/f"agent-{plan}.approved").read_bytes())
        assert b"Type this plan ID" not in approve(env,swapped,swapped,6)
        stale=call("plan_check",dict(model_id=model))["plan_id"]
        call("request_approval",dict(plan_id=stale))
        cli("settings","set","priority",model,"high","--yes")
        assert b"Type this plan ID" not in approve(env,stale,stale,4)
        bad=call("plan_remove",dict(model_id=model))["plan_id"]
        call("request_approval",dict(plan_id=bad))
        request=home/f"agent-{bad}.request"
        raw=request.read_bytes()
        request.write_bytes(raw[:-1]+bytes([raw[-1]^1]))
        assert b"Type this plan ID" not in approve(env,bad,bad,6)
        assert cli("list")["models"][0]["id"]==model
    print("Separate signed approval, pure preview, replay and session isolation passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp: trial(Path(tmp).resolve())
