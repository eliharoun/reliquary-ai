"""Exercise signed conversion data storage on a disposable vault. No code runs from the kit."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from profile_change import change_host

FIX = Path("crates/rlq-engine/src/archive/stored")
TARGET = "aarch64-apple-darwin"
VERSION = "v1.2.3"


def exercise(root):
    vault, source, kit = (root / name for name in ("vault", "source", "kit"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1")
    signer = "ed25519:TVzWV7o89ZDjmDAT72E7rDL4crDPFIeEYJ1PZNwFIQk="

    def signed(folder, name, raw, signature):
        (folder/name).write_bytes(raw)
        (folder/(name+".sig")).write_bytes((FIX/"conversion"/signature).read_bytes())

    def run(*args, ok=True, binary="rlq"):
        r = subprocess.run(["target/debug/"+binary, "--vault", vault, "--json", *args],
                           env=env, capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
        assert (r.returncode == 0) == ok, (r.returncode, r.stdout[:350], r.stderr[:150])
        assert signer.encode() not in r.stdout+r.stderr and os.fsencode(root) not in r.stdout
        result = json.loads(r.stdout)
        assert result["ok"] == ok
        return result["data" if ok else "error"]

    target = source/"macos-arm64-metal"
    target.mkdir(parents=True)
    signed(source, "source.json", (FIX/"source/source.json").read_bytes(), "source.sig")
    (source/"source.tar.gz").write_bytes((FIX/"source/source.tar.gz").read_bytes())
    engine = (FIX/"stage/tar.json").read_bytes()
    signed(target, "engine.json", engine, "engine.sig")
    (target/json.loads(engine)["asset"]).write_bytes((FIX/"stage/tar.bin").read_bytes())
    payload = kit/"payload"
    payload.mkdir(parents=True)
    signed(kit, "conversion.json", (FIX/"conversion/conversion.json").read_bytes(), "conversion.sig")
    members = {"python.tar.gz": b"runtime", "python.LICENSE": b"licence",
               "test_pkg-1.0.0-py3-none-any.whl": b"wheel", "test_pkg.LICENSE": b"notice",
               "convert_hf_to_gguf.py": b"# inert signed fixture\n", "LICENSE": b"fixture notice"}
    for name, data in members.items():
        (payload/name).write_bytes(data)
    run("vault", "create", "--yes")
    args = ["engines", "add", "convert-kit", "--release", VERSION, "--from", kit,
            "--verify-key", signer, "--target", TARGET]
    run(*args, "--dry-run", ok=False)
    run("engines", "add", VERSION, "--from", source, "--verify-key", signer,
        "--target", target.name, "--yes")
    dest = vault/"engines/convert-kit"/VERSION/TARGET
    def snapshot():
        return {p:p.lstat().st_mtime_ns for p in root.rglob("*")}
    before = snapshot()
    run(*args, ok=False)
    run(*args[:-2], "--dry-run", ok=False)
    run(*args[:-1], "unknown", "--dry-run", ok=False)
    plan = run(*args, "--dry-run")
    assert not plan["execution"] and not plan["network"] and plan["trust_change"]
    assert plan["peak_bytes"] > plan["copy_bytes"] >= sum(map(len, members.values()))
    assert plan["destination"] == f"VAULT/engines/convert-kit/{VERSION}/{TARGET}"
    assert snapshot() == before
    saved = root/"approval.json"
    saved.write_text(json.dumps(plan))
    apply = ["--apply-plan", saved, "--yes"]
    run(*apply, ok=False)
    changed = payload/"python.tar.gz"
    changed.rename(root/"old")
    changed.write_bytes(members[changed.name])
    stale = run(*apply, *args, ok=False)
    assert stale["code"] == "PLAN_CHANGED", stale
    assert not dest.exists()
    change_host(env,vault,vault,*args)
    assert not dest.exists()
    changed.write_bytes(b"changed")
    run(*args,"--yes",ok=False)
    changed.write_bytes(members[changed.name])
    assert not dest.exists()
    saved.write_text(json.dumps(run(*args, "--dry-run")))
    run(*apply, *args, binary="reliquary")
    for name, data in members.items():
        file = dest/"payload"/name
        assert file.read_bytes() == data and file.stat().st_mode & 0o777 == 0o600
    assert (dest/"repair/index.bin").read_bytes() == (dest/"repair/index.copy.bin").read_bytes()
    assert (dest/"repair/recovery.bin").stat().st_size > 0
    before = snapshot()
    run(*args, "--yes", ok=False)
    run(*apply, *args, ok=False)
    assert before == snapshot()


with tempfile.TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("Conversion kit approval, stale inputs, protected storage and refusal checks passed")
