"""Verify the same signed v1 sample on each OS with only the standalone binary.

The CLI imported 65,537 zero bytes as sample/files/payload and exported
recovery evidence with the index. Only public records were retained.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

IDENTITY = "67d483bcd5d8f3ae394454da141a1ff2cc35392b0f84f3ad097c00f834c3db39"


def sample(root):
    data = json.loads(Path("tests/contracts/recovery-v1.json").read_bytes())
    proof = root / "proof"
    vault = root / "vault"
    model = vault / "models/sample/5fdf66750b75-original"
    for folder in [proof, vault / ".reliquary", model / "files", model / "repair"]:
        folder.mkdir(parents=True)
    (vault / ".reliquary/vault.json").write_bytes(data["vault"].encode())
    (model / "README.txt").write_bytes(data["guide"].encode())
    (model / "files/payload").write_bytes(bytes(65537))
    (model / "repair/recovery.bin").write_bytes(bytes(131072))
    for name in ["identity.json", "model.json", "model.json.sig", "README.txt", "SHA256SUMS"]:
        (proof / name).write_bytes(data[name].encode())
    for name in ["model.json", "model.json.sig", "SHA256SUMS"]:
        shutil.copyfile(proof / name, model / name)
        if name != "SHA256SUMS":
            shutil.copyfile(proof / name, model / "repair" / (name + ".copy"))
    for index in [proof / "index.bin", model / "repair/index.bin", model / "repair/index.copy.bin"]:
        index.write_bytes(bytes.fromhex(data["index"]))
    assert sha256((proof / "identity.json").read_bytes()).hexdigest() == IDENTITY
    return model, proof


def exercise(root, build):
    model, proof = sample(root)
    binary = "rlq-recover.exe" if os.name == "nt" else "rlq-recover"
    kit = root / binary
    shutil.copy(build / binary, kit)
    env = {k: os.environ[k] for k in ["SystemRoot", "WINDIR"] if k in os.environ}
    env.update(HOME=str(root), RELIQUARY_HOME=str(root / "unused"), RELIQUARY_OFFLINE="1")

    def snapshot():
        return {p: (p.stat().st_mtime_ns, p.stat().st_size) for p in root.rglob("*")}

    def run(*args, code=0):
        before = snapshot()
        result = subprocess.run([kit, "--json", *args], cwd=root, env=env,
                                capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        assert snapshot() == before, "verification changed the sample or created local state"
        assert result.returncode == code, (result.returncode, result.stdout[:500], result.stderr[:200])
        return json.loads(result.stdout)["error" if code else "data"]

    unknown = run("verify", model, code=4)["inspection"]
    assert unknown["integrity_matches"] and not unknown["identity_confirmed"] and not unknown["intact"]
    args = [model, "--evidence", proof, "--identity-sha256", IDENTITY]
    clean = run("verify", *args)
    assert clean["intact"] and clean["identity_sha256"] == IDENTITY and clean["pin"] == unknown["pin"]
    run("verify", *args[:-1], "0"*64, code=6)
    if os.name == "nt":
        blocked = run("restore", *args, "--to", root / "new", "--yes", code=2)
        assert blocked["code"] == "UNSUPPORTED"
        before = snapshot()
        for alias in ("rlq.exe", "reliquary.exe"):
            command = [(build / alias).resolve(), "--vault", root / "vault", "--json", "list"]
            result = subprocess.run([*command, "sample"], cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30, check=True)
            data = json.loads(result.stdout)["data"]
            record, = data["models"]
            assert data["metadata_only"] and not record["confirmed"]
            assert record["id"] == clean["pin"]["model"]
            assert data["unconfirmed_fingerprint"] == clean["pin"]["fingerprint"]
            assert not data["evidence"] and not data["protection"]
            quick = [*command[:-1], "check", "sample", "--quick"]
            result = subprocess.run(quick, cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30, check=True)
            q = json.loads(result.stdout)["data"]
            assert q["quick"] and q["complete"] and q["status"] == "unconfirmed"
            assert q["unchanged"] is None and q["last_full"] is None and not q["model"]["confirmed"]
            for flag in ("--yes", "--no-repair"):
                refused = subprocess.run([*quick, flag], cwd=root, env=env, capture_output=True,
                                         stdin=subprocess.DEVNULL, timeout=30)
                assert refused.returncode == 2
            check = subprocess.run([*command[:-1], "check", record["id"], "--no-repair"],
                                   cwd=root, env=env, capture_output=True,
                                   stdin=subprocess.DEVNULL, timeout=30)
            assert check.returncode == 4, check.stdout[:400]
            status = json.loads(check.stdout)["error"]
            assert status["code"] == "IDENTITY_UNCONFIRMED"
            inspection = status["inspection"]
            assert inspection["integrity_matches"] and not inspection["intact"]
            assert inspection["record_sha256"] == clean["pin"]["record"]
            refused = subprocess.run([*command, "--yes"], cwd=root, env=env, capture_output=True,
                                     stdin=subprocess.DEVNULL, timeout=30)
            assert refused.returncode == 2
        assert snapshot() == before
    payload = model / "files/payload"
    link = root / "alias"
    os.link(payload, link)
    run("verify", *args, code=6)
    link.unlink()
    assert run("verify", *args)["intact"]
    payload.write_bytes(bytes(65536) + b"x")
    for name in ["index.bin", "index.copy.bin"]:
        (model / "repair" / name).write_bytes(b"broken")
    if os.name == "nt":
        before = snapshot()
        for alias in ("rlq.exe", "reliquary.exe"):
            result = subprocess.run([(build / alias).resolve(), "--vault", root / "vault",
                                     "--json", "check", "sample", "--quick"],
                                    cwd=root, env=env, capture_output=True,
                                    stdin=subprocess.DEVNULL, timeout=30)
            assert result.returncode == 6, result.stdout[:400]
            failure = json.loads(result.stdout)["error"]
            assert failure["code"] == "CHECK_INCOMPLETE"
            assert failure["inspection"]["status"] == "changed"
            assert not failure["inspection"]["complete"]
        assert snapshot() == before
    damage = run("verify", *args, code=6)["inspection"]
    assert not damage["intact"] and damage["damaged_blocks"] == 1 and damage["deficit"] == 0
    assert damage["external_index"] and damage["index_valid"] == [False, False]
    payload.write_bytes(bytes(65537))
    for name in ["index.bin", "index.copy.bin"]:
        shutil.copyfile(proof / "index.bin", model / "repair" / name)
    assert run("verify", *args)["intact"]
    (proof / "model.json.sig").write_bytes(b"broken")
    assert "inspection" not in run("verify", *args, code=6)
    print("Standalone v1 identity, link refusal, external index and read-only checks passed")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    parser = argparse.ArgumentParser()
    parser.add_argument("--build", type=Path, default=Path("target/debug"))
    with tempfile.TemporaryDirectory(dir=os.getenv("RUNNER_TEMP")) as temp:
        exercise(Path(temp).resolve(), parser.parse_args().build)
