"""Exercise signed conversion data storage on a disposable vault. No code runs from the kit."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from contextlib import nullcontext
from threading import Timer

from profile_change import change_host

FIX = Path("crates/rlq-engine/src/archive/stored")
TARGET = "aarch64-apple-darwin"
VERSION = "v1.2.3"
KEY = "ed25519:SUwrRkS5fzgk4tXnT3GtX6nyIPvAM9WKRHzSvDzsMTM="


def fixture(source, kit):
    def signed(folder, name, raw, signature):
        (folder/name).write_bytes(raw)
        (folder/(name+".sig")).write_bytes((FIX/"conversion"/signature).read_bytes())

    target = source/"macos-arm64-metal"
    target.mkdir(parents=True)
    signed(source, "source.json", (FIX/"conversion/source.json").read_bytes(), "source.sig")
    (source/"source.tar.gz").write_bytes((FIX/"conversion/source.bin").read_bytes())
    engine = (FIX/"stage/tar.json").read_bytes()
    signed(target, "engine.json", engine, "engine.sig")
    (target/json.loads(engine)["asset"]).write_bytes((FIX/"stage/tar.bin").read_bytes())
    payload = kit/"payload"
    payload.mkdir(parents=True)
    signed(kit, "conversion.json", (FIX/"conversion/conversion.json").read_bytes(), "conversion.sig")
    members = {"python.tar.gz": (FIX/"conversion/tar.bin").read_bytes(), "python.LICENSE": b"licence",
               "test_pkg-1.0.0-py3-none-any.whl": (FIX/"conversion/zip.bin").read_bytes(), "test_pkg.LICENSE": b"notice",
               "convert_hf_to_gguf.py": b"# inert signed fixture\n", "LICENSE": b"fixture notice"}
    for name, data in members.items():
        (payload/name).write_bytes(data)
    return target, members


def removal_dependencies(root, vault, vault_id, env, run, dest):
    """Change only the conversion target after reviewing runtime removal."""
    runtime = vault/"engines/llama.cpp"/VERSION
    parked = root/"parked-kit"
    args = ["engines", "remove", VERSION, "--verify-key", KEY]
    saved = root/"stale-removal.json"

    def contents(folder):
        return {str(p.relative_to(folder)): p.read_bytes() for p in folder.rglob("*") if p.is_file()}

    files, kit = contents(runtime), contents(dest)
    assert files and kit

    def review(plan):
        assert plan["permanent"] and not plan["network"] and not plan["execution"]
        assert plan["vault_id"] == vault_id and plan["destination"] == f"VAULT/engines/llama.cpp/{VERSION}"
        assert {f["path"] for f in plan["files"]} == set(files)
        if dest.exists():
            assert plan["dependent_kits"] == [TARGET]
        else:
            assert "dependent_kits" not in plan

    plain = subprocess.check_output(["target/debug/rlq","--vault",vault,"--plain",*args,"--dry-run"],
                                    env=env, timeout=60, stdin=subprocess.DEVNULL)
    assert b"conversion kit" in plain.lower() and TARGET.encode() in plain
    assert KEY.encode() not in plain

    def send(op, error=None, **fields):
        timer = Timer(60, worker.kill)
        timer.start()
        try:
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                reply = json.loads(worker.stdout.readline())
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply.get("error"))
                    return reply.get("result")
        finally:
            timer.cancel()
            timer.join()

    gallery = os.environ.get("RLQ_GALLERY_INVENTORY") == "1"
    with (subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                           stdin=subprocess.PIPE, stdout=subprocess.PIPE) if gallery else nullcontext()) as worker:
        if worker:
            send("list", drive=vault_id)
        for change in ("add", "remove", "replace"):
            if change == "add":
                dest.rename(parked)
            plan = run(*args, "--dry-run")
            review(plan)
            saved.write_text(json.dumps(plan))
            if worker:
                desktop = send("removeengine", drive=vault_id, version=VERSION, key=KEY, retention="keep")
                review(desktop)
            if change == "add":
                parked.rename(dest)
            else:
                dest.rename(parked)
                if change == "replace":
                    shutil.copytree(parked, dest)
                    assert contents(dest) == kit and not dest.samefile(parked)
            if worker:
                approval = dict(hash=desktop["plan_hash"], confirmation=VERSION)
                send("approve", error="PLAN_CHANGED", **approval)
                send("approve", error="PLAN_USED", **approval)
            error = run("--apply-plan", saved, "--yes", "--permanently", *args, ok=False)
            assert error["code"] == "PLAN_CHANGED", error["code"]
            assert contents(runtime) == files
            assert dest.exists() == (change != "remove")
            if dest.exists():
                assert contents(dest) == kit
            if change != "add":
                assert contents(parked) == kit
                if change == "replace":
                    dest.rename(root/"copy-kit")
                parked.rename(dest)
            assert not run("engines", "list")["pending_removals"]


def exercise(root):
    vault, source, kit = (root / name for name in ("vault", "source", "kit"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root/"state"), RELIQUARY_OFFLINE="1")
    signer = KEY
    target, members = fixture(source, kit)
    payload = kit/"payload"

    def run(*args, ok=True, binary="rlq"):
        r = subprocess.run(["target/debug/"+binary, "--vault", vault, "--json", *args],
                           env=env, capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
        assert (r.returncode == 0) == ok, (r.returncode, r.stdout[:350], r.stderr[:150])
        assert signer.encode() not in r.stdout+r.stderr and os.fsencode(root) not in r.stdout
        result = json.loads(r.stdout)
        assert result["ok"] == ok
        return result["data" if ok else "error"]

    vault_id = run("vault", "create", "--yes")["vault_id"]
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
    for name in ("source.json", "source.json.sig", "source.tar.gz"):
        saved.write_text(json.dumps(run(*args, "--dry-run")))
        installed_source = vault/"engines/llama.cpp"/VERSION/name
        replacement = root/"identical"
        replacement.write_bytes(installed_source.read_bytes())
        replacement.chmod(0o600)
        replacement.replace(installed_source)
        assert run(*apply, *args, ok=False)["code"] == "PLAN_CHANGED"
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

    def installed():
        listing = run("engines", "list", "--verify-key", signer)
        item, = listing["conversion_kits"]
        assert item["target"] == TARGET and item["release"] == VERSION
        assert item["source_present"] and not item["execution"]
        proof = item["evidence"]
        assert proof["recovery_verified"] and not proof["qualified"] and not proof["execution"]
        assert proof["active_requirements"] == 1
        assert proof["expanded_files"] == 6 and 0 < proof["expanded_bytes"] < 4096
        assert proof["packages"] == 1 and proof["python"] == "3.12.1"

    row, = run("engines", "list")["conversion_kits"]
    assert row["evidence"] is None and not row["execution"]
    installed()
    assert before == snapshot()
    removal_dependencies(root, vault, vault_id, env, run, dest)
    installed()
    before = snapshot()
    if os.environ.get("RLQ_GALLERY_INVENTORY") == "1":
        # The gallery must agree with the CLI about signed source, target and kit.
        # Only the CLI receives the private cache lookup key.
        requests = [dict(op="list", drive=vault_id),
                    dict(op="engines", drive=vault_id, key=signer)]
        result = subprocess.run(["target/debug/examples/gallery"], env=env, check=True,
                                input="".join(json.dumps(r)+"\n" for r in requests),
                                text=True, capture_output=True, timeout=60)
        _, report = result.stdout.splitlines()
        assert signer not in report and str(root) not in report and "cache_key" not in report
        gallery = json.loads(report)["result"]
        cli = run("engines", "list", "--verify-key", signer)
        for version in cli["engine_versions"]:
            for item in version["inventories"]:
                del item["cache_key"]
        assert gallery == dict(cli, vault_id=vault_id)
        subprocess.run(["node", "--input-type=module", "-e", """
            import {runtimeMatches} from './desktop/runtimes.mjs'
            import {readFileSync} from 'node:fs'
            const report = JSON.parse(readFileSync(0, 'utf8'))
            if (!runtimeMatches(report, report.vault_id, true, false)) process.exit(1)
        """], check=True, input=json.dumps(gallery), text=True, timeout=15)
        assert before == snapshot()
    plain = subprocess.check_output(["target/debug/rlq","--vault",vault,"--plain",
                                     "engines","list","--verify-key",signer],env=env,timeout=45)
    assert b"Conversion kit" in plain and TARGET.encode() in plain
    assert signer.encode() not in plain and b"3.12.1" in plain
    assert before == snapshot()
    weights = root/"original"
    weights.mkdir()
    header = json.dumps({"a":dict(dtype="F16",shape=[2],data_offsets=[0,4])}).encode()
    (weights/"model.safetensors").write_bytes(len(header).to_bytes(8,"little")+header+bytes(4))
    run("add",weights,"--yes")
    preview = ["shrink","original","--dry-run","--convert-kit",VERSION,"--target",TARGET,"--verify-key",signer]
    before = snapshot()
    result = run(*preview)
    proof = result["conversion_kit"]
    assert proof["release"] == VERSION and proof["target"] == TARGET
    assert proof["manifest_sha256"] == run("engines","list","--verify-key",signer)["conversion_kits"][0]["evidence"]["manifest_sha256"]
    assert result["conversion_kit_verified"] and not result["execution"] and not proof["qualified"]
    assert not result["eligible_precision"] and not result["quantizer_verified"]
    assert "conversion_kit" not in run("shrink","original","--dry-run")
    for index, value in [(4,"../bad"),(4,"v1.2.4"),(6,"x86_64-apple-darwin"),(8,"bad")]:
        invalid = preview.copy()
        invalid[index] = value
        run(*invalid,ok=False)
    run(*preview[:-2],ok=False)
    run(*preview[:2],*preview[3:],ok=False)
    run(*preview,"--check-output",weights,ok=False)
    plain = subprocess.check_output(["target/debug/rlq","--vault",vault,"--plain",*preview],env=env,timeout=45)
    assert b"Kit signatures" in plain and TARGET.encode() in plain and signer.encode() not in plain
    assert snapshot() == before
    for name in ["payload/python.tar.gz", "repair/index.copy.bin", "conversion.json.sig"]:
        file = dest/name
        data = file.read_bytes()
        file.write_bytes(b"bad")
        run(*preview,ok=False)
        run("engines", "list", "--verify-key", signer, ok=False)
        file.write_bytes(data)
    installed()
    original = vault/"engines/llama.cpp"/VERSION
    original.rename(root/"detached")
    run(*preview,ok=False)
    row, = run("engines","list")["conversion_kits"]
    assert not row["source_present"] and row["evidence"] is None
    run("engines","list","--verify-key",signer,ok=False)
    (root/"detached").rename(original)
    extra = dest.parent/"unknown"
    extra.mkdir()
    run("engines","list",ok=False)
    extra.rmdir()
    installed()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Conversion kit approval, stale inputs, protected storage and refusal checks passed")
