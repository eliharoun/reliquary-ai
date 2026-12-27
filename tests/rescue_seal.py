"""Missing seal replicas can be restored only from the pinned signed bytes."""
from pathlib import Path
import json
import subprocess
import tempfile


def exercise(root):
    a, b, c, source = (root / n for n in ("a", "b", "c", "sample"))
    env = dict(RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1", HOME=str(root))

    def run(vault, *args, code=0):
        r = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, *args],
                           env=env, capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
        assert r.returncode == code, (args, r.returncode, r.stdout[:350], r.stderr[:350])
        return json.loads(r.stdout)["error" if code else "data"]

    def observation(folder):
        return {p: (p.stat().st_size, p.stat().st_mtime_ns) for p in folder.rglob("*")}

    for vault in [a, b, c]:
        run(vault, "vault", "create", "--yes")
    source.mkdir()
    (source/"weights").write_bytes(b"test"*65536)
    mid = run(a, "add", source, "--yes")["model_id"]
    run(a, "copy", b, "--model", mid, "--yes")
    first, = (a/"models/sample").iterdir()
    record = first/"model.json"
    signature = first/"model.json.sig"
    saved_record, saved_sig = record.read_bytes(), signature.read_bytes()
    args = ["check", mid, "--from", b, "--restore-to", c]
    for member in [record, signature, first/"repair/model.json.copy", first/"SHA256SUMS"]:
        mode = member.stat().st_mode & 0o777
        try:
            member.chmod(0)
            before = observation(root)
            error = run(a, *args, "--yes", code=6)
            assert error["code"] == "CHECK_INCOMPLETE" and "Access was denied" in error["message"]
            assert observation(root) == before
        finally:
            member.chmod(mode)
    signature.write_bytes(b"invalid")
    before = observation(root)
    assert run(a, *args, "--yes", code=6)["code"] == "ALTERED"
    assert observation(root) == before
    signature.write_bytes(saved_sig)
    duplicate = first/"repair/model.json.copy"
    duplicate.write_bytes(b"invalid")
    before = observation(root)
    assert run(a, *args, "--yes", code=6)["code"] == "ALTERED"
    assert observation(root) == before
    duplicate.write_bytes(saved_record)
    sums = first/"SHA256SUMS"
    expected_sums = sums.read_bytes()
    sums.write_bytes(b"modified")
    before = observation(root)
    assert run(a, *args, "--yes", code=6)["code"] == "DAMAGED"
    assert observation(root) == before
    sums.unlink()
    record.unlink()
    (first/"repair/model.json.sig.copy").unlink()
    (first/"files/weights").write_bytes(bytes(4*65536))
    signature.unlink()
    before = observation(root)
    assert run(a, *args, "--yes", code=6)["code"] == "DAMAGED"
    assert observation(root) == before
    signature.write_bytes(saved_sig)
    before = observation(root)
    saved_plan = run(a, *args, "--dry-run")
    assert observation(root) == before
    saved = root/"review"
    saved.write_text(json.dumps(saved_plan))
    record.write_bytes(saved_record)
    run(a, "--apply-plan", saved, "--yes", *args, code=4)
    assert not list((c/"models").iterdir())
    record.unlink()
    before = observation(a), observation(b)
    run(a, *args, "--yes")
    assert before == (observation(a), observation(b))
    recovered, = (c/"models/sample").iterdir()
    assert (recovered/"SHA256SUMS").read_bytes() == expected_sums
    for base in [recovered, recovered/"repair"]:
        suffix = "" if base == recovered else ".copy"
        assert (base/("model.json"+suffix)).read_bytes() == saved_record
        assert (base/("model.json.sig"+suffix)).read_bytes() == saved_sig
    assert run(c, "check", mid, "--no-repair")["intact"]


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Missing signed replicas, conflicting signature, stale plan and read-only donors passed")
