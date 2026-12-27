"""Opt-in macOS registration test. No credentials or persistent profiles."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

binary = str(Path(sys.argv[1]).resolve(strict=True))
cli = Path("target/debug/reliquary").resolve(strict=True)
requirement = 'anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.OU] = "Q6L2SF6YDW"'
subprocess.run(["/usr/bin/codesign","--verify","--strict","-R="+requirement,binary],check=True)
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp).resolve()
    profile=root/"profile"
    profile.mkdir(mode=0o700)
    (root/"security").symlink_to("/usr/bin/false")
    env=dict(PATH=str(root),HOME=str(root),USER="fixture",SHELL="/bin/sh",LANG="en_US.UTF-8",TMPDIR=str(root),CLAUDE_CONFIG_DIR=str(profile),CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",DISABLE_AUTOUPDATER="1",DISABLE_TELEMETRY="1",DISABLE_ERROR_REPORTING="1")
    policy="""(version 1)
(allow default)
(deny network-outbound network-inbound network-bind)
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc") (global-name "com.apple.secd") (global-name "com.apple.security.agent"))
(deny file-write* (subpath "/"))
(deny file-read-data (subpath "/Users") (subpath "/private/var/root") (subpath "/Volumes"))
(deny process-exec)
(allow process-exec (literal (param "BIN")) (literal (param "CLI")) (literal "/usr/bin/false"))
(allow process-fork sysctl-read file-read-metadata)
(allow file-read* file-map-executable (literal (param "BIN")) (literal (param "CLI")) (subpath "/System") (subpath "/usr") (subpath "/Library/Apple") (subpath "/dev") (subpath "/private/etc") (subpath (param "ROOT")))
(allow file-write* (subpath (param "ROOT")) (subpath "/dev"))
"""
    vault=root/"sample & spaces"
    env.update(RELIQUARY_OFFLINE="1",RELIQUARY_HOME=str(root/"local"))
    def client(*args,extra=None,port=None,fixture_port=None):
        active=policy
        if port is not None:
            active+=f'(allow network-outbound (remote ip "localhost:{int(port)}"))'
        if fixture_port is not None:
            assert mode==["--fixture-save"] and cli.name=="fixture-rlq"
            active+=f'(allow network-outbound (remote ip "localhost:{int(fixture_port)}"))'

        p=subprocess.run(["/usr/bin/sandbox-exec","-D","BIN="+binary,"-D","CLI="+str(cli),"-D","ROOT="+str(root),"-p",active,binary,*args],cwd=root,env={**env,**(extra or {})},stdin=subprocess.DEVNULL,capture_output=True,timeout=20,text=True)
        assert p.returncode==0,p.returncode
        return p.stdout
    def product(*args):
        return json.loads(subprocess.run([cli,"--vault",vault,"--json",*args],cwd=root,env=env,capture_output=True,check=True,timeout=45).stdout)["data"]
    version=client("--version").strip()
    mode=sys.argv[2:]
    if not __debug__ or mode not in ([],["--legacy"],["--route"],["--jobs"],["--fixture-save"],["--legacy","--route"]):
        raise ValueError("Expected registration, --legacy, --route, --jobs or --fixture-save with assertions enabled")
    expected = "2.1.153" if "--legacy" in mode else "2.1.358"
    assert version==expected+" (Claude Code)",version
    help_text=client("mcp","add","--help")
    assert "--scope" in help_text and "--transport" in help_text
    product("vault","create","--yes")
    if mode==["--fixture-save"]:
        from claude_jobs import exercise
        import agent_save
        cli=agent_save.BIN.resolve(strict=True)
        with agent_save.fixture() as (tls,server):
            exercise(root,vault,cli,env,product,client,(server,(tls/"ca.pem").read_text()))
        sys.exit(0)
    if mode==["--jobs"]:
        from claude_jobs import exercise
        exercise(root,vault,cli,env,product,client)
        sys.exit(0)
    if "--route" in mode:
        from claude_route import exercise
        exercise(root,product,client)
        sys.exit(0)
    for explicit in (True,False):
        if not explicit:
            del env["CLAUDE_CONFIG_DIR"]
        settings=(profile if explicit else root)/".claude.json"
        install=["mcp","--install","claude-code"]
        if explicit:
            install.append("--allow-inventory")
        preview=product(*install,"--dry-run")
        assert not settings.exists() and not preview["execution"] and preview["trust_change"]
        registration=preview["input"]["registration"]
        assert registration["tested_version"]=="2.1.358"
        args=[{"<program>":str(cli),"<vault>":str(vault)}.get(x,x) for x in registration["arguments"]]
        client(*args)
        entry=json.loads(settings.read_bytes())["mcpServers"]["reliquary"]
        assert entry["command"]==str(cli) and entry["args"]==["mcp","--vault",str(vault),"--level","look"]+(["--allow-inventory"] if explicit else [])
        client("mcp","remove","reliquary","-s","user")
        assert "reliquary" not in json.loads(settings.read_bytes()).get("mcpServers",{})
        product(*install,"--yes")
        assert json.loads(settings.read_bytes())["mcpServers"]["reliquary"]==entry
        live=client("mcp","get","reliquary")
        assert "Connected" in live and str(cli) in live and str(vault) in live,live.replace(str(root),"TEMP").replace(str(cli),"CLI")
        client("mcp","remove","reliquary","-s","user")
        assert "reliquary" not in json.loads(settings.read_bytes()).get("mcpServers",{})
    print(f"Claude Code {expected} added, parsed, connected to and removed both isolated registrations")
