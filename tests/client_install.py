"""Install only in an explicitly isolated, owner-private client profile."""
import fcntl
import json
from pathlib import Path
import subprocess
import tempfile
import tomllib

def trial(root):
    cli=Path("target/debug/rlq").resolve()
    vault=root/"vault & spaces"
    profile=root/"codex"
    profile.mkdir(mode=0o700)
    config=profile/"config.toml"
    env=dict(HOME=str(root),RELIQUARY_HOME=str(root/"local"),CODEX_HOME=str(profile),RELIQUARY_OFFLINE="1")
    def run(*args,code=0):
        p=subprocess.run([cli,"--json","--vault",vault,*args],env=env,cwd=root,timeout=50,capture_output=True)
        assert p.returncode==code,(p.returncode,p.stdout[:400],p.stderr[:200])
        result=json.loads(p.stdout)
        return result["data" if code==0 else "error"]
    run("vault","create","--yes")
    install=["mcp","--install","codex","--allow-inventory"]
    previous='# preserved sentinel\nmodel = "unrelated"\n'
    config.write_text(previous)
    config.chmod(0o600)
    def files():
        return {p:p.stat().st_mtime_ns for p in root.rglob("*")}
    before=files()
    assert run(*install,code=4)["code"]=="NEEDS_APPROVAL"
    plan=run(*install,"--dry-run")
    assert before==files()
    assert "sentinel" not in json.dumps(plan) and str(root) not in json.dumps(plan)
    assert plan["trust_change"] and plan["disclosure"] and not plan["execution"]
    assert plan["input"]["registration"]["arguments"][-1]=="--allow-inventory"
    stored=root/"review"
    stored.write_text(json.dumps(plan))
    replay=["--apply-plan",stored,"--yes"]
    run(*replay,"mcp","--install","codex",code=4)
    config.write_text(previous+"# new\n")
    run(*replay,code=4)
    assert config.read_text()==previous+"# new\n"
    with config.open("rb") as busy:
        fcntl.flock(busy,fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(*install,"--yes",code=9)
        assert config.read_text()==previous+"# new\n"
    config.chmod(0o644)
    run(*install,"--yes",code=6)
    config.chmod(0o600)
    reviewed=run(*install,"--dry-run")
    stored.write_text(json.dumps(reviewed))
    run(*replay)
    assert config.read_text().startswith(previous+"# new\n")
    section=tomllib.loads(config.read_text())["mcp_servers"]["reliquary"]
    assert section==dict(command=str(cli),args=["mcp","--vault",str(vault),"--level","look","--allow-inventory"])
    assert config.stat().st_mode&0o777==0o600
    saved=config.read_bytes()
    run(*replay,code=4)
    run(*install,"--yes",code=4)
    run("mcp","--install","claude-code","--yes",code=2)
    assert config.read_bytes()==saved
    target=root/"unrelated"
    config.rename(target)
    config.symlink_to(target)
    run(*install,"--yes",code=6)
    assert target.read_bytes()==saved
    print("Private registration, changed plan and config, replay, existing server and linked-file refusal passed")

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp).resolve())
