"""Private settings, no real provider, server launch or socket."""
from pathlib import Path
import json
import subprocess
import tempfile
from hashlib import sha256
from fit import shard

with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp).resolve()
    home=root/"home"
    drive=root/"vault"
    config=home/"config.toml"
    catalogue=home/"drives.json"
    env=dict(RELIQUARY_HOME=str(home),RELIQUARY_OFFLINE="1")
    def cli(*args,code=0,binary="rlq"):
        p=subprocess.run([Path("target/debug")/binary,"--json","--vault",drive,*args],
                         env=env,capture_output=True,timeout=20)
        assert p.returncode==code,(p.returncode,p.stdout[:400],p.stderr[:160])
        assert b"private-comment" not in p.stdout+p.stderr
        return json.loads(p.stdout).get("data")
    def get():
        return cli("settings","get")["port"]
    def route(*args):
        return cli("serve","sample","--for","claude-code","--dry-run",*args)["routing"]["child_environment"]["ANTHROPIC_BASE_URL"]
    vault=cli("vault","create","--yes")["vault_id"]
    source=root/"sample"
    source.mkdir()
    for i in (0,1):
        (source/f"model-0000{i+1}-of-00002.gguf").write_bytes(shard(i))
    cli("add",source,"--yes")
    change=["settings","set","port"]
    assert get()==8642 and route()=="http://127.0.0.1:8642"
    for bad in ("-1","0","65536","1.1","localhost:8000","0080","+80"):
        cli(*change,bad,"--yes",code=2)
    assert not config.exists()
    cli("settings","set","default-vault","current","--yes")
    previous=config.read_text()+"# private-comment\n"
    config.write_text(previous)
    before=catalogue.read_bytes()
    plan=cli(*change,"9123","--dry-run")
    assert not plan["execution"] and not plan["network"] and plan["destination"].endswith("config.toml")
    assert config.read_text()==previous and catalogue.read_bytes()==before
    file=root/"preview"
    file.write_text(json.dumps(plan))
    replay=["--apply-plan",file,"--yes"]
    config.write_text(previous+"# changed\n")
    cli(*replay,code=4)
    config.write_text(previous)
    cli(*replay,binary="reliquary")
    cli(*replay,code=4)
    assert config.read_text().startswith(previous)
    assert get()==9123 and route()=="http://127.0.0.1:9123"
    assert route("--port","8654")=="http://127.0.0.1:8654"
    assert cli("settings","get")["default_vault"]==vault
    installed=config.read_text()
    complete=catalogue.read_bytes()
    pending=json.loads(before)
    digest=lambda value:sha256(json.dumps(value).encode()).hexdigest()
    pending["pending_default"]=dict(operation=plan["plan_id"],receipt=plan["plan_hash"],scope=vault,
        before=digest(previous),after=digest(installed),undo=False,previous=None,current=None,
        port={"previous":None,"current":9123})
    catalogue.write_text(json.dumps(pending))
    staged=catalogue.read_bytes()
    config.write_text(previous)
    assert get()==8642
    config.write_text(installed)
    assert get()==9123 and cli("log")["history"]==json.loads(complete)["history"]
    assert staged==catalogue.read_bytes()
    config.write_text(installed+"# changed\n")
    cli("settings","get",code=4)
    catalogue.write_bytes(complete)
    config.write_text(installed.replace("9123","9124"))
    cli("undo","--yes",code=4)
    config.write_text(installed)
    cli("undo","--yes")
    assert get()==8642 and config.read_text()==previous
    cli(*change,"65535","--yes")
    cli("settings","set","default-vault","none","--yes")
    assert get()==65535 and "private-comment" in config.read_text()
    cli(*change,"default","--yes")
    assert get()==8642
    for bad in ("port=0","port=65536","port='1234'","port=12\nport=13","bind='::'"):
        config.write_text(bad)
        cli("settings","get",code=2)
        cli(*change,"9234","--yes",code=2)
        assert config.read_text()==bad
    print("Gateway port precedence, replay, undo, interrupted config and malformed input passed")
