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
                assert not json.loads(p.stdout)["data"]["disclosed"]
    assert before==snapshot()
    print("All helper paths stayed local and unchanged")
