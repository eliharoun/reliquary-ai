"""Read-only portable verification and containment of new recovery exports."""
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


def export_containment(root):
    model, _ = sample(root)
    vault = root / "vault"
    source = root / "source"
    source.mkdir()
    (source / "weights").write_bytes(b"inert")
    binary = Path("target/debug/rlq").resolve()
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), RELIQUARY_OFFLINE="1")

    def run(*args, code=0):
        proc = subprocess.run([binary, "--json", "--vault", root / "active", *args],
                              cwd=root, env=env, stdin=subprocess.DEVNULL,
                              capture_output=True, timeout=30)
        assert proc.returncode == code, (args, code, proc.returncode, proc.stdout[:200])
        return json.loads(proc.stdout)["error" if code else "data"]

    run("vault", "create", "--yes")
    mid = run("add", source, "--yes")["model_id"]

    def export(parent):
        return ("recovery", "export", mid, "--with-index", "--to", parent / "new-proof")

    def snapshot(folder):
        return {p: (p.stat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for p in [folder, *folder.rglob("*")]}

    def refuse(tree, parent):
        parent.chmod(0o700)
        before = snapshot(tree)
        for flag in ("--dry-run", "--yes"):
            assert run(*export(parent), flag, code=2)["code"] == "INVALID_INPUT"
            assert snapshot(tree) == before

    # The portable sample has never been registered in the active profile.
    refuse(vault, vault / "models")
    (vault / ".reliquary/vault.json").unlink()
    refuse(vault, vault / "models")
    detached = model.rename(root / "detached")
    refuse(detached, detached / "files")
    (detached / "model.json").unlink()
    (detached / "model.json.sig").unlink()
    refuse(detached, detached / "files")

    # The reviewed parent itself is unchanged. Its ancestor becomes protected.
    clean = root / "clean"
    parent = clean / "private"
    parent.mkdir(mode=0o700, parents=True)
    saved = root / "plan"
    saved.write_text(json.dumps(run(*export(parent), "--dry-run")))
    (clean / ".reliquary").mkdir()
    before = snapshot(clean)
    assert run("--apply-plan", saved, "--yes", *export(parent), code=4)["code"] == "PLAN_CHANGED"
    assert snapshot(clean) == before
    (clean / ".reliquary").rmdir()
    assert run(*export(parent), "--yes")["identity_sha256"]


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    for alias in ("rlq", "reliquary"):
        with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as temp:
            exercise(Path(temp).resolve(), alias)
    print("Both aliases verified an independent digest without changing local trust")
    if os.name == "posix":
        with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as temp:
            export_containment(Path(temp).resolve())
        print("Recovery exports stayed outside unregistered vaults and detached seals")
