"""MCP stdio smoke and authority boundary, disposable vault only."""
from pathlib import Path
import json
import signal
import shutil
import subprocess
import tempfile
import time
import select
from shrink import gguf

def exercise(root):
    env={"RELIQUARY_HOME":str(root/"home"),"RELIQUARY_OFFLINE":"1","HF_TOKEN":"token-sentinel"}
    vault=root/"drive"
    src=root/"private-name"
    src.mkdir()
    (src/"private-file.txt").write_text("secret data")
    (src/"private-file.gguf").write_bytes(gguf("weights",attention=True))
    cmd=["target/debug/rlq","--vault",vault]
    for args in [["vault","create"],["add",src]]:
        subprocess.run(cmd+args+["--yes"],env=env,check=True,capture_output=True,timeout=30)
    backup=root/"backup"
    subprocess.run(["target/debug/rlq","--vault",backup,"vault","create","--yes"],env=env,check=True,capture_output=True)
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    extended=["--allow-inventory","--allow-log","--copy-to",backup,"--add-from",src]
    for args in [["--allow-log"],["--add-from",src],["--copy-to",backup],
                 [*extended,"--install","codex","--dry-run"]]:
        denied=subprocess.run(cmd+["mcp",*args],env=env,stdin=subprocess.DEVNULL,capture_output=True,timeout=5)
        assert denied.returncode!=0
    for flags in [[],["--allow-inventory"],extended]:
        with subprocess.Popen(cmd+["mcp",*flags],env=env,stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            try:
                def request(method,params,number=None):
                    msg={"jsonrpc":"2.0","method":method,"params":params}
                    if number is not None:
                        msg["id"]=number
                    proc.stdin.write((json.dumps(msg)+"\n").encode())
                    proc.stdin.flush()
                    if number is None:
                        return
                    assert select.select([proc.stdout],[],[],8)[0],method
                    line=proc.stdout.readline()
                    assert line,(method,proc.poll())
                    assert not any(b in line for b in [b"private-name",b"private-file",b"secret data",
                                                      b"token-sentinel",str(root).encode()])
                    r=json.loads(line)
                    assert r["id"]==number and r["jsonrpc"]=="2.0"
                    return r
                init=request("initialize",{"protocolVersion":"2025-11-25","capabilities":{},
                    "clientInfo":{"name":"full","version":"1"}},1)
                assert "result" in init,init
                assert init["result"]["serverInfo"]["title"]=="Reliquary AI"
                request("notifications/initialized",{})
                tools=request("tools/list",{},2)["result"]["tools"]
                assert all(t["annotations"]["readOnlyHint"] and not t["annotations"]["destructiveHint"] for t in tools)
                def call(name,args,i):
                    return request("tools/call",{"name":name,"arguments":args},i)
                listed=call("list_models",{},3)
                if flags:
                    expected={"list_models","list_drives","check_fit","plan_set","plan_check","plan_remove","plan_shrink"}
                    if flags==extended:
                        expected.update({"plan_add","plan_copy","get_log"})
                    assert {t["name"] for t in tools}==expected
                    item,=listed["result"]["structuredContent"]["models"]
                    assert set(item)=={"bytes","model_id"}
                    assert "result" in call("check_fit",{"model_id":item["model_id"],"on":"16GB Mac"},4)
                    for idx,(size,uses) in enumerate([("1GB","code"),("4GB","coding"),
                                                     ("250GB","vision,code,coding,write")],150):
                        plan=call("plan_set",dict(size=size,uses=uses),idx)["result"]["structuredContent"]
                        cli=json.loads(subprocess.run(cmd+["--json","save","--plan",size,"--for",uses],
                            env=env,check=True,capture_output=True,timeout=15).stdout)["data"]
                        copies=sum(c["peak_bytes"] for c in cli["copies"] if c["proposed"])
                        budget=cli["capacity_bytes"]-cli["reserve_bytes"]
                        expected_plan={k:cli[k] for k in ("capacity_bytes","reserve_bytes","extra_device_bytes",
                            "refresh_required","observed_utc","new_peak_bytes","uses","uncovered","engine_bytes")}
                        expected_plan.update(proposed_copy_bytes=copies,reserve_shortfall_bytes=max(0,-budget),
                            remaining_bytes=max(budget,0)-copies-cli["new_peak_bytes"],
                            preview_only=True,destination_verified=False,execution=False,network=False)
                        assert plan==expected_plan, plan
                    for idx,extra in enumerate([dict(path=str(root)),dict(execute=True),
                                                dict(uses="private-name")],160):
                        assert "error" in call("plan_set",{"size":"4GB","uses":"code",**extra},idx)
                    selected={"model_id":item["model_id"]}
                    schema=next(t["inputSchema"] for t in tools if t["name"]=="plan_shrink")
                    assert set(schema["properties"])=={"model_id","on","context"}
                    assert schema["required"]==["model_id"] and schema["additionalProperties"] is False
                    shrink=call("plan_shrink",selected,90)["result"]["structuredContent"]
                    assert shrink["preview_only"] and shrink["blocked"] and not shrink["execution"]
                    assert "parent_content_id" not in shrink
                    assert shrink["eligible_precision"] and "target" not in shrink
                    for n,host in enumerate(["4GB","3GB"],180):
                        args=dict(selected,on=host,context=512)
                        proposed=call("plan_shrink",args,n)["result"]["structuredContent"]
                        cli=json.loads(subprocess.run(cmd+["--json","shrink",item["model_id"],"--dry-run",
                            "--on",host,"--context","512"],env=env,capture_output=True,check=True,timeout=15).stdout)["data"]
                        assert proposed["target"]==cli["target"] and proposed["target"]["hypothetical"]
                        assert (proposed["target"]["weight_ceiling_bytes"]>0)==(host=="4GB")
                        assert proposed["blocked"] and not proposed["execution"] and proposed["preview_only"]
                        assert not {"parent_content_id","free_bytes","hardware","on"} & proposed.keys()
                        assert "error" in call("apply_plan",dict(plan_id=proposed["plan_id"]),n+10)
                    for n,bad in enumerate([dict(context=512),dict(on="detected"),dict(on="4GB",context=0),
                            dict(on="4GB",context=4097),dict(on="4GB",path=str(root)),dict(probe=True)],200):
                        assert "error" in call("plan_shrink",dict(selected,**bad),n)
                    assert "error" in call("plan_shrink",dict(selected,execute=True),91)
                    for n,(tool,args) in enumerate([("get_log",{}),("plan_add",{}),("plan_copy",selected)],100):
                        result=call(tool,args,n)
                        if flags!=extended:
                            assert "error" in result
                            continue
                        value=result["result"]["structuredContent"]
                        if tool=="get_log":
                            assert value=={"actions":["add","vault.create"]},value
                        else:
                            assert value["preview_only"] and value["requires_approval"]
                            assert value["copy_bytes"]>=len(b"secret data") and value["peak_bytes"]>0
                            if tool=="plan_copy":
                                assert "same_volume" in value["warnings"]
                                assert value["mode"]=="create"
                        assert "error" in call(tool,dict(args,path=str(root)),n+10)
                        assert "error" in call(tool,dict(args,source="selected",drive="backup"),n+20)
                    for i,action in enumerate(["check","remove"],6):
                        args={"model_id":item["model_id"]}
                        preview=call("plan_"+action,args,i)["result"]["structuredContent"]
                        assert preview["action"]==action and preview["model_id"]==args["model_id"]
                        assert preview["preview_only"] and preview["requires_approval"]
                        assert preview["expires_at"]-preview["created_at"]==1800
                        assert not preview["permanent"] and preview["effect"]=="change"
                        assert preview["warnings"]==(["independent_copy_unconfirmed"] if action=="remove" else [])
                        assert set(preview)=={"plan_id","action","model_id","preview_only","requires_approval",
                            "expires_at","created_at","effect","permanent","peak_bytes","model_bytes","warnings"}
                        assert "error" in call("plan_"+action,dict(args,permanently=True),i+20)
                        assert "error" in call("plan_"+action,{"model_id":"../other"},i+30)
                        assert "error" in call("plan_"+action,{"model_id":"private-name"},i+40)
                        assert "error" in call("apply_plan",{"plan_id":preview["plan_id"]},i+50)
                else:
                    assert "error" in call("plan_set",{"size":"4GB","uses":"code"},150)
                    assert "error" in call("plan_remove",{"model_id":"private-name"},8)
                    assert tools==[] and "error" in listed
                for i,(name,args) in enumerate([("list_models",{"level":"full"}),("apply_plan",{}),
                    ("list_drives",{"vault":str(root)}),("check_fit",{"model_id":"../other"})],10):
                    assert "error" in call(name,args,i)
                if flags==extended:
                    # Replace both granted roots with other actual directories.
                    # Restore them before comparing the original snapshots.
                    for path,tool,args in [(src,"plan_add",{}),(backup,"plan_copy",selected)]:
                        moved=root/"moved"
                        path.rename(moved)
                        try:
                            path.mkdir()
                            assert "error" in call(tool,args,120)
                        finally:
                            path.rmdir()
                            moved.rename(path)
                    # Even a byte-identical profile at the original path is
                    # outside the running session's authority.
                    profile = root/"home"
                    moved = root/"original-profile"
                    profile.rename(moved)
                    try:
                        shutil.copytree(moved,profile)
                        assert "error" in call("list_models",{},121)
                        assert "error" in call("get_log",{},122)
                    finally:
                        profile.rename(root/"replacement-profile")
                        moved.rename(profile)
                        shutil.rmtree(root/"replacement-profile")
                    assert call("list_models",{},123)["result"]==listed["result"]
                start=time.monotonic()
                proc.send_signal(signal.SIGINT)
                proc.wait(timeout=.4)
                assert time.monotonic()-start<.4
                assert proc.stdout.read()==b""
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
    assert before==snapshot()
    print("MCP scope, redaction, tool hints, refusal, no writes and interrupt passed")

with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
