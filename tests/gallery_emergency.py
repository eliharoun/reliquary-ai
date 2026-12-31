"""Standalone desktop recovery requires an independent identity and a new destination."""
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def exercise(root):
    vault, src, home, unused, proof, folder = (root / n for n in (
        "vault", "sample", "profile", "unused", "evidence", "output"))
    dest = folder / "Recovered model"

    def env(profile):
        return dict(HOME=str(root), RELIQUARY_HOME=str(profile), RELIQUARY_OFFLINE="1")

    def cli(*args, recovery=False, code=0, drive=vault):
        cmd = ["target/debug/rlq-recover"] if recovery else ["target/debug/rlq", "--vault", drive]
        result = subprocess.run([*cmd, "--json", *args], env=env(unused if recovery else home),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        assert result.returncode == code, (args, result.returncode, result.stdout[:200])
        return json.loads(result.stdout)["error" if code else "data"]

    def snapshot(*paths):
        return {p: (p.lstat().st_size, p.lstat().st_mtime_ns) for d in paths for p in d.rglob("*")}

    folder.mkdir(mode=0o700)
    src.mkdir()
    payload = b"".join(bytes([n + 1]) * 65536 for n in range(8))
    (src / "weights").write_bytes(payload)
    cli("vault", "create", "--yes")
    mid = cli("add", src, "--yes")["model_id"]
    exported = cli("recovery", "export", mid, "--to", proof, "--with-index", "--yes")
    expected = exported["identity_sha256"]
    assert sha256((proof / "identity.json").read_bytes()).hexdigest() == expected
    model, = (vault / "models/sample").iterdir()
    donor = root / "donor"
    shutil.copytree(model, donor)
    inspect = dict(op="inspectsealed", model=str(model), evidence=str(proof), expected=expected)
    coverage = dict(inspect, op="inspectdonors", donors=json.dumps([str(donor)]))
    trial = dict(inspect, op="testrecovery", donors="[]")
    restore = dict(inspect, op="emergency", folder=str(folder), donors="[]")

    # Simulate a registered mount path now occupied by an unrelated empty folder.
    # Catalogue protection applies even when a vault descriptor is absent.
    registered = root / "registered"
    cli("vault", "create", "--yes", drive=registered)
    registered.rename(root / "detached")
    registered.mkdir(mode=0o700)
    damaged = root / "unregistered"
    (damaged / ".reliquary").mkdir(parents=True)
    nested = damaged / "nested"
    nested.mkdir(mode=0o700)
    rejected = [dict(restore, folder=str(path)) for path in (home, registered, root / "REGISTERED", nested)]
    before = snapshot(root)
    result = subprocess.run(
        ["target/debug/examples/gallery"], env=env(home), text=True,
        input="".join(json.dumps(item) + "\n" for item in rejected),
        capture_output=True, check=True, timeout=30,
    )
    assert [json.loads(line) for line in result.stdout.splitlines()] == [
        {"error": "INVALID_INPUT"} for _ in rejected]
    assert snapshot(root) == before

    with subprocess.Popen(["target/debug/examples/gallery"], env=env(unused), text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            raw = worker.stdout.readline()
            if op != "emergency" or error:
                assert str(root) not in raw
            reply = json.loads(raw)
            assert reply.get("error") == error, (op, error, reply.get("error"))
            return reply if error else reply["result"]

        def approve(plan, error=None, typed=str(dest)):
            result = send("approve", hash=plan["plan_hash"], confirmation=typed, error=error)
            send("approve", hash=plan["plan_hash"], confirmation=typed, error="PLAN_USED")
            return result

        before = snapshot(root)
        report = send(**inspect)
        assert report["intact"] and report["identity_sha256"] == expected
        assert send(**trial) == dict(report, recovery_test=dict(blocks_verified=True, reconstructed_blocks=0))
        for fields in (inspect, coverage, restore, trial):
            send(**{k: v for k, v in fields.items() if k != "expected"}, error="INVALID_INPUT")
            for value in (None, "", "A" * 64, expected[1:], "g" * 64):
                send(**dict(fields, expected=value), error="INVALID_INPUT")
            send(**dict(fields, expected="0" * 64), error="DAMAGED")
            send(**dict(fields, model="relative"), error="INVALID_INPUT")
            send(**dict(fields, evidence="relative"), error="INVALID_INPUT")
            send(**dict(fields, to=str(dest)), error="INVALID_INPUT")
        for values in (None, "{}", [], "", "[1]", json.dumps([str(donor)] * 33),
                       json.dumps([str(model)]), json.dumps([str(donor)] * 2), '["relative"]'):
            send(**dict(restore, donors=values), error="INVALID_INPUT")
            send(**dict(coverage, donors=values), error="INVALID_INPUT")
            send(**dict(trial, donors=values), error="INVALID_INPUT")
        send(**dict(coverage, donors="[]"), error="INVALID_INPUT")
        send(**dict(coverage, folder=str(folder)), error="INVALID_INPUT")
        for path in (unused, proof, model, donor / "files", vault / "models"):
            send(**dict(restore, folder=str(path)), error="INVALID_INPUT")
        assert before == snapshot(root) and not unused.exists()

        # Three damaged data blocks with two parity blocks need another copy.
        weights = model / "files/weights"
        weights.write_bytes(bytes(3 * 65536) + payload[3 * 65536:])
        for name in ("index.bin", "index.copy.bin"):
            (model / "repair" / name).write_bytes(b"invalid")
        before = snapshot(root)
        report = send(**inspect)
        assert not report["intact"] and report["damaged_blocks"] == 3
        assert report["external_index"] and report["deficit"] == 1
        assert send(**trial) == dict(report, recovery_test=dict(blocks_verified=False, reconstructed_blocks=None))
        assert send(**coverage) == dict(report, donor_coverage=dict(
            donors=1, missing_blocks=0, deficit_windows=[]))
        assert before == snapshot(root) and not unused.exists()
        failure = send(**restore, error="DAMAGED")
        assert failure["deficit_windows"] == [dict(window=0, blocks=1)]
        restore["donors"] = json.dumps([str(donor)])
        held = send(**restore)
        combined = send(**dict(trial, donors=restore["donors"]))
        assert combined == dict(report, donor_coverage=dict(donors=1, missing_blocks=0, deficit_windows=[]),
                                recovery_test=dict(blocks_verified=True, reconstructed_blocks=2))
        approve(held, "PLAN_USED")
        assert before == snapshot(root) and not unused.exists()
        held = send(**restore)
        assert send(**coverage)["donor_coverage"]["missing_blocks"] == 0
        approve(held, "PLAN_USED")
        plan = send(**restore)
        assert plan["offline"] and plan["caller"] == "desktop"
        assert not any(plan[k] for k in ("network", "execution", "disclosure", "permanent", "trust_change"))
        assert plan["input"] == dict(action="restore", model=str(model), evidence=str(proof),
                                     identity_sha256=expected, to=str(dest), **{"from": [str(donor)]})
        assert plan["destination"] == str(dest) and plan["copy_bytes"] == len(payload)
        assert plan["files"] == [dict(path="files/weights", size=len(payload), sha256=sha256(payload).hexdigest())]
        send("cancel")
        approve(plan, "PLAN_USED")
        approve(send(**restore), "SOURCE_RESTRICTED", None)
        approve(send(**restore), "SOURCE_RESTRICTED", str(folder))
        held = send(**restore)
        send("approve", hash="wrong", confirmation=str(dest), error="PLAN_CHANGED")
        approve(held, "PLAN_USED")
        held = send(**restore)
        send(**inspect)
        approve(held, "PLAN_USED")
        held = send(**restore)
        send(**dict(restore, extra=True), error="INVALID_INPUT")
        approve(held, "PLAN_USED")
        assert before == snapshot(root)
        held = send(**restore)
        (folder / ".reliquary").mkdir()
        approve(held, "PLAN_CHANGED")
        (folder / ".reliquary").rmdir()
        assert not list(folder.iterdir())
        saved = root / "desktop-plan.json"
        saved.write_text(json.dumps(plan))
        args = ("restore", model, "--evidence", proof, "--identity-sha256", expected,
                "--from", donor, "--to", dest)
        other = cli(*args, "--dry-run", recovery=True)
        assert other["files"] == plan["files"] and other["caller"] == "rlq-recover"
        assert cli(*args, "--apply-plan", saved, "--yes", recovery=True, code=4)["code"] == "PLAN_CHANGED"
        held = send(**restore)
        send("approve", hash=other["plan_hash"], confirmation=str(dest), error="PLAN_CHANGED")
        approve(held, "PLAN_USED")

        for path in (proof / "identity.json", donor / "files/weights", weights):
            held = send(**restore)
            replacement = root / "replacement"
            shutil.copy2(path, replacement)
            replacement.replace(path)
            approve(held, "PLAN_CHANGED")
            assert not list(folder.iterdir())
        held = send(**restore)
        marker = folder / "model.json"
        marker.write_bytes(b"reserved")
        approve(held, "PLAN_CHANGED")
        marker.unlink()
        assert not list(folder.iterdir())
        before = snapshot(vault, donor, proof, home)
        result = approve(send(**restore))
        assert result["intact"] and result["donor_bytes"] == 65536 and result["reconstructed_blocks"] == 2
        assert (dest / "files/weights").read_bytes() == payload
        assert send(**dict(inspect, model=str(dest)))["intact"]
        assert cli("verify", dest, "--evidence", proof, "--identity-sha256", expected, recovery=True)["intact"]
        send(**restore, error="PLAN_CHANGED")
        assert before == snapshot(vault, donor, proof, home) and not unused.exists()
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    if "--native" in sys.argv:
        from gallery_host import compile_host
        output = root / "native"
        output.mkdir(mode=0o700)
        compile_host(root, os.environ)
        before = snapshot(vault, donor, proof, home)
        subprocess.run([root / "preview", root, "--emergency", expected, proof, model, output, donor],
                       env={**os.environ, **env(unused)}, timeout=90, check=True)
        assert not unused.exists() and before == snapshot(vault, donor, proof, home)
        assert (output / "Recovered model/files/weights").read_bytes() == payload


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Desktop emergency verification, donor rescue and single-use approvals passed")
