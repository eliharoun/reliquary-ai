"""Exercise main CLI two-copy rescue against private, offline vaults."""
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(root):
    a, b, c, d, source = (root / n for n in ("a", "b", "c", "d", "sample"))
    env = dict(RELIQUARY_HOME=str(root/"home"), RELIQUARY_OFFLINE="1", HOME=str(root))

    def run(vault, *args, code=0, plain=False):
        r = subprocess.run(["target/debug/rlq", "--plain" if plain else "--json", "--vault", vault, *args],
                           env=env, capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
        assert r.returncode == code, (args, r.returncode, r.stdout[:350], r.stderr[:350])
        if plain:
            return (r.stderr if code else r.stdout).decode()
        return json.loads(r.stdout)["error" if code else "data"]

    for vault in [a, b, c, d]:
        run(vault, "vault", "create", "--yes")
    source.mkdir()
    block = 65536
    payload = b"".join(bytes([i+1])*block for i in range(32))
    (source/"weights").write_bytes(payload)
    mid = run(a, "add", source, "--yes")["model_id"]
    run(a, "copy", b, "--model", mid, "--yes")
    first, = (a/"models"/"sample").iterdir()
    other, = (b/"models"/"sample").iterdir()

    def damage(folder, start):
        (folder/"files"/"weights").write_bytes(payload[:start*block]+bytes(4*block)+payload[(start+4)*block:])

    def snapshot(*roots):
        return {p: (p.stat().st_size, p.stat().st_mtime_ns) for v in roots for p in v.rglob("*")}

    damage(first, 0)
    damage(other, 1)
    args = ["check", mid, "--from", b, "--restore-to", c]
    before = snapshot(root)
    for flag in ["--dry-run", "--yes"]:
        failure = run(a, *args, flag, code=6)
        assert failure["code"] == "DAMAGED" and failure["deficit"] == 1
        assert failure["deficit_windows"] == [{"window": 0, "blocks": 1}]
    message = run(a, *args, "--dry-run", code=6, plain=True)
    assert "Additional distinct blocks needed" in message and "Window 0" in message
    assert before == snapshot(root)
    damage(other, 8)
    saved = root/"saved"
    saved.write_text(json.dumps(run(a, *args, "--dry-run")))
    damage(other, 9)
    run(a, "--apply-plan", saved, "--yes", *args, code=4)
    assert not list((c/"models").iterdir())
    for name in ("index.bin", "index.copy.bin"):
        (first/"repair"/name).write_bytes(b"invalid")
    (other/"repair"/"index.bin").write_bytes(b"bad")
    before = snapshot(a, b)
    saved.write_text(json.dumps(run(a, *args, "--dry-run")))
    report = run(a, "--apply-plan", saved, "--yes", *args)
    assert report["donor_bytes"] == 2*block and report["reconstructed_blocks"] == 2
    assert report["source_bytes"] == (34 + 8*32)*block
    assert before == snapshot(a, b)
    assert run(c, "check", mid, "--no-repair")["intact"]
    recovered, = (c/"models"/"sample").iterdir()
    assert (recovered/"files"/"weights").read_bytes() == payload
    (other/"repair"/"index.copy.bin").write_bytes(b"bad")
    run(a, *args[:-1], d, "--dry-run", code=6)
    (first/"files"/"weights").write_bytes(payload)
    report = run(a, "copy", d, "--model", mid, "--yes")
    assert report["source_bytes"] == len(payload) and report["donor_bytes"] == 0
    assert run(d, "check", mid, "--no-repair")["intact"]


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Two-copy deficit, donor binding, lost source indexes and signed whole-file recovery OK")
