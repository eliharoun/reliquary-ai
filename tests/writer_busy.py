"""Disposable Unix writer contention. Never signal or take over by PID."""
import fcntl
import json
from pathlib import Path
import re
import subprocess
import tempfile

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    vault = root/"vault"
    source = root/"sample"
    source.mkdir()
    (source/"weights.gguf").write_bytes(b"inert")
    env = dict(RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1")

    def run(*args, status=0, binary="rlq", plain=False):
        cmd = [Path("target/debug")/binary, "--vault", vault]
        if not plain:
            cmd.append("--json")
        result = subprocess.run([*cmd, *args], env=env, capture_output=True, timeout=30)
        assert result.returncode == status, result
        return (result.stdout + result.stderr).decode() if plain else json.loads(result.stdout)

    run("vault", "create", "--yes")
    lock = vault/".reliquary"/"lock"
    record = dict(pid=987654321, host="018f3111-2222-7333-8444-555555555555",
                  instance="018f3222-2222-7333-8444-555555555555",
                  started_at="2026-12-25T05:06:07Z")
    add = ("add", source, "--yes")
    with lock.open("w+b") as f:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        def put(raw):
            f.seek(0)
            f.truncate()
            f.write(raw)
            f.flush()

        put(json.dumps(record).encode())
        err = run(*add, status=9)["error"]
        assert err["code"] == "VAULT_BUSY" and err["started_at"] == record["started_at"], err
        assert re.fullmatch("[0-9a-f]{16}", err["owner"])
        text = run(*add, status=9, binary="reliquary", plain=True)
        assert err["owner"] in text and err["started_at"] in text
        for key in ("pid", "host", "instance"):
            assert str(record[key]) not in text + json.dumps(err)
        for raw in [b"", b"x"*4097, b'{"pid":1,' + json.dumps(record).encode()[1:],
                    json.dumps(dict(record, started_at="PRIVATE")).encode(),
                    json.dumps(dict(record, instance="PRIVATE")).encode()]:
            put(raw)
            err = run(*add, status=9)["error"]
            assert err["code"] == "VAULT_BUSY" and "owner" not in err and "started_at" not in err
            assert "PRIVATE" not in json.dumps(err) and lock.read_bytes() == raw
    run(*add)
    print("Anonymised writer, bounded fallback, no takeover and release passed")
