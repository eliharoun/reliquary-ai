"""Disposable removal plans bind local checks without probing other drives."""
import json
from pathlib import Path
import subprocess
import tempfile
import time
from profile_change import change_host


def trial(root):
    a,b,home,src = (root/name for name in ("a","b","state","sample"))
    env = dict(RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1", HOME=str(root))
    def run(*args, vault=a, human=False, code=0):
        p=subprocess.run(["target/debug/rlq","--plain" if human else "--json","--vault",vault,*args],
                         capture_output=True,env=env,timeout=30)
        assert p.returncode==code, (args,p.returncode,p.stdout[:350])
        return p.stdout.decode() if human else json.loads(p.stdout)["error" if code else "data"]

    for vault in (a,b):
        run("vault","create","--yes",vault=vault)
    src.mkdir()
    (src/"weights").write_bytes(b"a"*(1<<20))
    model=run("add",src,"--yes")["model_id"]
    peer=run("copy",b,"--model",model,"--yes")["vault_id"]
    extra=root/"extra"
    extra.mkdir()
    (extra/"weights").write_bytes(b"other")
    other=run("add",extra,"--yes")["model_id"]
    run("copy",b,"--model",other,"--yes")
    b.rename(root/"offline")
    passed=home/f"{peer}-{model}.pass"
    previous=passed.read_bytes()
    saved=root/"preview.json"
    def preview(*args,status="recent"):
        before={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        plan=run(*args,"--dry-run")
        row,=plan["removal_history"]
        assert row["vault_id"]==peer and row["model_id"]==model
        assert row["status"]==status and row["same_volume_history"]
        assert row["last_seen"] and str(b) not in json.dumps(row)
        human=run(*args,"--dry-run",human=True)
        assert peer in human and "may be offline" in human and "same volume" in human
        if status=="stale":
            assert "180 days" in human
        if row["incomplete_scan"]:
            assert "did not finish" in human
        assert before=={p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        return plan
    remove=("remove",model)
    saved.write_text(json.dumps(preview(*remove)))
    old=json.loads(previous)
    old["time"]=int(time.time())-181*86400
    passed.write_text(json.dumps(old))
    assert run("--apply-plan",saved,"--yes",*remove,code=4)["code"]=="PLAN_CHANGED"
    assert run("list",model)["models"]
    preview(*remove,status="stale")
    preview(*remove,"--now",status="stale")
    scan=passed.with_suffix(".scan")
    scan.write_bytes(b"incomplete")
    preview(*remove,status="unconfirmed")
    scan.write_bytes(b"done")
    passed.unlink()
    preview(*remove,status="never_checked")
    passed.write_bytes(previous)
    pin=passed.with_suffix(".pin")
    raw=pin.read_bytes()
    pin.unlink()
    preview(*remove,status="unconfirmed")
    pin.write_bytes(raw)
    pin.chmod(0o644)
    assert run(*remove,"--dry-run",code=6)["code"]=="CHECK_INCOMPLETE"
    pin.chmod(0o600)
    def interrupt(*args):
        files = {f: f.read_bytes() for f in a.rglob("weights")}
        assert len(files)==2
        change_host(env, a, a, *args)
        assert files == {f: f.read_bytes() for f in a.rglob("weights")}, args
    interrupt(*remove)
    interrupt(*remove, "--now", "--permanently")
    run(*remove,"--yes")
    interrupt("undo")
    run("undo","--yes")
    run(*remove,"--yes")
    empty=("trash","empty","--model",model)
    interrupt(*empty, "--permanently")
    saved.write_text(json.dumps(preview(*empty)))
    passed.write_text(json.dumps(old))
    assert run("--apply-plan",saved,"--yes","--permanently",*empty,code=4)["code"]=="PLAN_CHANGED"
    preview(*empty,status="stale")
    run("remove",other,"--yes")
    multiple=run("trash","empty","--dry-run")
    assert {r["model_id"] for r in multiple["removal_history"]}=={model,other}
    assert len(multiple["removal_history"])==2
    text=run("trash","empty","--dry-run",human=True)
    for target in multiple["deletions"]:
        assert text.count(target["model"]["content_id"])==2
    print("Removal, permanent deletion and trash history, stale replay and offline labels OK")


with tempfile.TemporaryDirectory() as temp:
    trial(Path(temp).resolve())
