"""Private catalogue only. Live mode queries one public fixture without credentials."""
import json
from pathlib import Path
import subprocess
import tempfile
import sys

def exercise(root):
    drive=root/"drive"
    def run(*args,status=0,online=False):
        env={"RELIQUARY_HOME":str(root/"private")}
        if not online:
            env["RELIQUARY_OFFLINE"]="1"
        r=subprocess.run(["target/debug/rlq","--json","--vault",drive,*args],env=env,
                         timeout=90,capture_output=True)
        assert r.returncode==status,(args,r.stdout,r.stderr)
        return json.loads(r.stdout).get("data")
    run("vault","create","--yes")
    repo="openai-community/gpt2"
    before={p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    run("save","--later","../bad",status=2)
    plan=run("save","--later",repo,"--dry-run")
    assert not plan["network"] and not plan["execution"]
    assert not run("settings")["wishes"]
    saved=root/"plan.json"
    saved.write_text(json.dumps(plan))
    run("--apply-plan",saved,"--yes")
    run("--apply-plan",saved,"--yes",status=4)
    assert run("settings")["wishes"]==[repo]
    run("check","--sources","--yes",status=5)
    preview=run("check","--sources","--dry-run",online=True)
    assert preview["network"] and preview["disclosure"]
    assert preview["input"]["targets"]==[{"repo":repo,"pin":None}]
    if "--live" in sys.argv:
        row,=run("check","--sources","--yes",online=True)["observations"]
        assert row["revision"] and not row["uncertain"],row
        print(repo,row["revision"],row["licence"])
    assert before=={p:p.stat().st_mtime_ns for p in drive.rglob("*")}
    print("Wish, replay refusal, offline refusal and source disclosure passed")

with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
