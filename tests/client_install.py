"""Install only in an explicitly isolated, owner-private client profile."""
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

def trial(root, cli):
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
    # Cargo may hard-link debug binaries to deps. Register only an independent
    # installation and prove an alias prevents registration even at preview.
    alias=cli.with_name("alias")
    os.link(cli,alias)
    assert run(*install,"--dry-run",code=6)["code"]=="CHECK_INCOMPLETE"
    assert files()==before
    alias.unlink()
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
    def replace_program():
        replacement=cli.with_name("new-rlq")
        shutil.copy2(cli,replacement)
        assert replacement.stat().st_ino!=cli.stat().st_ino
        replacement.replace(cli)
        before=files()
        assert run(*replay,code=4)["code"]=="PLAN_CHANGED"
        assert before==files()
    replace_program()
    stored.write_text(json.dumps(run(*install,"--dry-run")))
    def substitute(path):
        other = root/"replacement"
        data = path.read_bytes()
        other.write_bytes(data)
        other.chmod(0o600)
        other.replace(path)
        assert run(*replay,code=4)["code"]=="PLAN_CHANGED"
        assert path.read_bytes()==data
    substitute(config)
    stored.write_text(json.dumps(run(*install,"--dry-run")))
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
    claude=root/"claude"
    claude.mkdir(mode=0o700)
    env["CLAUDE_CONFIG_DIR"]=str(claude)
    settings=claude/".claude.json"
    command=["mcp","--install","claude-code"]
    assert run(*command,code=4)["code"]=="NEEDS_APPROVAL"
    prior=' { "private": "sentinel", "number": 1.23000, "mcpServers" : { "other" : {} } }\n'
    settings.write_text(prior)
    settings.chmod(0o600)
    initial=files()
    plan=run(*command,"--dry-run")
    assert initial==files() and plan["destination"]=="CLAUDE_CONFIG_DIR/.claude.json"
    assert plan["trust_change"] and plan["disclosure"] and not plan["execution"]
    assert plan["input"]["registration"]["tested_version"]=="2.1.358"
    assert "sentinel" not in json.dumps(plan) and str(root) not in json.dumps(plan)
    stored.write_text(json.dumps(plan))
    run(*replay,"mcp","--install","codex",code=4)
    run(*replay,*command,"--allow-inventory",code=4)
    replace_program()
    stored.write_text(json.dumps(run(*command,"--dry-run")))
    env["CLAUDE_CONFIG_DIR"]=str(profile)
    run(*replay,code=4)
    assert not (profile/".claude.json").exists()
    env["CLAUDE_CONFIG_DIR"]=str(claude)
    substitute(settings)
    stored.write_text(json.dumps(run(*command,"--dry-run")))
    settings.write_text(prior+" ")
    run(*replay,code=4)
    assert settings.read_text()==prior+" "
    for invalid in ['[]','{"mcpServers":null}','{"mcpServers":[]}','{"a":1,"a":2}',
                    '{"mcpServers":{"other":1,"other":2}}']:
        settings.write_text(invalid)
        run(*command,"--yes",code=2)
        assert settings.read_text()==invalid
    settings.write_text('{"mcpServers":{"RELIQUARY":{}}}')
    run(*command,"--yes",code=4)
    settings.write_text(prior)
    settings.chmod(0o644)
    run(*command,"--yes",code=6)
    settings.chmod(0o600)
    with settings.open("rb") as busy:
        fcntl.flock(busy,fcntl.LOCK_EX|fcntl.LOCK_NB)
        run(*command,"--yes",code=9)
    assert settings.read_text()==prior
    stored.write_text(json.dumps(run(*command,"--dry-run")))
    run(*replay)
    result=settings.read_text()
    assert '1.23000' in result and '"other" : {}' in result
    entry=json.loads(result)["mcpServers"]["reliquary"]
    assert entry==dict(type="stdio",command=str(cli),args=section["args"][:-1],env={})
    assert settings.stat().st_mode&0o777==0o600
    run(*replay,code=4)
    run(*command,"--yes",code=4)
    moved=root/"saved"
    settings.rename(moved)
    settings.symlink_to(moved)
    run(*command,"--yes",code=6)
    assert moved.read_text()==result
    del env["CLAUDE_CONFIG_DIR"]
    run(*command,"--yes","--allow-inventory")
    assert json.loads((root/".claude.json").read_text())["mcpServers"]["reliquary"]["args"]==section["args"]
    assert config.read_bytes()==saved
    target=root/"unrelated"
    config.rename(target)
    config.symlink_to(target)
    run(*install,"--yes",code=6)
    assert target.read_bytes()==saved
    print("Private registration, changed plan and config, replay, existing server and linked-file refusal passed")

if __name__=="__main__":
    build=Path("target/debug").resolve()
    with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryDirectory(dir=build) as install:
        program=Path(install)/"rlq"
        shutil.copy(build/"rlq",program)
        trial(Path(tmp).resolve(),program)
