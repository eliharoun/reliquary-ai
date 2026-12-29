"""Review only isolated user profiles and their exact, look-only registrations."""
import json
import os
from pathlib import Path
import pty
import select
import shutil
import subprocess
import tempfile
import time


def terminal(command, env, phrase, expected=0, change=None):
    master, slave = pty.openpty()
    try:
        with subprocess.Popen(command, env=env, stdin=slave, stdout=slave, stderr=slave) as p:
            try:
                data = b""
                deadline = time.monotonic() + 20
                while b"Type the displayed phrase" not in data:
                    assert time.monotonic() < deadline and p.poll() is None, data
                    if select.select([master], [], [], 1)[0]:
                        data += os.read(master, 4096)
                assert b"private-sentinel" not in data and phrase.strip().encode() in data
                if change:
                    change()
                os.write(master, (phrase + "\n").encode())
                assert p.wait(timeout=15) == expected
            finally:
                if p.poll() is None:
                    p.kill()
    finally:
        os.close(master)
        os.close(slave)


def trial(root, cli):
    profile = root / "client"
    profile.mkdir(mode=0o700)
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "private"),
               CODEX_HOME=str(profile), CLAUDE_CONFIG_DIR=str(profile))
    def run(*args, fail=False, other=vault):
        p = subprocess.run([cli, "--vault", other, "--json", *args], env=env,
                           capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        assert (p.returncode != 0) == fail, (args, p.returncode, p.stderr[:120])
        assert b"private-sentinel" not in p.stdout + p.stderr
        return json.loads(p.stdout)
    drive = run("vault","create","--yes")["data"]["vault_id"]
    second = root / "second"
    run("vault","create","--yes",other=second)
    for client, filename, original in [
        ("codex","config.toml",b'# private-sentinel\nmodel="other"\n'),
        ("claude-code",".claude.json",b' {"private-sentinel":1.2300,"mcpServers": { "other":{} }}\n')
    ]:
        file = profile / filename
        file.write_bytes(original)
        file.chmod(0o600)
        run("mcp", "--install", client, "--yes")
        before = file.read_bytes()
        args = ["client", client]
        enable = [*args,"enable"]
        plan = run(*enable,"--dry-run")["data"]
        assert plan["vault_id"] == drive and plan["client"] == client
        assert plan["inventory_before"] is False and plan["inventory_after"] is True
        assert str(root) not in json.dumps(plan)
        for flags in ([], ["--yes"], ["--permanently"]):
            run(*enable,*flags,fail=True)
        run(*enable,"--dry-run",other=second,fail=True)
        run(*args,"disable","--dry-run",fail=True)
        command = [cli,"--vault",vault,*args]
        phrase = f"ENABLE {client} INVENTORY"
        terminal([*command,"enable"],env,phrase+" ",130)
        def substitute():
            replacement = root / "same-bytes"
            shutil.copy2(file,replacement)
            replacement.replace(file)
        terminal([*command,"enable"],env,phrase,4,substitute)
        assert file.read_bytes() == before
        terminal([*command,"enable"],env,phrase)
        assert b"--allow-inventory" in file.read_bytes()
        terminal([*command,"disable"],env,f"DISABLE {client} INVENTORY")
        assert file.read_bytes() == before
        for altered in (before.replace(b'"look"', b'"full"'), before.replace(bytes(cli),b"/other")):
            assert altered != before
            file.write_bytes(altered)
            run(*args,"disconnect","--dry-run",fail=True)
            assert file.read_bytes() == altered
        file.write_bytes(before)
        terminal([*command,"disconnect"],env,f"DISCONNECT {client}")
        assert file.read_bytes()==original and file.stat().st_mode & 0o777 == 0o600
        run(*args,"disconnect","--dry-run",fail=True)
        file.unlink()
        run("mcp","--install",client,"--yes","--allow-inventory")
        terminal([*command,"disconnect"],env,f"DISCONNECT {client}")
        assert file.is_file() and file.read_bytes() in (b'',b'{"mcpServers":{}}')


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="target") as tmp:
        root = Path(tmp).resolve()
        cli = root / "bin" / "rlq"
        cli.parent.mkdir(mode=0o700)
        shutil.copy2("target/debug/rlq",cli)
        trial(root,cli)
    print("CLI inventory access changes, exact removal, preservation and stale approvals passed")
