"""F28. Validate CLI privacy and malformed task handling without a runtime."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

def run(root):
    file=root/"private.yaml"
    raw="""name: Test
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: names
    prompt: "private-sentinel"
    checks: [{valid_json: true}]
"""
    def cli(*args,status=0,timeout=30):
        p=subprocess.run(["target/debug/rlq","--json","--vault",root/"drive",*args],
                         env=dict(RELIQUARY_HOME=str(root/"home"),RELIQUARY_OFFLINE="1"),
                         capture_output=True,timeout=timeout)
        assert p.returncode==status,(args,p.returncode,p.stdout[:320])
        assert b"private-sentinel" not in p.stdout+p.stderr
        return json.loads(p.stdout).get("data")
    cli("vault","create","--yes")
    for name in ["first","second"]:
        folder=root/name
        folder.mkdir()
        (folder/"note.txt").write_text(name)
        cli("add",folder,"--yes")
    file.write_text(raw)
    args=["compare",file,"--model","first","--model","second","--repeat","2","--blind"]
    for kind in ("symlink","hardlink","fifo","directory"):
        candidate=root/kind
        if kind=="symlink":
            candidate.symlink_to(file)
        elif kind=="hardlink":
            os.link(file,candidate)
        elif kind=="fifo":
            os.mkfifo(candidate)
        else:
            candidate.mkdir()
        cli("compare",candidate,*args[2:],"--dry-run",status=6,timeout=5)
        if kind=="directory":
            candidate.rmdir()
        else:
            candidate.unlink()
    padded=(raw+"#").ljust(262144,"x")
    file.write_text(padded)
    assert cli(*args,"--dry-run")["task_count"]==1
    file.write_text(padded+"x")
    cli(*args,"--dry-run",status=2)
    file.write_bytes(raw.encode()+b"\xff")
    cli(*args,"--dry-run",status=2)
    file.write_text(raw)
    def stamps():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*") if p!=file}
    before=stamps()
    plan=cli(*args,"--dry-run")
    assert plan["model_count"]==2 and plan["blind"] and not plan["execution"]
    assert plan["eligible_count"]==0 and "inventory_match" not in plan
    assert plan["generations"] == 4 and plan["max_output_tokens"] == 3200
    plain = subprocess.run(["target/debug/rlq","--plain","--vault",root/"drive",*args,"--dry-run"],
        env=dict(RELIQUARY_HOME=str(root/"home"),RELIQUARY_OFFLINE="1"),
        capture_output=True,timeout=30,check=True)
    assert b"Planned responses  4" in plain.stdout and b"Maximum total output tokens  3200" in plain.stdout
    assert b"private-sentinel" not in plain.stdout+plain.stderr
    cli(*args,"--engine-version","v1.0.0","--dry-run",status=2)
    cli(*args,"--runtime-key","bad","--dry-run",status=2)
    cli(*args,"--yes",status=6)
    cli("compare",file,"--dry-run",status=2)
    for bad in [raw.replace("valid_json","shell"),raw.replace("Test","!include remote"),
                raw.replace("Test","&a label"),raw.replace("seed: 42","seed: 42, seed: 7"),
                raw.replace("Test","["+("["*50)+"1"+("]"*51)),raw*10000]:
        file.write_text(bad)
        cli(*args,"--dry-run",status=2)
    assert stamps()==before
    print("Comparison previews, no mutation, input limits and prompt privacy passed")

with tempfile.TemporaryDirectory() as folder:
    run(Path(folder).resolve())
