"""Offline private cache action. Reuse signed test data without invoking it."""
from pathlib import Path
import hashlib
import json
import subprocess
from runtime_inventory import OTHER


def exercise_cache(root, vault, version, target, public, inputs):
    def call(alias, *args, expected=0, home=None):
        env=dict(HOME=str(root), RELIQUARY_HOME=str(home or state), RELIQUARY_OFFLINE="1")
        result=subprocess.run([Path("target/debug")/alias,"--vault",vault,"--json",*args],
                              env=env,capture_output=True,timeout=45)
        assert result.returncode==expected,(args[:2],result.returncode,result.stdout[:300],result.stderr[:200])
        assert public.encode() not in result.stdout+result.stderr
        return json.loads(result.stdout).get("error" if expected else "data")

    def snapshot(folder):
        return {p:(p.lstat().st_mtime_ns,p.lstat().st_ino) for p in folder.rglob("*")}

    args=["engines","cache",version,target,"--verify-key",public]
    original=snapshot(vault)
    for alias in ["rlq","reliquary"]:
        state=root/("cache-"+alias)
        if alias=="reliquary":
            state.mkdir(mode=0o700)
        before=snapshot(root)
        call(alias,*args,expected=4)
        call(alias,*args[:-1],OTHER,"--dry-run",expected=4)
        plan=call(alias,*args,"--dry-run")
        assert before==snapshot(root)
        assert not plan["network"] and not plan["execution"] and not plan["disclosure"]
        assert plan["effect"]=="costly" and plan["peak_bytes"]>=plan["copy_bytes"]>0
        assert plan["copy_bytes"]==sum(p.stat().st_size for p in inputs.rglob("*") if p.is_file())
        assert len(plan["files"])==sum(p.is_file() for p in inputs.rglob("*"))
        assert plan["destination"].startswith("RELIQUARY_HOME/engine-cache-")
        stored=root/(alias+".json")
        stored.write_text(json.dumps(plan))
        replay=["--apply-plan",stored,"--yes"]
        call(alias,*replay,expected=2)
        call(alias,*replay,*args[:-1],OTHER,expected=4)
        assert before.get(state)==snapshot(root).get(state)
        altered=plan.copy()
        altered["destination"]="other"
        stored.write_text(json.dumps(altered))
        call(alias,*replay,*args,expected=4)
        stored.write_text(json.dumps(plan))
        sig=inputs/"engine.json.sig"
        signed=sig.read_bytes()
        sig.write_bytes(signed[::-1])
        call(alias,*replay,*args,expected=4)
        sig.write_bytes(signed)
        assert before.get(state)==snapshot(root).get(state)
        original=snapshot(vault)
        result=call(alias,*replay,*args)
        assert result["operation_id"]==plan["plan_id"]
        assert public.encode() not in (state/"drives.json").read_bytes()
        assert str(vault).encode() not in (state/"drives.json").read_bytes()
        cache=state/plan["destination"].split("/")[-1]
        for f in plan["files"]:
            p=cache/f["path"]
            assert p.read_bytes()==(inputs/f["path"]).read_bytes()
            assert hashlib.sha256(p.read_bytes()).hexdigest()==f["sha256"]
            assert p.stat().st_mode & 0o177==0
        assert all((p.stat().st_mode & 0o077)==0 for p in [cache,*cache.rglob("*")])
        assert not list(state.glob(".engine-*.partial"))
        cached=snapshot(cache)
        call(alias,*replay,*args,expected=4)
        again=call(alias,*args,"--dry-run")
        assert again["copy_bytes"]==0 and again["peak_bytes"]==0
        call(alias,*args,"--yes")
        assert cached==snapshot(cache)
        victim=cache/"payload"/"LICENSE"
        victim.write_bytes(b"changed")
        call(alias,*args,"--yes",expected=6)
        assert victim.read_bytes()==b"changed"
        assert original==snapshot(vault)
    print("Cache preview, fresh profile, independent key, one-use replay, permissions and drift passed")
