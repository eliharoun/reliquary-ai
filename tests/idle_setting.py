"""Offline gateway timeout settings in an isolated profile. No provider or server."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    drive = root / "vault"
    home = root / "state"
    config = home / "config.toml"
    registry = home / "drives.json"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(*args, code=0, plain=False, alias="rlq"):
        result = subprocess.run([Path("target/debug") / alias, "--plain" if plain else "--json",
                                 "--vault", drive, *args], env=env, stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=20)
        assert result.returncode == code, (args, result.returncode, code)
        assert b"private-comment" not in result.stdout + result.stderr
        if plain:
            return result.stdout
        reply = json.loads(result.stdout)
        if code == 0:
            if list(args[:3]) == change:
                assert reply["action"] == "settings.idle"
            return reply["data"]
        assert not reply["ok"]

    def check(minutes, custom):
        data = cli("settings", "get")
        assert data["idle_minutes"] == minutes and data["idle_custom"] is custom
        text = cli("settings", "get", plain=True)
        label = b"Gateway idle timeout (minutes)" if custom else b"Default gateway idle timeout (minutes)"
        assert label + b"  " + str(minutes).encode() in text

    change = ["settings", "set", "idle-minutes"]
    vault = cli("vault", "create", "--yes")["vault_id"]
    check(10, False)
    for bad in ("0", "-1", "+1", "01", "1.5", " 5", "5 ", "1441", "65536", "1h", "DEFAULT", "default"):
        cli(*change, bad, "--yes", code=2)
    cli(*change, "5", "extra", "--yes", code=2)
    assert not config.exists()
    cli("settings", "set", "port", "9123", "--yes")
    cli("settings", "set", "history", "off", "--yes")
    cli("settings", "set", "default-vault", "current", "--yes")
    previous = config.read_text() + "# private-comment\n"
    config.write_text(previous)
    before = registry.read_bytes()
    plan = cli(*change, "1", "--dry-run")
    assert plan["input"] == dict(action="gateway_idle", minutes=1)
    assert plan["vault_id"] == vault and plan["destination"] == "RELIQUARY_HOME/config.toml"
    assert not plan["network"] and not plan["execution"] and not plan["trust_change"]
    text = cli(*change, "1", "--dry-run", plain=True)
    assert b"Gateway idle timeout (minutes)  1" in text
    assert b"next scheduled client gateway session" in text and b"active requests" in text
    assert config.read_text() == previous and registry.read_bytes() == before
    file = root / "review"
    file.write_text(json.dumps(plan))
    apply = ["--apply-plan", file, "--yes"]
    config.write_text(previous + "# changed\n")
    cli(*apply, code=4)
    config.write_text(previous)
    cli(*apply, alias="reliquary")
    cli(*apply, code=4)
    check(1, True)
    cli(*change, "1", "--yes", code=2)
    installed = config.read_text()
    complete = registry.read_bytes()

    # Simulate interruption immediately before or after replacing the private config.
    def digest(text):
        return sha256(json.dumps(text).encode()).hexdigest()

    pending = json.loads(before)
    intent = dict(operation=plan["plan_id"], receipt=plan["plan_hash"], scope=vault,
                  before=digest(previous), after=digest(installed), undo=False,
                  previous=None, current=None, idle_minutes=dict(previous=None, current=1))
    pending["pending_default"] = intent
    registry.write_text(json.dumps(pending))
    staged = registry.read_bytes()
    config.write_text(previous)
    check(10, False)
    config.write_text(installed)
    check(1, True)
    assert cli("log")["history"] == json.loads(complete)["history"]
    assert registry.read_bytes() == staged
    intent["port"] = dict(previous=9123, current=9124)
    registry.write_text(json.dumps(pending))
    cli("settings", "get", code=6)
    registry.write_bytes(complete)
    assert b"Default gateway idle timeout (minutes)  10" in cli("undo", "--dry-run", plain=True)
    cli("undo", "--yes")
    assert config.read_text() == previous
    check(10, False)
    cli(*change, "1440", "--yes")
    check(1440, True)
    cli(*change, "10", "--yes")
    check(10, True)
    cli(*change, "default", "--yes")
    check(10, False)
    assert "idle_minutes" not in config.read_text()
    cli("undo", "--yes")
    check(10, True)
    settings = cli("settings", "get")
    assert settings["port"] == 9123 and settings["default_vault"] == vault and not settings["history"]
    assert "private-comment" in config.read_text()

    for bad in ("0", "1441", "-1", "true", "'10'", "1.5", "10\nidle_minutes=11"):
        text = "idle_minutes=" + bad
        config.write_text(text)
        cli("settings", "get", code=2)
        cli(*change, "30", "--yes", code=2)
        assert config.read_text() == text


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions are required")
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp).resolve())
    print("Gateway idle timeout bounds, preview, stale approval, recovery, undo and reset passed")
