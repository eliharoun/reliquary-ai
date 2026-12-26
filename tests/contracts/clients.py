"""Disposable client registration. No credentials, real settings or prompts."""
import json
from pathlib import Path
import subprocess
import tempfile
import shutil
import tomllib

def test(root):
    cli=Path("target/debug/reliquary").resolve()
    codex=shutil.which("codex")
    assert codex
    vault=root/"sample & drive"
    home=root/"codex"
    home.mkdir(mode=0o700)
    env=dict(PATH="/usr/bin:/bin:/opt/homebrew/bin",HOME=str(root),CODEX_HOME=str(home),
             RELIQUARY_HOME=str(root/"local"),RELIQUARY_OFFLINE="1")
    def run(*args):
        return subprocess.run(args,env=env,cwd=root,capture_output=True,check=True,
                              timeout=25,text=True).stdout
    run(cli,"--vault",vault,"vault","create","--yes")
    for name in ["claude-code","codex"]:
        raw=run(cli,"--vault",vault,"mcp","--install",name,"--dry-run","--json")
        payload=json.loads(raw)["data"]
        if name=="codex":
            assert payload["trust_change"] and payload["disclosure"] and not payload["execution"]
            payload=payload["input"]["registration"]
        assert str(root) not in raw and not payload["installed"]
        assert "--allow-inventory" not in payload["arguments"]
    assert run(codex,"--version").strip()=="codex-cli "+payload["tested_version"]
    assert "-- <COMMAND>" in run(codex,"mcp","add","--help")
    args=[{"<program>":str(cli),"<vault>":str(vault)}.get(x,x) for x in payload["arguments"]]
    run(codex,*args)
    config=home/"config.toml"
    entry=tomllib.loads(config.read_text())["mcp_servers"]["reliquary"]
    assert entry["command"]==str(cli)
    assert entry["args"]==["mcp","--vault",str(vault),"--level","look"]
    run(codex,"mcp","remove","reliquary")
    assert "reliquary" not in tomllib.loads(config.read_text()).get("mcp_servers",{})
    assert "--json" in run(codex,"mcp","get","--help")
    # A second private profile starts with no settings. Only Reliquary
    # writes the entry. The installed client independently parses it.
    other=root/"product"
    other.mkdir(mode=0o700)
    env["CODEX_HOME"]=str(other)
    run(cli,"--vault",vault,"mcp","--install","codex","--yes")
    installed=tomllib.loads((other/"config.toml").read_text())["mcp_servers"]["reliquary"]
    assert installed==entry
    live=json.loads(run(codex,"mcp","get","reliquary","--json"))["transport"]
    assert live["command"]==entry["command"] and live["args"]==entry["args"]
    run(codex,"mcp","remove","reliquary")
    assert "reliquary" not in tomllib.loads((other/"config.toml").read_text()).get("mcp_servers",{})
    print("Installed Codex parsed matching isolated registrations and removed both")

with tempfile.TemporaryDirectory() as folder:
    test(Path(folder).resolve())
