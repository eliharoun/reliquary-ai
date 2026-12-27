"""F13. Fault precedence and age in private history on disposable storage."""
import json
from pathlib import Path
import subprocess
import tempfile
import time


def trial(root):
    vault, home, src = (root/name for name in ("vault", "home", "sample"))
    env = dict(RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1", HOME=str(root))

    def call(*args, human=False, code=0):
        command = ["target/debug/rlq", "--plain" if human else "--json", "--vault", vault, *args]
        result = subprocess.run(command, env=env, capture_output=True, timeout=30)
        assert result.returncode == code, (args, result.returncode, result.stdout[:300])
        if code and not human:
            error = json.loads(result.stdout)["error"]
            assert error["code"] == "CHECK_INCOMPLETE"
            return error["inspection"]
        return (result.stderr if code else result.stdout).decode() if human else json.loads(result.stdout)["data"]

    src.mkdir()
    (src/"weights").write_bytes(bytes(65536))
    call("vault", "create", "--yes")
    model = call("add", src, "--yes")["model_id"]
    passed, = home.glob("*.pass")
    fault = passed.with_suffix(".fault")
    payload, = vault.glob("models/sample/*/files/weights")

    def inspect(expected, offline=False):
        before = {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
        row, = call("vault", "list")["checks"]
        assert row["status"] == expected, row
        report = call("list", model)
        assert report["offline"] == offline
        if offline:
            assert report["checks"] == [row]
        else:
            entry, = report["protection"][0]["current_models"]
            assert entry["status"] == expected
            quick = call("check", model, "--quick", code=6 if expected=="unresolved_fault" else 0)
            assert quick["status"] == expected
            if expected == "unresolved_fault":
                assert quick["unchanged"] is None
                assert "unresolved" in call("check", model, "--quick", human=True, code=6)
        assert before == {p:p.lstat().st_mtime_ns for p in root.rglob("*")}

    inspect("recent")
    payload.write_bytes(b"x"+bytes(65535))
    call("check", model, "--yes")
    inspect("recent")
    record = json.loads(passed.read_bytes())
    damage = json.loads(fault.read_bytes())
    assert record["fault_sha256"] and damage["operation"]
    # Another fault in the same second, with the exact same damage counts.
    changed = dict(damage, time=record["time"], operation=model)
    fault.write_text(json.dumps(changed))
    inspect("unresolved_fault")
    vault.rename(root/"away")
    inspect("unresolved_fault", offline=True)
    assert "unresolved" in call("list", model, human=True)
    (root/"away").rename(vault)
    call("check", model, "--yes")
    inspect("recent")
    fault.unlink()
    inspect("unresolved_fault")
    # Older passes had no digest. Ties are ambiguous and fail closed.
    record.pop("fault_sha256")
    passed.write_text(json.dumps(record))
    fault.write_text(json.dumps(changed))
    inspect("unresolved_fault")
    fault.unlink()
    record["time"] = int(time.time()) - 181*86400
    passed.write_text(json.dumps(record))
    inspect("stale")
    assert "180 days" in call("check", model, "--quick", human=True)
    assert "180 days" in call("vault", "list", human=True)
    record["time"] = int(time.time()) + 3600
    passed.write_text(json.dumps(record))
    inspect("unconfirmed")
    passed.unlink()
    inspect("never_checked")
    fault.write_text(json.dumps(changed))
    inspect("unresolved_fault")
    record.pop("snapshot")
    passed.write_text(json.dumps(record))
    for args in [("vault", "list"), ("check", model, "--quick"), ("list", model)]:
        result = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, *args],
                                env=env, capture_output=True, timeout=30)
        assert result.returncode == 6 and not json.loads(result.stdout)["ok"]
    print("History, repair, fault precedence, offline, stale, future and absent passes OK")


with tempfile.TemporaryDirectory() as temp:
    trial(Path(temp).resolve())
