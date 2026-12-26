"""Signed Codex, isolated macOS profile, synthetic Responses backend."""
import json
from pathlib import Path
import subprocess
import tempfile
from claude_route import gateway, shard

binary = str(Path("/opt/homebrew/bin/codex").resolve(strict=True))
signature = 'anchor apple generic and identifier "codex" and certificate leaf[subject.OU] = "2DC432GLL2"'
subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "-R="+signature, binary], check=True)
cli = Path("target/debug/reliquary").resolve(strict=True)
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    work = root/"work"
    work.mkdir()
    home = root/"cx"
    home.mkdir(mode=0o700)
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), CODEX_HOME=str(home), TMPDIR=str(root),
               RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")
    src = root/"sample"
    src.mkdir()
    for i in range(2):
        (src/f"model-0000{i+1}-of-00002.gguf").write_bytes(shard(i))

    def product(*args):
        p = subprocess.run([cli, "--vault", root/"drive", "--json", *args], cwd=root,
                           env=env, capture_output=True, check=True, timeout=30)
        return json.loads(p.stdout)["data"]

    product("vault", "create", "--yes")
    product("add", src, "--yes")
    with gateway(root, "codex") as (number, token):
        route = product("serve", "sample", "--for", "codex", "--port", number, "--dry-run")["routing"]
        policy = f"""(version 1)
(allow default)
(deny network-outbound network-inbound network-bind)
(allow network-outbound (remote ip "localhost:{int(number)}"))
(deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath "/private/var/root"))
(deny file-write* (subpath "/"))
(allow file-write* (subpath (param "ROOT")) (subpath "/dev"))
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.secd"))
(deny process-exec)
(allow process-exec (literal (param "BIN")))
"""
        def client(*args):
            p = subprocess.run(["/usr/bin/sandbox-exec", "-D", "BIN="+binary, "-D", "ROOT="+str(root),
                                "-p", policy, binary, *args], cwd=work, env=env, stdin=subprocess.DEVNULL,
                               capture_output=True, text=True, timeout=18)
            assert p.returncode == 0, p.returncode
            return p.stdout.strip()

        assert client("--version") == "codex-cli 0.138.0"
        env[route["credential_variable"]] = token
        assert client("exec", "--skip-git-repo-check", "--ephemeral", "--ignore-user-config",
                      "--sandbox", "read-only", *route["arguments"],
                      "Return the fixture marker.") == "synthetic-route-ok"
    print("Signed Codex received synthetic streamed text through the local gateway")
