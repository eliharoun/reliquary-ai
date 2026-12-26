"""Opt-in local history settings and run previews on a disposable vault."""
from pathlib import Path
import hashlib
import json
import subprocess
import tempfile


def exercise(root, alias):
    vault = root / "vault"
    state = root / "state"
    config = state / "config.toml"
    registry = state / "drives.json"
    env = dict(RELIQUARY_HOME=str(state), RELIQUARY_OFFLINE="1", HOME=str(root))
    def call(*args, code=0, plain=False):
        p = subprocess.run([Path("target/debug") / alias, "--plain" if plain else "--json",
                            "--vault", vault, *args], env=env, capture_output=True, timeout=20)
        assert p.returncode == code, (args, p.returncode, p.stdout[:350], p.stderr[:100])
        assert b"private-comment" not in p.stdout + p.stderr
        return p.stdout if plain else json.loads(p.stdout).get("data")

    def setting():
        return call("settings", "get")["history"]

    def preview(*args):
        data = call("run", "sample", "--dry-run", *args)
        assert not data["execution"]
        return data["history"]

    change = ["settings", "set", "history"]
    vid = call("vault", "create", "--yes")["vault_id"]
    folder = root / "sample"
    folder.mkdir()
    (folder / "file").write_bytes(b"inert")
    call("add", folder, "--yes")
    assert setting() is False and not preview()
    assert not config.exists()
    call(*change, "auto", "--yes", code=2)
    call("settings", "set", "port", "9100", "--yes")
    call("settings", "set", "default-vault", "current", "--yes")
    previous = config.read_text() + "# private-comment\n"
    config.write_text(previous)
    before = registry.read_bytes()
    plan = call(*change, "on", "--dry-run")
    assert plan["trust_change"] and not plan["network"] and not plan["execution"]
    assert plan["destination"] == "RELIQUARY_HOME/config.toml"
    assert b"local chat history" in call(*change, "on", "--dry-run", plain=True)
    assert before == registry.read_bytes() and config.read_text() == previous
    path = root / "plan"
    path.write_text(json.dumps(plan))
    apply = ["--apply-plan", path, "--yes"]
    config.write_text(previous + "# drift\n")
    call(*apply, code=4)
    config.write_text(previous)
    call(*apply)
    call(*apply, code=4)
    after = config.read_text()
    complete = registry.read_bytes()
    assert setting() and preview() and not preview("--no-history")
    assert setting() and config.read_text() == after and registry.read_bytes() == complete
    def digest(s):
        return hashlib.sha256(json.dumps(s).encode()).hexdigest()
    pending = json.loads(before)
    intent = dict(operation=plan["plan_id"], receipt=plan["plan_hash"], scope=vid,
                  before=digest(previous), after=digest(after), undo=False,
                  previous=None, current=None, chat_history=dict(previous=None, current=True))
    pending["pending_default"] = intent
    registry.write_text(json.dumps(pending))
    staged = registry.read_bytes()
    config.write_text(previous)
    assert not setting()
    config.write_text(after)
    assert setting() and call("log")["history"] == json.loads(complete)["history"]
    assert registry.read_bytes() == staged
    intent["port"] = dict(previous=9100, current=9101)
    registry.write_text(json.dumps(pending))
    call("settings", "get", code=6)
    registry.write_bytes(complete)
    call("undo", "--yes")
    assert not setting() and config.read_text() == previous
    call(*change, "on", "--yes")
    call("settings", "set", "port", "9101", "--yes")
    call("settings", "set", "default-vault", "none", "--yes")
    assert setting() and preview()
    call(*change, "off", "--yes")
    assert not setting() and not preview() and call("undo", "--dry-run")["trust_change"]
    call("undo", "--yes")
    assert setting() and call("settings", "get")["port"] == 9101
    call(*change, "default", "--yes")
    assert not setting() and "history" not in config.read_text()
    for invalid in ["history=1", "history='on'", "history=true\nhistory=false"]:
        config.write_text(invalid)
        call("settings", "get", code=2)
        call(*change, "on", "--yes", code=2)
        assert config.read_text() == invalid


for binary in ("rlq", "reliquary"):
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), binary)
print("History opt-in, override, recovery, undo, settings coexistence and invalid input passed")
