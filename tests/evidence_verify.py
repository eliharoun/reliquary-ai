"""Read-only verification of a portable export without a vault or profile."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from portable_verify import IDENTITY, sample


def exercise(root, alias):
    _, proof = sample(root)
    env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR") if k in os.environ}
    env.update(HOME=str(root), RELIQUARY_HOME=str(root/"unused"), RELIQUARY_OFFLINE="1")
    binary = (Path("target/debug") / (alias + (".exe" if os.name == "nt" else ""))).resolve()

    def snapshot():
        return {p: (p.stat().st_mtime_ns, p.stat().st_size) for p in root.rglob("*")}

    def run(*flags, code=0, plain=False):
        before = snapshot()
        proc = subprocess.run([binary, "--plain" if plain else "--json",
                               "recovery", "verify", proof, *flags], cwd=root, env=env,
                              capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        assert before == snapshot() and not (root/"unused").exists()
        assert proc.returncode == code, (alias, flags, proc.returncode, proc.stdout[:400])
        if plain:
            return proc.stdout
        reply = json.loads(proc.stdout)
        assert reply["action"] == "recovery.verify"
        return reply["error" if code else "data"]

    args = ["--identity-sha256", IDENTITY]
    observed = run()
    assert observed["identity_sha256"] == IDENTITY and not observed["identity_confirmed"]
    assert "reference_matches" not in observed
    assert run(*args) == dict(observed, reference_matches=True)
    assert b"matches the supplied" in run(*args, plain=True)
    for bad in (IDENTITY.upper(), IDENTITY[:-1], "g" * 64):
        run(args[0], bad, code=2)
    for flag in ("--yes", "--dry-run", "--permanently"):
        run(*args, flag, code=2)
    assert run(args[0], "0"*64, code=6)["code"] == "ALTERED"
    identity = proof/"identity.json"
    original = identity.read_bytes()
    identity.write_bytes(original + b" ")
    assert run(*args, code=6)["code"] == "ALTERED"
    identity.write_bytes(original)
    (proof/"model.json.sig").write_bytes(b"invalid")
    assert run(*args, code=6)["code"] == "DAMAGED"


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    for alias in ("rlq", "reliquary"):
        with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as temp:
            exercise(Path(temp).resolve(), alias)
    print("Both aliases verified an independent digest without changing local trust")
