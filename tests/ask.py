"""Offline ask boundary for every backend. Never send a prompt."""
import tempfile
from pathlib import Path
import subprocess
import json

with tempfile.TemporaryDirectory() as folder:
    root=Path(folder).resolve()
    env={"RELIQUARY_HOME":str(root/"home"),"RELIQUARY_OFFLINE":"1"}
    cmd=["target/debug/rlq","--vault",root/"drive","--json"]
    subprocess.run(cmd+["vault","create","--yes"],env=env,check=True,capture_output=True)
    def snapshot():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=snapshot()
    for provider in ("vault","ollama","lmstudio","codex","claude"):
        args=cmd+["ask","prompt-sentinel","--with",provider]
        for extra,code in [([],6),(["--dry-run"],0),(["--yes"],2)]:
            p=subprocess.run(args+extra,env=env,capture_output=True,timeout=10)
            assert p.returncode==code and b"prompt-sentinel" not in p.stdout+p.stderr
            if code==0:
                data=json.loads(p.stdout)["data"]
                assert not data["disclosed"]
                if provider=="vault":
                    import hashlib
                    plan=data["helper"]
                    assert plan["selected"] is None
                    assert plan["suite_sha256"]==hashlib.sha256(Path("evals/ask/v1.yaml").read_bytes()).hexdigest()
                    entries=plan["inventory"]["candidates"]
                    assert len(entries)==2
                    for e in entries:
                        assert len(e["sha256"])==64 and len(e["revision"])==40
                        assert not e["qualified"] and not e["weight_verified_locally"]
                        assert e["minimum_repair_bytes"]>0
                        assert not e["pinned_entry_verified"] and e["save_preview"]==[
                            "rlq","save",e["repo"],"--revision",e["revision"],"--variant",e["path"],"--dry-run"]
                        minimum=4*e["weight_bytes"]+(64<<20)+262144+(2<<30)
                        assert e["minimum_free_bytes"]==minimum
                        assert e["minimum_shortfall_bytes"]==max(0,minimum-plan["free_bytes"])
                else:
                    assert "helper" not in data
    for provider,version in [("codex","0.138.0"),("claude","2.1.153")]:
        args=cmd+["ask","prompt-sentinel","--with",provider]
        for grants in [[],["--allow-inventory"],["--allow-inventory","--allow-log"]]:
            p=subprocess.run(args+grants+["--dry-run"],env=env,capture_output=True,timeout=10,check=True)
            assert b"prompt-sentinel" not in p.stdout+p.stderr and str(root).encode() not in p.stdout
            data=json.loads(p.stdout)["data"]
            assert not data["execution"] and not data["disclosed"] and not data["qualified"]
            assert data["client_version"]==version and data["external"] and data["offline"]
            assert data["recipient"] is None and data["review_each_turn"] and data["max_turns"]==6
            assert ("list_models" in data["permitted"])==bool(grants)
            assert ("get_log" in data["permitted"])==("--allow-log" in grants)
            assert not set(data["permitted"]).intersection({"apply_plan","search_models","approve"})
            human=subprocess.run(args[:3]+args[4:]+grants+["--dry-run"],env=env,capture_output=True,check=True)
            assert version.encode() in human.stdout and b"prompt-sentinel" not in human.stdout+human.stderr
            assert b"recipient" in human.stdout and b"Offline" in human.stdout
        for extra in [["--allow-inventory"],["--allow-inventory","--yes"],
                      ["--local-model","fake","--disclose-to","127.0.0.1:11434"]]:
            p=subprocess.run(args+extra,env=env,capture_output=True,timeout=10)
            assert p.returncode!=0 and b"prompt-sentinel" not in p.stdout+p.stderr
    for provider in ["vault","ollama","lmstudio"]:
        p=subprocess.run(cmd+["ask","request","--with",provider,"--allow-inventory","--dry-run"],
                         env=env,capture_output=True,timeout=10)
        assert p.returncode==2
    assert before==snapshot()
    print("All helper paths stayed local and unchanged")
