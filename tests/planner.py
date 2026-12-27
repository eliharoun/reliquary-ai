"""F07 offline, read-only use recommendations with pinned metadata."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    env = {"RELIQUARY_HOME":str(root/"home"),"HOME":str(root),"RELIQUARY_OFFLINE":"1"}
    vault=root/"vault"
    def run(*args, plain=False, binary="rlq"):
        r=subprocess.run([Path("target/debug")/binary,"--plain" if plain else "--json","--vault",vault,*args],
                         capture_output=True,env=env,timeout=30,check=True)
        return r.stdout.decode() if plain else json.loads(r.stdout)["data"]
    run("vault","create","--yes")
    folder=root/"priority"
    folder.mkdir()
    (folder/"notes").write_bytes(b"private")
    run("add",folder,"--yes")
    run("settings","set","priority","priority","high","--yes")
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    def plan(n,goals,*options,**kw):
        return run("save","--plan",f"{n}GB","--for",goals,*options,**kw)
    all_goals="code,writing,translate,images,laptop"
    result=plan(250,all_goals)
    assert result==plan(250,"vision,translation,coding,write,small-laptop,code",binary="reliquary")
    assert result["refresh_required"] and result["engine_bytes"] is None
    assert result["observed_utc"]=="2026-12-26" and not result["uncovered"]
    assert result["copies"][0]["proposed"]
    tight=plan(3,"coding")
    copy,=tight["copies"]
    assert copy["proposed"], copy
    assert copy["peak_bytes"]>=2*copy["data_bytes"]+(64<<20)
    assert tight["extra_device_bytes"]==copy["peak_bytes"]+tight["reserve_bytes"]
    assert tight["reserve_bytes"]+copy["peak_bytes"]<=tight["capacity_bytes"]
    assert tight["uncovered"]==["coding"]
    assert not plan(2,"coding")["copies"][0]["proposed"]
    rows=result["recommendations"]
    assert len(rows)==4 and len({r["repo"] for r in rows})==4
    assert sorted(g for r in rows for g in r["covers"])==result["uses"]
    assert sum(r["peak_bytes"] for r in rows if (r["covers"] or r["additional"]) and not r["present"])==result["new_peak_bytes"]
    assert result["copies"][0]["peak_bytes"]+result["new_peak_bytes"]+result["reserve_bytes"]<=result["capacity_bytes"]
    for r in rows:
        assert len(r["revision"])==40 and r["licence"] and r["reason"]
        assert r["repair_bytes"]>0 and r["memory_floor_bytes"]>0
        assert sum(f["size"] for f in r["files"])==r["data_bytes"]
        if "vision" in r["covers"]:
            assert r["data_bytes"]==636275980 and r["repair_bytes"]==31850496+652752
            assert any(f["role"]=="projector" for f in r["files"])
        if "coding" in r["covers"]:
            assert r["ratings"]["coding"]==5 and r["peak_bytes"]==4537243708
    assert sum(r["additional"] for r in rows)==1
    broader=plan(7,"writing","--broader")
    assert not broader["uncovered"] and not broader["copies"][0]["proposed"]
    assert plan(7,"writing")["copies"][0]["proposed"]
    assert plan(1,"coding")["uncovered"]==["coding"]
    assert plan(7,"writing,translation")["new_peak_bytes"]==4537243036
    assert plan(6,"writing,translation")["uncovered"]==["translation","writing"]
    text=plan(250,all_goals,plain=True)
    assert "No destination was checked" in text
    assert "2026-12-26" in text and "Qwen/Qwen2.5-Coder" in text and "projector" in text
    assert text.count("--dry-run")==4 and "--include mmproj-SmolVLM-500M-Instruct-f16.gguf" in text
    assert snapshot()==before
    print("Read-only pinned recommendations, exact peak, aliases, use coverage and priorities passed")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
