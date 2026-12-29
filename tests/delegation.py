"""A real terminal, a private disposable vault and untrusted stdio clients."""
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import signal
import shutil
import subprocess
import tempfile
import time
from contextlib import contextmanager

BIN = Path("target/debug/rlq").resolve()

def wait_for_worker_exit(home, plan):
    # Cancellation wins the decision immediately. Wait for the detached
    # worker to release its lease before editing its accounting fixture.
    started = home / f"agent-{plan}.started"
    deadline = time.monotonic() + 10
    with (home / f"agent-{plan}.claimed").open("rb") as claim:
        while time.monotonic() < deadline:
            if started.exists():
                try:
                    fcntl.flock(claim, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    return
                except BlockingIOError:
                    pass
            time.sleep(.02)
    raise AssertionError("Cancelled worker did not start and release its lease")

@contextmanager
def client(env,drive,*flags,inventory=True):
    args=[BIN,"--vault",drive,"mcp",*(["--allow-inventory"] if inventory else []),*flags]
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
            call.process=p
            yield call,{t["name"]:t for t in send("tools/list",{})["result"]["tools"]}
        finally:
            p.terminate()
            p.wait(timeout=3)

def approve(env,plan,answer,expected,budget=None,target=None,*,cancel_job=None,decline=False):
    command = ["approve",plan] if cancel_job is None else ["job",plan,"--cancel"]
    prompt = b"Type this plan ID" if cancel_job is None else b"Type this job ID"
    if decline:
        command = ["--offline","decline",plan]
        prompt = b"Type this plan ID to decline"
    m,s=pty.openpty()
    try:
        with subprocess.Popen([BIN,*command],env=env,stdin=s,stdout=s,stderr=s) as p:
            try:
                data=bytearray()
                deadline=time.monotonic()+10
                sent=False
                confirmed=False
                targeted=False
                while time.monotonic()<deadline:
                    if select.select([m],[],[],.1)[0]:
                        data.extend(os.read(m,4096))
                        if not sent and prompt in data:
                            assert plan.encode() in data
                            if decline:
                                assert not any(v in data for v in (b"sentinel",b"mcp.",env["HOME"].encode()))
                            else:
                                assert (b"mcp.full." if target is not None else b"mcp.save.") in data
                            if cancel_job is not None:
                                assert cancel_job.encode() in data
                            os.write(m,answer.encode()+b"\n")
                            sent=True
                        if not targeted and b"Type the displayed confirmation ID" in data:
                            assert target is not None and b"Permanent deletion cannot be undone" in data
                            os.write(m,target.encode()+b"\n")
                            targeted=True
                        if not confirmed and b"Type the combined byte total" in data:
                            assert b"50000000000" in data and budget is not None,data
                            os.write(m,budget.encode()+b"\n")
                            confirmed=True
                    elif p.poll() is not None:
                        break
                assert p.poll()==expected,bytes(data)
                if (cancel_job is not None or decline) and expected in (0,130):
                    assert sent
                assert targeted==(target is not None),data
                assert confirmed==(budget is not None),data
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
    def listing(command,*args,profile=home,plain=False):
        p=subprocess.run([BIN,command,"--plain" if plain else "--json",*args],
                         env=dict(env,RELIQUARY_HOME=str(profile)),capture_output=True,check=True,timeout=15)
        for private in (str(root).encode(),b"sentinel",b"mcp.save.",b"mcp.full."):
            assert private not in p.stdout+p.stderr
        if plain:
            return p.stdout
        response=json.loads(p.stdout)
        assert response["action"]==command and response["ok"]
        return response["data"]
    def jobs(*args,**kwargs):
        return listing("jobs",*args,**kwargs)
    def approvals(*args,**kwargs):
        return listing("approvals",*args,**kwargs)
    empty=dict(approvals=[],unavailable=0,next_offset=None)
    assert approvals()==empty and not home.exists()
    assert b"No pending agent requests" in approvals(plain=True) and not home.exists()
    for flags in (["--yes"],["--permanently"],["--dry-run"],["--apply-plan",root/"outside"],
                  ["--vault",drive],["--offset","-1"],["--offset","bad"]):
        p=subprocess.run([BIN,"approvals","--json",*flags],env=env,stdin=subprocess.DEVNULL,
                         capture_output=True,timeout=10)
        assert p.returncode!=0 and not home.exists()
    assert jobs()==dict(jobs=[],unavailable=0,next_offset=None) and not home.exists()
    source=root/"sentinel-folder"
    source.mkdir()
    (source/"sentinel.txt").write_bytes(b"sentinel")
    def cli(*args):
        p=subprocess.run([BIN,"--vault",drive,"--json",*args],env=env,capture_output=True,check=True,timeout=20)
        return json.loads(p.stdout)["data"]
    cli("vault","create","--yes")
    model=cli("add",source,"--yes")["model_id"]
    # Only the test model on this disposable vault may be destroyed.
    scratch=root/"scratch"
    scratch.mkdir()
    (scratch/"a.txt").write_bytes(b"disposable")
    doomed=cli("add",scratch,"--yes")["model_id"]
    select=dict(model_id=doomed,now=True)
    for level in ("look","save"):
        with client(env,drive,"--level",level) as (call,tools):
            assert "now" not in tools["plan_remove"]["inputSchema"]["properties"]
            call("plan_remove",select,True)
    with client(env,drive,"--level","full") as (call,tools):
        assert "now" in tools["plan_remove"]["inputSchema"]["properties"]
        assert not call("plan_remove",dict(model_id=doomed))["permanent"]
        call("plan_remove",dict(select,yes=True),True)
        call("plan_check",select,True)
        assert not {"decline","decline_request","declinereview"}.intersection(tools)
        refused=call("plan_remove",select)["plan_id"]
        refusal=dict(plan_id=refused)
        call("request_approval",refusal)
        for flags in ([],["--yes"],["--json"],["--dry-run"]):
            p=subprocess.run([BIN,*flags,"decline",refused],env=env,input=(refused+"\n").encode(),
                             capture_output=True,timeout=8)
            assert p.returncode==2
        for wrong in ("","yes",refused+" "):
            approve(env,refused,wrong,130,decline=True)
            assert approvals()["approvals"][0]["plan_id"]==refused
        approve(env,refused,refused,0,decline=True)
        assert approvals()==empty
        approve(env,refused,refused,4,decline=True)
        approve(env,refused,refused,4)
        call("apply_plan",refusal,True)
        call("request_approval",refusal,True)
        assert len(cli("list")["models"])==2 and approvals()==empty
        preview=call("plan_remove",select)
        assert preview["permanent"] and preview["effect"]=="permanent"
        assert "irreversible" in preview["warnings"] and preview["delete_bytes"]>=10
        plan=preview["plan_id"]
        args=dict(plan_id=plan)
        assert approvals()==empty
        call("request_approval",args)
        row=dict(plan_id=plan,action="remove.now",effect="permanent",network=False,
                 expires_at=preview["expires_at"])
        assert approvals()==dict(empty,approvals=[row])
        rendered=approvals(plain=True)
        for label in (plan.encode(),b"remove.now",b"Permanent deletion",b"Offline",
                      str(row["expires_at"]).encode(),b"rlq approve PLAN_ID"):
            assert label in rendered
        assert doomed.encode() not in rendered and model.encode() not in rendered
        call("apply_plan",dict(args,target=doomed),True)
        for wrong in ("","yes",model,plan):
            approve(env,plan,plan,130,target=wrong)
            call("apply_plan",args,True)
        assert len(cli("list")["models"])==2
        assert approvals()==dict(empty,approvals=[row])
        approve(env,plan,plan,0,target=doomed)
        assert approvals()==empty
        assert len(cli("list")["models"])==2
        with client(env,drive,"--level","full") as (foreign,_):
            foreign("apply_plan",args,True)
        job=call("apply_plan",args)
        deadline=time.monotonic()+15
        while time.monotonic()<deadline and call("get_job",job)["state"] in ("preflight","applying"):
            time.sleep(.02)
        assert call("get_job",job)["state"]=="succeeded"
        call("apply_plan",args,True)
        assert [item["id"] for item in cli("list")["models"]]==[model]
    print("Permanent delegation required full scope, exact model and plan IDs")
    files=lambda:{p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=files()
    with client(env,drive,"--level","save") as (call,tools):
        assert not tools["request_approval"]["annotations"]["readOnlyHint"]
        assert not set(tools).intersection({"list_jobs","jobs","list_approvals","approvals"})
        check=call("plan_check",dict(model_id=model))
        plan=check["plan_id"]
        args=dict(plan_id=plan)
        assert files()==before
        call("request_approval",dict(args,yes=True),True)
        with client(env,drive,"--level","save") as (foreign,_):
            foreign("request_approval",args,True)
        assert files()==before
        assert call("request_approval",args)["status"]=="awaiting_human"
        assert all(row["plan_id"]!=plan for row in jobs()["jobs"])
        before_listing=files()
        expected=dict(empty,approvals=[dict(plan_id=plan,action="check",effect=check["effect"],
                                            network=False,expires_at=check["expires_at"])])
        assert approvals("--offline")==expected
        assert not (home/f"agent-{plan}.approved").exists()
        assert files()==before_listing
        # A different profile or disconnected vault must not disclose a request ID.
        copied=shutil.copytree(home,root/"approval-profile-copy")
        hidden=dict(empty,unavailable=1)
        assert approvals(profile=copied)==hidden
        away=drive.rename(root/"approval-disconnected")
        try:
            assert approvals()==hidden and plan.encode() not in approvals(plain=True)
        finally:
            away.rename(drive)
        # Unauthenticated names count against the page limit without revealing IDs.
        fakes=[]
        for n in range(32):
            path=home/f"agent-ffffffff-ffff-7000-8000-{n:012x}.request"
            shutil.copyfile(home/f"agent-{plan}.request",path)
            path.chmod(0o600)
            fakes.append(path)
        assert approvals()==dict(empty,unavailable=32,next_offset=32)
        first=approvals(plain=True)
        assert b"rlq approvals --offset 32" in first and b"ffffffff-ffff" not in first
        assert approvals("--offset","32")==expected
        for path in fakes:
            path.unlink()
        assert approvals()==expected
        call("request_approval",args,True)
        for flags in [["--yes"],["--json"],[]]:
            r=subprocess.run([BIN,"approve",plan,*flags],env=env,capture_output=True,stdin=subprocess.DEVNULL)
            assert r.returncode!=0
        assert tools["apply_plan"]["annotations"]["destructiveHint"]
        call("apply_plan",args,True)
        approve(env,plan,"yes",130)
        approve(env,plan,"",130)
        approve(env,plan,plan,0)
        assert approvals()==empty
        original_home=root/"original-profile"
        home.rename(original_home)
        try:
            shutil.copytree(original_home,home)
            assert b"Type this plan ID" not in approve(env,plan,plan,10)
            call("apply_plan",args,True)
            assert not (home/f"agent-{plan}.claimed").exists()
            assert not (home/(plan+".receipt")).exists()
        finally:
            home.rename(root/"replacement-profile")
            original_home.rename(home)
            shutil.rmtree(root/"replacement-profile")
        host=home/"host.id"
        saved_host=host.read_bytes()
        try:
            host.write_text(plan)
            call("list_models",{},True)
            call("apply_plan",args,True)
            assert not (home/f"agent-{plan}.claimed").exists()
            assert b"Type this plan ID" not in approve(env,plan,plan,10)
        finally:
            host.write_bytes(saved_host)
        approve(env,plan,plan,4)
        assert not (home/(plan+".receipt")).exists()
        for item in ("agent-signing.key",f"agent-{plan}.request",f"agent-{plan}.approved"):
            assert (home/item).stat().st_mode & 0o777 == 0o600
        def finish(job):
            deadline=time.monotonic()+15
            while time.monotonic()<deadline:
                status=call("get_job",job)
                if status["state"]=="succeeded":return
                assert status["state"] in ["preflight","applying"],status
                time.sleep(.02)
            raise AssertionError(status)
        call("apply_plan",dict(args,to=str(root)),True)
        job=call("apply_plan",args)
        assert list(job)==["job_id"]
        with client(env,drive,"--level","save") as (foreign,_):
            for action in ["get_job","cancel_job"]:
                foreign(action,job,True)
            foreign("apply_plan",args,True)
        finish(job)
        call("cancel_job",job,True)
        call("apply_plan",args,True)
        assert (home/(plan+".receipt")).exists()
        swapped=call("plan_check",dict(model_id=model))["plan_id"]
        call("request_approval",dict(plan_id=swapped))
        (home/f"agent-{swapped}.request").write_bytes((home/f"agent-{plan}.approved").read_bytes())
        assert approvals()==hidden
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
        damaged=approvals()
        assert damaged["unavailable"]>=2
        for hidden_id in (bad,swapped):
            assert hidden_id not in json.dumps(damaged) and hidden_id.encode() not in approvals(plain=True)
        assert b"Type this plan ID" not in approve(env,bad,bad,6)
        assert cli("list")["models"][0]["id"]==model
    extra=root/"extra"
    extra.mkdir()
    (extra/"other.txt").write_bytes(b"1234567")
    with client(env,drive,"--level","save","--add-from",extra) as (call,_):
        add=call("plan_add",{})["plan_id"]
        args=dict(plan_id=add)
        call("request_approval",args)
        approve(env,add,add,0)
        approval=home/f"agent-{add}.approved"
        original=approval.read_bytes()
        approval.write_bytes((home/f"agent-{add}.request").read_bytes())
        call("apply_plan",args,True)
        approval.write_bytes(original)
        finish(call("apply_plan",args))
        usage=json.loads((home/"usage.json").read_text())
        assert usage["spent"]==7 and not usage["outstanding"],usage
        assert len(cli("list")["models"])==2
        repeat=call("plan_add",{})["plan_id"]
        call("request_approval",dict(plan_id=repeat))
        approve(env,repeat,repeat,0)
        second=call("apply_plan",dict(plan_id=repeat))
        finish(second)
        assert call("get_job",second)["completed_bytes"]==0
        assert json.loads((home/"usage.json").read_text())==usage
    large=root/"cancel"
    large.mkdir()
    (large/"bytes.bin").write_bytes(b"z"*(8<<20))
    with client(env,drive,"--level","save","--add-from",large) as (call,_):
        def authorised():
            pid=call("plan_add",{})["plan_id"]
            call("request_approval",dict(plan_id=pid))
            approve(env,pid,pid,0)
            return pid
        pid=authorised()
        job=call("apply_plan",dict(plan_id=pid))
        assert call("cancel_job",job)["state"]=="cancelled"
        assert call("get_job",job)["state"]=="cancelled"
        wait_for_worker_exit(home, pid)
        assert not (home/(pid+".receipt")).exists()
        ledger=home/"usage.json"
        assert json.loads(ledger.read_text())==usage
        for change in ("crossed","quote_changed","source_changed"):
            if change=="quote_changed":
                pid=call("plan_add",{})["plan_id"]
                call("request_approval",dict(plan_id=pid))
                for wrong in ("","yes","50000000000"):
                    approve(env,pid,pid,130,wrong)
                call("apply_plan",dict(plan_id=pid),True)
                approve(env,pid,pid,0,str(50_000_000_000+(8<<20)))
                usage["spent"]+=1
            else:
                usage["spent"]=7
                ledger.write_text(json.dumps(usage))
                pid=authorised()
                if change=="source_changed":
                    (large/"new").write_text("stale")
                else:
                    usage["spent"]=50_000_000_000
            ledger.write_text(json.dumps(usage))
            job=call("apply_plan",dict(plan_id=pid))
            deadline=time.monotonic()+10
            while time.monotonic()<deadline and call("get_job",job)["state"]=="preflight":
                time.sleep(.02)
            assert call("get_job",job)["state"]=="failed"
            assert not (home/(pid+".receipt")).exists()
            assert json.loads(ledger.read_text())==usage
            assert len(cli("list")["models"])==2
    with client(env,drive,"--level","save","--add-from",large) as (call,_):
        pid=authorised()
        job=call("apply_plan",dict(plan_id=pid))
        start=time.monotonic()
        call.process.send_signal(signal.SIGINT)
        call.process.wait(timeout=.4)
        assert time.monotonic()-start<.4
        assert not call.process.stdout.read()
    def inspect():
        result=subprocess.run([BIN,"job",pid,"--json"],env=env,capture_output=True,timeout=5,check=True)
        assert str(root).encode() not in result.stdout and b"sentinel" not in result.stdout
        status=json.loads(result.stdout)["data"]
        assert status["job_id"]==job["job_id"]
        return status["state"]
    deadline=time.monotonic()+30
    while time.monotonic()<deadline and inspect() in ("preflight","applying"):
        time.sleep(.05)
    assert inspect()=="succeeded"
    before=files()
    report=jobs()
    latest=next(row for row in report["jobs"] if row["plan_id"]==pid)
    assert latest==dict(plan_id=pid,job_id=job["job_id"],action="add",state="succeeded")
    assert report["jobs"]==sorted(report["jobs"],key=lambda row:row["plan_id"],reverse=True)
    assert report["next_offset"] is None
    plain=jobs(plain=True)
    assert pid.encode() in plain and job["job_id"].encode() in plain
    assert before==files()
    def unavailable_status(profile=home):
        p=subprocess.run([BIN,"job",pid,"--json"],env=dict(env,RELIQUARY_HOME=str(profile)),
                         capture_output=True,timeout=5)
        assert p.returncode!=0 and not json.loads(p.stdout)["ok"]
        for private in (str(root).encode(),job["job_id"].encode(),b"sentinel",b"mcp.save."):
            assert private not in p.stdout+p.stderr

    # Knowing a plan ID must not bypass the signed ticket and scope checks
    # used by the owner-only list, even after the worker has finished.
    unavailable_drive=drive.rename(root/"disconnected")
    try:
        hidden=jobs()
        assert not hidden["jobs"] and hidden["unavailable"]>0
        unavailable_status()
    finally:
        unavailable_drive.rename(drive)
    clone=shutil.copytree(home,root/"copied-profile")
    hidden=jobs(profile=clone)
    assert not hidden["jobs"] and hidden["unavailable"]>0
    unavailable_status(clone)
    request=home/f"agent-{pid}.request"
    held=request.rename(root/"held-request")
    try:
        unavailable_status()
        shutil.copyfile(home/f"agent-{pid}.claimed",request)
        request.chmod(0o600)
        unavailable_status()
    finally:
        held.replace(request)
    assert inspect()=="succeeded" and jobs()==report
    # Unsigned names can occupy a page. Never return their IDs or lose access to older jobs.
    fake=[]
    for n in range(32):
        path=home/f"agent-ffffffff-ffff-7000-8000-{n:012x}.claimed"
        shutil.copyfile(home/f"agent-{pid}.claimed",path)
        path.chmod(0o600)
        fake.append(path)
    assert jobs()==dict(jobs=[],unavailable=32,next_offset=32)
    assert jobs("--offset","32")==report
    for path in fake:
        path.unlink()
    assert len(cli("list")["models"])==3
    assert json.loads(ledger.read_text())["spent"]==7+(8<<20)+5
    for raw in [b"",pid.encode()+bytes(64), (home/f"agent-{pid}.claimed").read_bytes(),bytes(4097)]:
        r=subprocess.run([BIN,"--agent-worker"],input=raw,env=env,capture_output=True,timeout=5)
        assert r.returncode!=0 and not r.stdout and not r.stderr
    assert inspect()=="succeeded"
    outcome=home/f"agent-{pid}.outcome"
    outcome.write_bytes((home/f"agent-{pid}.claimed").read_bytes())
    damaged=jobs()
    assert latest not in damaged["jobs"] and damaged["unavailable"]==report["unavailable"]+1
    assert subprocess.run([BIN,"job",pid,"--json"],env=env,capture_output=True).returncode!=0
    # Simulate a crash just before settlement by restoring only the
    # original reservation. Reconciliation must use signed evidence.
    saved=json.loads(ledger.read_text())
    saved["spent"]=7
    saved["outstanding"][pid]=(8<<20)+5
    ledger.write_text(json.dumps(saved))
    destination=root/"backup"
    subprocess.run([BIN,"--vault",destination,"vault","create","--yes"],env=env,check=True,capture_output=True)
    with client(env,drive,"--level","save","--copy-to",destination) as (call,_):
        backup=call("plan_copy",dict(model_id=model))
        copy=backup["plan_id"]
        call("request_approval",dict(plan_id=copy))
        approve(env,copy,copy,0)
        job=call("apply_plan",dict(plan_id=copy))
        finish(job)
        assert call("get_job",job)["completed_bytes"]==8
        spent=json.loads(ledger.read_text())
        assert spent["spent"]==7+(8<<20)+5+8 and not spent["outstanding"],spent
    # Cancel after bytes have actually crossed the copy boundary.
    active=root/"active"
    active.mkdir()
    with (active/"large.bin").open("wb") as data:
        data.truncate(32<<20)
    with client(env,drive,"--level","save","--add-from",active) as (call,_):
        partial=authorised()
        job=call("apply_plan",dict(plan_id=partial))
        deadline=time.monotonic()+20
        while not (home/f"agent-{partial}.progress").exists():
            assert time.monotonic()<deadline,call("get_job",job)
            time.sleep(.002)
        try:
            assert call("cancel_job",job)["state"] in ("cancelling","cancelled")
        except AssertionError:
            print("Cancellation failure evidence",call("get_job",job),
                  sorted(path.suffix for path in home.glob(f"agent-{partial}.*")))
            raise
        while time.monotonic()<deadline:
            state=call("get_job",job)
            if state["state"]=="cancelled":break
            assert state["state"]=="cancelling",state
            time.sleep(.05)
        assert state["state"]=="cancelled" and 0<state["completed_bytes"]<=32<<20,state
        after=json.loads(ledger.read_text())
        assert after["spent"]==spent["spent"]+state["completed_bytes"] and not after["outstanding"]
        assert len(cli("list")["models"])==3
        call("apply_plan",dict(plan_id=partial),True)
    # A real one-shot overage on a tiny disposable transfer.
    over=root/"over"
    over.mkdir()
    (over/"one").write_bytes(b"x")
    after["spent"]=50_000_000_000
    ledger.write_text(json.dumps(after))
    with client(env,drive,"--level","save","--add-from",over) as (call,_):
        pid=call("plan_add",{})["plan_id"]
        call("request_approval",dict(plan_id=pid))
        call("apply_plan",dict(plan_id=pid,budget=50_000_000_001),True)
        approve(env,pid,pid,0,"50000000001")
        job=call("apply_plan",dict(plan_id=pid))
        finish(job)
        call("apply_plan",dict(plan_id=pid),True)
        assert json.loads(ledger.read_text())["spent"]==50_000_000_001
    print("Terminal overage, ledger races and one-use budget passed")
    print("Duplicate reuse, resumed accounting, backup and active cancellation passed")
    print("Detached transfer, private status, forged worker input and interrupt passed")
    print("Approval, replay, scoped jobs, quota, cancellation and stale input passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp: trial(Path(tmp).resolve())
