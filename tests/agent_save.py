"""One operator-selected HTTPS snapshot. No accounts or external traffic."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from contextlib import contextmanager
from hashlib import sha256
from pathlib import Path
import fcntl
import json
import shutil
import subprocess
import tempfile
import threading
import time
import delegation
from https_gate import BIN, REV, REPO, tls

BODY=b"only these approved bytes"
class Origin(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        s=self.server
        s.requests.append((self.path,self.headers.get("Authorization")))
        if self.path==f"/api/models/{REPO}/revision/{REV}?blobs=true":
            if s.denied:
                self.send_error(403)
                return
            digest="e"*64 if s.changed else sha256(BODY).hexdigest()
            data=json.dumps(dict(id=REPO,sha=REV,private=False,gated=False,
              cardData=dict(license="custom"),siblings=[dict(rfilename="file.bin",
              size=len(BODY),lfs=dict(size=len(BODY),sha256=digest))])).encode()
            self.send_response(200)
        else:
            assert self.path==f"/{REPO}/resolve/{REV}/file.bin",self.path
            s.payloads+=1
            data=bytes(len(BODY)) if s.payloads==1 else BODY
            self.send_response(206)
            self.send_header("Content-Range",f"bytes 0-{len(data)-1}/{len(data)}")
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        if s.stall and self.path.endswith("file.bin"):
            self.wfile.write(data[:1])
            self.wfile.flush()
            s.waiting.set()
            s.resume.wait(timeout=15)
            return
        self.wfile.write(data)

def trial(root,s):
    delegation.BIN=BIN
    drive=root/"drive"
    home=root/"state"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(home),HF_TOKEN="sentinel",
             RLQ_FIXTURE_PORT=str(s.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    subprocess.run([BIN,"--vault",drive,"vault","create","--yes"],env=env,capture_output=True,check=True)
    flags=["--allow-save",REPO+"@"+REV,"--disclose-to","huggingface.co"]
    request=dict(repo=REPO,revision=REV)
    def files():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=files()
    for e,opts in [(env,[]),(dict(env,RELIQUARY_OFFLINE="1"),flags),(env,flags+["--offline"])]:
        with delegation.client(e,drive,"--level","save",*opts) as (call,tools):
            assert "plan_save" not in tools
            call("plan_save",request,True)
    with delegation.client(env,drive,*flags) as (call,tools):
        assert tools["plan_save"]["annotations"]["openWorldHint"]
        assert "apply_plan" not in tools and "search_models" not in tools
        for bad in [dict(request,revision="main"),dict(request,repo="other/input"),
                    dict(request,token="sentinel"),dict(request,url="https://sentinel")]:
            call("plan_save",bad,True)
        assert not s.requests
        s.denied=True
        call("plan_save",request,True)
        s.denied=False
        plan=call("plan_save",request)
        assert plan["network"] and plan["download_bytes"]==len(BODY) and plan["revision"]==REV
        assert plan["reservation_bytes"]==2*len(BODY)
        assert files()==before and not s.payloads
    with delegation.client(env,drive,"--level","save",*flags) as (call,tools):
        refused=call("plan_save",request)["plan_id"]
        call("request_approval",dict(plan_id=refused))
        count=len(s.requests)
        output=delegation.approve(env,refused,refused,0,decline=True)
        assert all(v not in output for v in (REPO.encode(),REV.encode(),str(root).encode()))
        delegation.approve(env,refused,refused,4)
        call("apply_plan",dict(plan_id=refused),True)
        assert len(s.requests)==count and not s.payloads
        s.stall=True
        pid=call("plan_save",request)["plan_id"]
        call("request_approval",dict(plan_id=pid))
        count=len(s.requests)
        before=files()
        for opts in ([],["--offline"]):
            page=subprocess.run([BIN,*opts,"approvals","--json"],env=env,capture_output=True,check=True)
            assert all(token not in page.stdout+page.stderr for token in
                       (REPO.encode(),REV.encode(),b"sentinel",str(root).encode(),b"mcp.save."))
            pending,=json.loads(page.stdout)["data"]["approvals"]
            assert pending["plan_id"]==pid and pending["network"] and pending["action"]=="save"
            assert len(s.requests)==count and files()==before
        assert b"Type this plan ID" not in delegation.approve(dict(env,RELIQUARY_OFFLINE="1"),pid,pid,5)
        assert len(s.requests)==count
        delegation.approve(env,pid,pid,0)
        job=call("apply_plan",dict(plan_id=pid))
        try:
            assert s.waiting.wait(timeout=12)
            # The body reader is waiting for the remainder of its first piece.
            time.sleep(.35)
            start=time.monotonic()
            assert call("cancel_job",job)["state"] in ("cancelling","cancelled")
            while time.monotonic()-start<2:
                state=call("get_job",job)
                if state["state"]=="cancelled":break
                time.sleep(.03)
            assert state["state"]=="cancelled" and state["completed_bytes"]==1,state
            assert time.monotonic()-start<2
            assert not list((drive/"models").glob("*/*"))
            assert json.loads((home/"usage.json").read_text())["spent"]==1
        finally:
            s.resume.set()
        s.stall=False
        s.payloads=0
        for change in [True,False]:
            plan=call("plan_save",request)
            pid=plan["plan_id"]
            args=dict(plan_id=pid)
            call("request_approval",args)
            call("apply_plan",args,True)
            count=len(s.requests)
            off=subprocess.run([BIN,"--offline","approve",pid],env=env,capture_output=True,stdin=subprocess.DEVNULL)
            assert off.returncode and len(s.requests)==count
            text=delegation.approve(env,pid,pid,0)
            assert REV.encode() in text and b"custom" in text and b"huggingface.co" in text
            assert not s.payloads
            s.changed=change
            job=call("apply_plan",args)
            deadline=time.monotonic()+25
            while time.monotonic()<deadline:
                state=call("get_job",job)
                if state["state"] not in ("applying","preflight"):
                    break
                time.sleep(.04)
            call("apply_plan",args,True)
            if change:
                assert state["state"]=="failed" and not s.payloads,state
                assert not (home/f"{pid}.receipt").exists()
                s.changed=False
            else:
                assert state["state"]=="succeeded" and s.payloads==2,state
                assert state["completed_bytes"]==len(BODY)*2
    assert all(auth is None for _,auth in s.requests)
    assert json.loads((home/"usage.json").read_bytes())["spent"]==1+2*len(BODY)
    assert [p.read_bytes() for p in (drive/"models").glob("*/*/files/file.bin")]==[BODY]
    print("Stalled cancellation, pinned save, no-write preview, origin and revision refusal, access gates, replay, retry charge and seal passed")

@contextmanager
def fixture():
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),Origin) as s:
        root=Path(tmp).resolve()
        s.socket=tls(root).wrap_socket(s.socket,server_side=True)
        s.requests=[]
        s.waiting=threading.Event()
        s.resume=threading.Event()
        s.stall=False
        s.denied=s.changed=False
        s.payloads=0
        threading.Thread(target=s.serve_forever,daemon=True).start()
        try:
            yield root,s
        finally:
            s.shutdown()

def check_client_save(server, level, home, vault, product):
    """Only the selected revision may be read through the anonymous fixture."""
    metadata = f"/api/models/{REPO}/revision/{REV}?blobs=true"
    payload = f"/{REPO}/resolve/{REV}/file.bin"
    assert server.requests and server.requests[0] == (metadata, None)
    assert all(path in (metadata, payload) and auth is None for path, auth in server.requests)
    files = list((vault/"models").glob("*/*/files/file.bin"))
    if level == "look":
        assert not files and not server.payloads and not list(home.glob("agent-*"))
        assert not (home/"usage.json").exists()
        return
    assert level == "save" and server.payloads == 2
    assert json.loads((home/"usage.json").read_bytes())["spent"] == 2 * len(BODY)
    (file,) = files
    assert file.read_bytes() == BODY
    assert product("check", file.parents[2].name, "--no-repair")["intact"]

def detached_cancel(root,server):
    delegation.BIN=BIN
    drive,home=root/"drive",root/"state"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(home),
             RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    subprocess.run([BIN,"--vault",drive,"vault","create","--yes"],env=env,capture_output=True,check=True)
    server.stall=True
    try:
        with delegation.client(env,drive,"--level","save","--allow-save",REPO+"@"+REV,
                               "--disclose-to","huggingface.co") as (call,_):
            pid=call("plan_save",dict(repo=REPO,revision=REV))["plan_id"]
            call("request_approval",dict(plan_id=pid))
            delegation.approve(env,pid,pid,0)
            job=call("apply_plan",dict(plan_id=pid))["job_id"]
            assert server.waiting.wait(timeout=12)
        count=len(server.requests)
        offline=dict(HOME=str(root),RELIQUARY_HOME=str(home),RELIQUARY_OFFLINE="1")
        def status():
            report=subprocess.run([BIN,"job",pid,"--json"],env=offline,
                                  capture_output=True,timeout=3,check=True)
            return json.loads(report.stdout)["data"]
        for flags in ([],["--yes"],["--json"]):
            refused=subprocess.run([BIN,"job",pid,"--cancel",*flags],env=offline,
                                   capture_output=True,input=(job+"\n").encode(),timeout=3)
            assert refused.returncode==2
        copied=shutil.copytree(home,root/"copy")
        refused=delegation.approve(dict(offline,RELIQUARY_HOME=str(copied)),pid,job,4,cancel_job=job)
        assert b"Type this job ID" not in refused
        delegation.approve(offline,pid,pid,130,cancel_job=job)
        assert status()["state"]=="applying"
        delegation.approve(offline,pid,job,0,cancel_job=job)
        deadline=time.monotonic()+3
        while (result:=status())["state"]=="cancelling":
            assert time.monotonic()<deadline
            time.sleep(.04)
        assert result["state"]=="cancelled" and result["completed_bytes"]==1,result
        assert b"Type this job ID" not in delegation.approve(offline,pid,job,10,cancel_job=job)
        assert json.loads((home/"usage.json").read_text())["spent"]==1
        assert len(server.requests)==count and not list((drive/"models").glob("*/*"))
    finally:
        server.resume.set()
    print("Detached agent stopped offline by typed job ID after client exit")

def changed_authority(root,server,change):
    delegation.BIN=BIN
    drive,home=root/"drive",root/"state"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(home),
             RLQ_FIXTURE_PORT=str(server.server_port),RLQ_FIXTURE_CA=(root/"ca.pem").read_text())
    subprocess.run([BIN,"--vault",drive,"vault","create","--yes"],env=env,capture_output=True,check=True)
    with delegation.client(env,drive,"--level","save","--allow-save",REPO+"@"+REV,
                           "--disclose-to","huggingface.co") as (call,_):
        server.stall=True
        pid=call("plan_save",dict(repo=REPO,revision=REV))["plan_id"]
        call("request_approval",dict(plan_id=pid))
        delegation.approve(env,pid,pid,0)
        job=call("apply_plan",dict(plan_id=pid))
        try:
            assert server.waiting.wait(timeout=12)
            path=home/f"agent-{pid}.claimed"
            copy=root/"replacement"
            shutil.copyfile(path,copy)
            copy.chmod(0o600)
            with path.open("rb") as held:
                try:
                    fcntl.flock(held,fcntl.LOCK_EX|fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    raise AssertionError("No active claim")
                if change=="profile":
                    home.chmod(0o710)
                elif change=="claim":
                    copy.replace(path)
                    call("get_job",job,True)
                else:
                    kind="started" if change=="start" else "decision"
                    decision=home/f"agent-{pid}.{kind}"
                    if change=="remove":
                        decision.unlink()
                    else:
                        shutil.copyfile(decision,copy)
                        copy.replace(decision)
                deadline=time.monotonic()+5
                while True:
                    try:
                        fcntl.flock(held,fcntl.LOCK_EX|fcntl.LOCK_NB)
                        break
                    except BlockingIOError:
                        assert time.monotonic()<deadline
                        time.sleep(.04)
            assert not list((drive/"models").glob("*/*"))
            assert not (home/f"agent-{pid}.outcome").exists()
            assert not (home/f"agent-{pid}.measured").exists()
            assert json.loads((home/"usage.json").read_bytes())["outstanding"][pid]==2*len(BODY)
            assert server.payloads==1
        finally:
            if change=="profile":
                home.chmod(0o700)
            server.resume.set()
    print("Stalled worker stopped with reservation retained:",change)

if __name__=="__main__":
    with fixture() as (root,s):
        detached_cancel(root,s)
    for change in ("remove","replace","start","claim","profile"):
        with fixture() as (root,s):
            changed_authority(root,s,change)
    with fixture() as (root,s):
        trial(root,s)
