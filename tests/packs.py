"""F09. Anonymous public README only. Never request a model weight."""
from pathlib import Path
import tempfile
from datetime import datetime, timedelta
import json
import subprocess
import tomllib

def exercise(root):
    pack=root/"sample.toml"
    def run(drive,*args,fail=False):
        p=subprocess.run(["target/debug/rlq","--json","--vault",root/drive,*args],
                         env={"RELIQUARY_HOME":str(root/"private")},capture_output=True,timeout=120)
        assert (p.returncode!=0)==fail,(args,p.returncode,p.stdout[:500])
        return json.loads(p.stdout)
    for vault in ["one","two","bad"]:
        run(vault,"vault","create","--yes")
    repo="openai-community/gpt2"
    rev="607a30d783dfa663caf39e06633721c8d4cfcd7e"
    now=datetime.now()
    window=f"{now-timedelta(minutes=45):%H:%M}-{now+timedelta(minutes=45):%H:%M}"
    save=["save",repo,"--revision",rev,"--include","README.md","--limit","5MB/s","--between",window]
    preview=run("one",*save,"--dry-run")["data"]
    assert preview["input"]["between"]==window and preview["input"]["limit"]=="5MB/s"
    run("one",*save,"--yes")
    run("one","pack","export",pack,"--dry-run")
    assert not pack.exists()
    run("one","pack","export",pack,"--yes")
    raw=pack.read_text()
    assert str(root) not in raw and "https:" not in raw
    model,=tomllib.loads(raw)["models"]
    file,=model["files"]
    assert model["revision"]==rev and file["path"]=="README.md"
    run("one","pack","export",pack,"--yes",fail=True)
    run("two","pack","save",pack,"--yes")
    def content(drive):
        p,=(root/drive/"models").glob("*/*/files/README.md")
        return p.read_bytes()
    assert content("one")==content("two")
    pack.write_text(raw.replace(file["sha256"],"a"*64))
    result=run("bad","pack","save",pack,"--yes",fail=True)
    assert result["error"]["code"]=="DAMAGED" and not list((root/"bad/models").glob("*/*"))
    print("F09 README round trip, unchanged destination and refusal",result["error"]["code"])

with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
