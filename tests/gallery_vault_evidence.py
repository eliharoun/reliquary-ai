"""Read-only gallery emergency checks using independent evidence and vault roots."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile


def environment(root, profile):
    return dict(HOME=str(root), RELIQUARY_HOME=str(root / profile), RELIQUARY_OFFLINE="1")


def cli(root, build, drive, *args):
    run = subprocess.run(
        [build / "rlq", "--vault", drive, "--json", *args, "--yes"],
        env=environment(root, "profile"), stdin=subprocess.DEVNULL,
        capture_output=True, check=True, timeout=60)
    return json.loads(run.stdout)["data"]


def fixture(root, build=Path("target/debug")):
    vault, backup, proof, sample = (root / name for name in ("vault", "backup", "proof", "sample"))
    for drive in (vault, backup):
        cli(root, build, drive, "vault", "create")
    sample.mkdir()
    (sample / "weights").write_bytes(b"".join(bytes([i + 1]) * 65536 for i in range(8)))
    mid = cli(root, build, vault, "add", sample)["model_id"]
    expected = cli(root, build, vault, "recovery", "export", mid, "--to", proof, "--with-index")["identity_sha256"]
    assert sha256((proof / "identity.json").read_bytes()).hexdigest() == expected
    cli(root, build, vault, "copy", backup, "--model", mid)
    return vault, backup, proof, mid, expected


def exercise(root, build):
    vault, backup, proof, mid, expected = fixture(root, build)
    model, = (vault / "models/sample").iterdir()
    copy, = (backup / "models/sample").iterdir()
    donor = shutil.copytree(model, root / "private-donor")
    output = root / "output"
    output.mkdir(mode=0o700)
    env = environment(root, "unused")
    request = dict(vault=str(vault), evidence=str(proof), expected=expected,
                   donors="[]", backups="[]")
    backup_list = json.dumps([str(backup)])
    donor_list = json.dumps([str(donor)])

    def snapshot():
        return {p: (p.stat().st_ino, p.stat().st_size, p.stat().st_mtime_ns)
                for p in root.rglob("*")}

    def run(messages, *, preview=False):
        before = snapshot()
        proc = subprocess.run(
            [build / "examples/gallery"], env=env, capture_output=True, check=True,
            input="".join(json.dumps(m) + "\n" for m in messages), text=True, timeout=60)
        assert before == snapshot() and not (root / "unused").exists()
        assert not proc.stderr
        replies = [json.loads(line) for line in proc.stdout.splitlines()]
        assert len(replies) == len(messages)
        assert str(root) not in json.dumps(replies[1:] if preview else replies)
        return replies

    def parity(status, **paths):
        fields = {**request, **paths}
        ops = ("vaultinspect", "vaulttrial")
        reports = run([dict(op=op, **fields) for op in ops])
        args = [build / "rlq-recover", "--json", "verify", mid, "--vault", vault,
                "--evidence", proof, "--identity-sha256", expected]
        for key, flag in (("donors", "--from"), ("backups", "--from-vault")):
            for path in json.loads(fields[key]):
                args.extend((flag, path))
        for op, reply in zip(ops, reports):
            flags = ["--test-recovery"] if op == "vaulttrial" else []
            proc = subprocess.run([*args, *flags], env=env, stdin=subprocess.DEVNULL,
                                  capture_output=True, timeout=60)
            assert proc.returncode == status, (op, proc.returncode, status)
            data = json.loads(proc.stdout)
            report = data["error"]["inspection"] if status else data["data"]
            assert reply == dict(result=report), (op, reply.get("error"))
            assert report["pin"]["model"] == mid and report["identity_sha256"] == expected
        return reports[-1]["result"]

    assert parity(0)["recovery_test"] == dict(blocks_verified=True, reconstructed_blocks=0)
    assert parity(0, backups=backup_list)["donor_coverage"]["donors"] == 1
    # Two signed identities on one drive. Only the export and its independently
    # retained digest select a model, even across requests in the same process.
    extra, records = root / "another", root / "another-proof"
    extra.mkdir()
    (extra / "weights").write_bytes(b"another sample")
    second = cli(root, build, vault, "add", extra)["model_id"]
    identity = cli(root, build, vault, "recovery", "export", second, "--to", records, "--with-index")
    alternate = dict(request, evidence=str(records), expected=identity["identity_sha256"])
    assert second != mid and alternate["expected"] != expected
    reports = run([dict(fields, op=op) for fields in (alternate, request)
                   for op in ("vaultinspect", "vaulttrial")])
    assert [reply["result"]["pin"]["model"] for reply in reports] == [second, second, mid, mid]
    assert run([dict(alternate, op="vaultinspect", expected=expected)]) == [dict(error="ALTERED")]
    assert run([dict(alternate, op="vaulttrial", backups=backup_list)]) == [dict(error="NOT_FOUND")]
    for op in ("vaultinspect", "vaulttrial"):
        valid = dict(op=op, **request)
        invalid = [{k: v for k, v in valid.items() if k != key} for key in request]
        invalid += [dict(valid, **{key: None}) for key in request]
        invalid += [dict(valid, **{key: value}) for key, value in (
            ("model", mid), ("drive", str(vault)), ("folder", str(output)),
            ("to", str(output)), ("vault", "relative"), ("evidence", "relative"),
            ("expected", "A" * 64), ("expected", "f" * 63))]
        for field in ("donors", "backups"):
            invalid += [dict(valid, **{field: value}) for value in (
                [], "", "{}", "null", "[1]", '["relative"]', json.dumps([str(vault)]),
                json.dumps([str(proof)]), json.dumps([str(backup), str(backup)]))]
        invalid += [dict(valid, backups=backup_list, donors=json.dumps([str(copy)])),
                    dict(valid, backups=backup_list, donors=json.dumps(
                        [str(root / str(i)) for i in range(32)]))]
        assert run(invalid) == [dict(error="INVALID_INPUT")] * len(invalid)
        assert run([dict(valid, expected="0" * 64)]) == [dict(error="ALTERED")]
        # A read consumes any previous restoration plan. This request itself
        # must not create an approval or grant access to a destination.
        preview = dict(op="emergency", model=str(model), folder=str(output), evidence=str(proof),
                       expected=expected, donors="[]")
        replies = run([preview, valid, dict(op="approve", hash="0" * 64)], preview=True)
        assert "plan_hash" in replies[0]["result"] and replies[1]["result"]["intact"]
        assert replies[-1] == dict(error="PLAN_USED")

    # Neither donor alone can repair the four missing blocks with two parity blocks.
    def damage(directory, blocks):
        file = directory / "files/weights"
        payload = bytearray(file.read_bytes())
        for index in blocks:
            payload[index * 65536:(index + 1) * 65536] = bytes(65536)
        file.write_bytes(payload)

    damage(model, (0, 1, 2, 3))
    damage(copy, (1, 2, 3, 4))
    damage(donor, (0, 2, 3, 4))
    for name in ("index.bin", "index.copy.bin"):
        (model / "repair" / name).write_bytes(b"invalid")
    for paths in (dict(backups=backup_list), dict(donors=donor_list)):
        report = parity(6, **paths)
        assert report["external_index"] and report["donor_coverage"]["missing_blocks"] == 1
        assert report["recovery_test"] == dict(blocks_verified=False, reconstructed_blocks=None)
    combined = parity(6, donors=donor_list, backups=backup_list)
    assert not combined["intact"] and combined["donor_coverage"]["donors"] == 2
    assert combined["recovery_test"] == dict(blocks_verified=True, reconstructed_blocks=2)
    both = [dict(request, op=op, backups=backup_list) for op in ("vaultinspect", "vaulttrial")]
    copy.rename(root / "disconnected")
    assert run(both) == [dict(error="NOT_FOUND")] * 2
    (root / "disconnected").rename(copy)
    (copy / "repair/model.json.sig.copy").write_bytes(b"invalid")
    assert run(both) == [dict(error="DAMAGED")] * 2
    (proof / "model.json.sig").write_bytes(b"invalid")
    assert run([dict(request, op="vaultinspect", vault=str(root / "absent"))]) == [dict(error="DAMAGED")]


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    parser = argparse.ArgumentParser()
    parser.add_argument("--build", type=Path, default=Path("target/debug"))
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp).resolve(), parser.parse_args().build)
    print("Offline gallery vault evidence, mixed donors and memory-only recovery passed")
