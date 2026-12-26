"""Local default preference, stale previews and interrupted writes."""
import json
from hashlib import sha256
from pathlib import Path
import subprocess
import tempfile

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    home, first, second = root/"home", root/"a", root/"b"
    config = home/"config.toml"
    catalogue = home/"drives.json"
    env = dict(RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def run(*args, vault=None, code=0, binary="rlq"):
        cmd = [Path("target/debug")/binary, "--json"]
        if vault:
            cmd.extend(["--vault", vault])
        p = subprocess.run([*cmd, *args], env=env, capture_output=True, timeout=10)
        assert p.returncode == code, (args, p.returncode, p.stdout[:240])
        assert b"comment-sentinel" not in p.stdout+p.stderr
        return json.loads(p.stdout).get("data")

    def default():
        return run("settings", "get")["default_vault"]

    set_default = ["settings", "set", "default-vault", "current"]
    clear = [*set_default[:-1], "none"]
    assert default() is None and not home.exists()
    a, b = [run("vault", "create", "--yes", vault=v)["vault_id"] for v in (first, second)]
    run("list", code=4)
    before = catalogue.read_bytes()
    preview = run(*set_default, "--dry-run", vault=first)
    assert preview["vault_id"] == a and not preview["network"]
    assert not config.exists() and before == catalogue.read_bytes()
    plan = root/"plan"
    plan.write_text(json.dumps(preview))
    run("--apply-plan", plan, "--yes", vault=second, code=4)
    run("--apply-plan", plan, "--yes", vault=first)
    assert default() == a and config.stat().st_mode & 0o777 == 0o600
    # Recreate the two durable interruption points with the actual plan receipt.
    finished = catalogue.read_bytes()
    state = json.loads(before)
    digest = lambda text: sha256(json.dumps(text).encode()).hexdigest()
    installed = config.read_text()
    state["pending_default"] = dict(operation=preview["plan_id"], receipt=preview["plan_hash"],
        scope=a, before=digest(None), after=digest(installed), previous=None, current=a, undo=False)
    catalogue.write_text(json.dumps(state))
    pending = catalogue.read_bytes()
    config.unlink()
    assert default() is None and run("log")["history"] == state["history"]
    assert not config.exists() and catalogue.read_bytes() == pending
    config.write_text(installed)
    config.chmod(0o600)
    assert default() == a and run("log")["history"] == json.loads(finished)["history"]
    assert catalogue.read_bytes() == pending
    config.write_text(installed+"# unexpected")
    run("settings","get",code=4)
    config.write_text(installed)
    state["pending_default"]["receipt"] = "0"*64
    catalogue.write_text(json.dumps(state))
    run("settings","get",code=6)
    catalogue.write_bytes(finished)
    run("--apply-plan", plan, "--yes", vault=first, code=4)
    run("list")
    run("vault", "forget", a, "--yes", code=4)
    config.write_text(f"# comment-sentinel\ndefault_vault = '{a}' # retained\n")
    plan.write_text(json.dumps(run(*set_default, "--dry-run", vault=second)))
    config.write_text(config.read_text()+"\n")
    run("--apply-plan", plan, "--yes", vault=second, code=4)
    assert default() == a
    run(*set_default, "--yes", vault=second, binary="reliquary")
    assert default() == b and "comment-sentinel" in config.read_text() and "# retained" in config.read_text()
    run("undo", "--yes", vault=second)
    assert default() == a
    run(*clear, "--yes", vault=first)
    assert default() is None
    run("list", code=4)
    run("undo", "--yes", vault=first)
    assert default() == a
    config.chmod(0o644)
    run(*clear, "--yes", vault=first, code=6)
    config.chmod(0o600)
    config.rename(home/"real")
    config.symlink_to("real")
    run(*clear, "--yes", vault=first, code=6)
    assert a in (home/"real").read_text()
    print("Default selection, private writes, undo, stale preview and link refusal passed")
