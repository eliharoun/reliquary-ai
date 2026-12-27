"""Standalone offline recovery binds approvals to the original evidence."""
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile


def exercise(root):
    vault, src, proof, dest, saved = (root/n for n in ("vault", "source", "proof", "out", "plan"))
    def run(*args, kit=True, code=0, plain=False):
        cmd = ["target/debug/rlq-recover"] if kit else ["target/debug/rlq", "--vault", vault]
        home = root/("unused" if kit else "original")
        result = subprocess.run([*cmd, "--plain" if plain else "--json", *args],
            env=dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1"),
            stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        assert result.returncode == code, (args, result.returncode, result.stdout[:500], result.stderr[-200:])
        if plain:
            return result.stdout.decode()
        return json.loads(result.stdout)["error" if code else "data"]

    src.mkdir()
    payload = b"test"*4000
    (src/"weights").write_bytes(payload)
    run("vault", "create", "--yes", kit=False)
    mid = run("add", src, "--yes", kit=False)["model_id"]
    run("recovery", "export", mid, "--to", proof, "--with-index", "--yes", kit=False)
    no_index = root/"minimal"
    run("recovery", "export", mid, "--to", no_index, "--yes", kit=False)
    model, = (vault/"models"/"source").iterdir()
    raw = (proof/"identity.json").read_bytes()
    digest = sha256(raw).hexdigest()
    pin = ["--identity-sha256", digest]
    verify = ["verify", model, "--evidence", proof]
    restore = ["restore", model, "--evidence", proof, "--to", dest]
    assert run(*verify)["intact"]
    run(*verify, "--identity-sha256", "0"*64, code=6)
    run(*verify, "--identity-sha256", digest[:-1], code=2)
    assert run(*verify, *pin)["identity_sha256"] == digest
    assert digest in run(*verify, *pin, plain=True)
    (model/"files"/"weights").write_bytes(b"X"+payload[1:])
    assert not run(*verify, *pin, code=6)["inspection"]["intact"]
    for name in ("index.bin", "index.copy.bin"):
        (model/"repair"/name).write_bytes(b"broken")
    run("restore", model, "--evidence", no_index, "--to", dest, "--yes", code=6)
    assert not dest.exists()
    run(*restore, "--identity-sha256", "0"*64, "--yes", code=6)
    plan = run(*restore, "--dry-run")
    saved.write_text(json.dumps(plan))
    apply = ["--apply-plan", saved, "--yes"]
    (proof/"identity.json").write_bytes(raw+b"\n")
    assert run(*restore, *apply, code=4)["code"] == "PLAN_CHANGED"
    (proof/"identity.json").write_bytes(raw)
    proof.rename(root/"original-proof")
    shutil.copytree(root/"original-proof", proof)
    assert run(*restore, *apply, code=4)["code"] == "PLAN_CHANGED"
    plan = run(*restore, *pin, "--dry-run")
    assert plan["vault_id"] == json.loads(raw)["pin"]["vault"]
    assert digest in run(*restore, *pin, "--dry-run", plain=True)
    saved.write_text(json.dumps(plan))
    run(*restore, *apply, code=4)
    assert not dest.exists()
    assert run(*restore, *pin, *apply)["intact"]
    assert (dest/"files"/"weights").read_bytes() == payload
    assert (model/"files"/"weights").read_bytes() == b"X"+payload[1:]
    assert not (root/"unused").exists()


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Standalone recovery digest, stale evidence and separate restoration OK")
