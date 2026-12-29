"""Store inert conversion media through the offline gallery. Never execute kit files."""
from base64 import b64decode
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from conversion_kit import KEY, TARGET, VERSION, fixture
from runtime_inventory import OTHER
from shrink import gguf, original


def compare_shrink(report, terminal, request, content):
    # Free space is observed independently by the two read-only clients.
    def stable(check):
        assert check["budget_bytes"] == max(0, check["free_bytes"] - (2 << 30))
        assert check["model_id"] == request["model"] and check["parent_content_id"] == content
        assert not check["execution"] and not check["quantizer_verified"]
        assert check["output_bytes"] is None and "candidate" not in check
        return {k: v for k, v in check.items() if k not in ("budget_bytes", "free_bytes")}

    assert stable(report) == stable(terminal)
    fields = request.copy()
    fields["signer"] = sha256(b64decode(fields.pop("key").split(":")[1])).hexdigest()
    fields["content"] = content
    subprocess.run(["node", "--input-type=module", "-e", """
        import {shrinkToolMatches} from './desktop/runtimes.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [check, fields] = JSON.parse(readFileSync(0))
        strictEqual(shrinkToolMatches(check, fields), true)
        strictEqual(shrinkToolMatches({...check, execution:true}, fields), false)
        strictEqual(shrinkToolMatches(check, {...fields, content:'0'.repeat(64)}), false)
        strictEqual(shrinkToolMatches(check, {...fields, signer:'0'.repeat(64)}), false)
    """], input=json.dumps([report, fields]), text=True, check=True, timeout=15)


def renderer(plan, drive, signer):
    fields = dict(drive=drive, version=VERSION, target=TARGET, signer=signer)
    subprocess.run(["node", "--input-type=module", "-e", """
        import {conversionMatches} from './desktop/runtimes.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [plan, fields] = JSON.parse(readFileSync(0))
        strictEqual(conversionMatches(plan, fields), true)
        strictEqual(conversionMatches({...plan, execution:true}, fields), false)
        strictEqual(conversionMatches(plan, {...fields, target:'x86_64-apple-darwin'}), false)
        strictEqual(conversionMatches(plan, {...fields, signer:'0'.repeat(64)}), false)
    """], input=json.dumps([plan, fields]), text=True, timeout=15, check=True)


def exercise(root):
    vault, other, origin, kit = (root / name for name in ("vault", "other", "origin", "kit"))
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "profile"), RELIQUARY_OFFLINE="1")
    engine, members = fixture(origin, kit)
    signer = sha256(b64decode(KEY.split(":")[1])).hexdigest()
    source = vault / "engines/llama.cpp" / VERSION
    installed = vault / "engines/convert-kit" / VERSION / TARGET

    def cli(path, *args, refuse=False):
        result = subprocess.run(["target/debug/rlq", "--vault", path, "--json", *args],
                                env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
        assert KEY.encode() not in result.stdout + result.stderr and str(kit).encode() not in result.stdout
        reply = json.loads(result.stdout)
        assert reply["ok"] != refuse and (result.returncode == 0) != refuse, result.stdout[:250]
        return reply["error" if refuse else "data"]

    def snapshot(tree=root):
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns, p.stat().st_size) for p in tree.rglob("*")}

    drive, selected = (cli(v, "vault", "create", "--yes")["vault_id"] for v in (vault, other))
    cli(vault, "engines", "add", VERSION, "--from", origin, "--verify-key", KEY,
        "--target", engine.name, "--yes")
    origin.rename(root / "disconnected")
    args = ["engines", "add", "convert-kit", "--release", VERSION, "--from", kit,
            "--verify-key", KEY, "--target", TARGET]
    request = dict(drive=drive, version=VERSION, key=KEY, target=TARGET, folder=str(kit))
    with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert KEY not in line and OTHER not in line and "cache_key" not in line
                if op != "list":
                    assert str(root) not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve"
                    continue
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

        def preview():
            before = snapshot()
            plan = send("addconversion", **request)
            assert snapshot() == before and plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["input"] == dict(action="add_conversion", version=VERSION, target=TARGET,
                                         signer=signer)
            assert plan["trust_change"] and plan["offline"] and plan["effect"] == "costly"
            assert not any(plan[k] for k in ("execution", "network", "permanent", "disclosure"))
            assert plan["destination"] == f"VAULT/engines/convert-kit/{VERSION}/{TARGET}"
            expected = {str(p.relative_to(kit)): (p.stat().st_size, sha256(p.read_bytes()).hexdigest())
                        for p in kit.rglob("*") if p.is_file()}
            assert len(plan["files"]) == len(expected)
            assert {f["path"]: (f["size"], f["sha256"]) for f in plan["files"]} == expected
            assert plan["peak_bytes"] > plan["copy_bytes"] == sum(size for size, _ in expected.values())
            # This tiny fixture must not count the free-space reserve as kit data.
            assert plan["peak_bytes"] < 2 << 30
            assert plan["free_bytes"] >= plan["peak_bytes"] + (2 << 30)
            return plan

        def approve(plan, error=None, typed=signer):
            fields = {} if typed is None else dict(confirmation=typed)
            result = send("approve", hash=plan["plan_hash"], error=error, **fields)
            send("approve", hash=plan["plan_hash"], confirmation=signer, error="PLAN_USED")
            if error:
                assert not installed.exists()
            else:
                assert result == dict(operation_id=plan["plan_id"], vault_id=drive, model_id=None)

        send("addconversion", error="NOT_FOUND", **request)
        assert send("list", drive=selected)["collection"]["id"] == selected
        other_before = snapshot(other)
        before = snapshot()
        for key in request:
            send("addconversion", error="INVALID_INPUT", **{k: v for k, v in request.items() if k != key})
        for bad in (dict(drive=str(vault)), dict(target="unknown"), dict(version="latest"),
                    dict(folder="relative"), dict(folder=str(source)), dict(folder=str(root / "profile")),
                    dict(selection=TARGET), dict(confirmation=signer)):
            send("addconversion", error="INVALID_INPUT", **dict(request, **bad))
        for key in ("bad", OTHER):
            send("addconversion", error="IDENTITY_UNCONFIRMED", **dict(request, key=key))
        send("addconversion", error="NOT_FOUND", **dict(request, drive=selected))
        send("addconversion", error="DAMAGED", **dict(request, target="x86_64-apple-darwin"))
        plan = preview()
        renderer(plan, drive, signer)
        send("cancel")
        approve(plan, "PLAN_USED")
        for typed in (None, signer[:12], signer.upper()):
            approve(preview(), "SOURCE_RESTRICTED", typed)
        plan = preview()
        send("engines", drive=drive)
        approve(plan, "PLAN_USED")
        terminal = cli(vault, *args, "--dry-run")
        plan = preview()
        assert terminal["caller"] == "cli"
        for key in ("files", "input", "destination", "copy_bytes", "peak_bytes"):
            assert terminal[key] == plan[key]
        send("approve", hash=terminal["plan_hash"], confirmation=signer, error="PLAN_CHANGED")
        approve(plan, "PLAN_USED")
        assert before == snapshot()
        saved = root / "approval.json"
        saved.write_text(json.dumps(plan))
        before = snapshot()
        cli(vault, *args, "--apply-plan", saved, "--yes", refuse=True)
        assert before == snapshot()

        # Replacing reviewed inputs with byte-identical data invalidates consent.
        for item in (kit / "conversion.json", kit / "conversion.json.sig", kit / "payload/python.tar.gz",
                     source / "source.json", source / "source.json.sig", source / "source.tar.gz"):
            plan = preview()
            replacement = root / "replacement"
            shutil.copy2(item, replacement)
            replacement.replace(item)
            before = snapshot()
            approve(plan, "PLAN_CHANGED")
            assert before == snapshot(), item
        plan = preview()
        old = kit.rename(root / "original-kit")
        shutil.copytree(old, kit)
        approve(plan, "PLAN_CHANGED")
        for item, error in [(kit / "conversion.json.sig", "IDENTITY_UNCONFIRMED"),
                            (kit / "payload/convert_hf_to_gguf.py", "DAMAGED")]:
            raw = item.read_bytes()
            item.write_bytes(b"x" * len(raw))
            before = snapshot()
            send("addconversion", error=error, **request)
            assert before == snapshot() and not installed.exists()
            item.write_bytes(raw)

        originals = snapshot(kit), snapshot(source)
        plan = preview()
        approve(plan)
        assert originals == (snapshot(kit), snapshot(source)) and snapshot(other) == other_before
        assert (root / "profile" / (plan["plan_id"] + ".receipt")).read_text() == plan["plan_hash"]
        for member in plan["files"]:
            file = installed / member["path"]
            assert sha256(file.read_bytes()).hexdigest() == member["sha256"]
            assert file.stat().st_mode & 0o777 == 0o600
        for name, data in members.items():
            assert (installed / "payload" / name).read_bytes() == data
        assert (installed / "repair/index.bin").read_bytes() == (installed / "repair/index.copy.bin").read_bytes()
        assert (installed / "repair/recovery.bin").stat().st_size > 0
        kit.rename(root / "away")
        before = snapshot()
        row, = send("engines", drive=drive)["conversion_kits"]
        assert row["evidence"] is None and not row["execution"]
        report = send("engines", drive=drive, key=KEY)
        expected = cli(vault, "engines", "list", "--verify-key", KEY)
        assert report["conversion_kits"] == expected["conversion_kits"] and not report["checked_online"]
        item, = report["conversion_kits"]
        proof = item["evidence"]
        assert item["target"] == TARGET and item["release"] == VERSION and item["source_present"]
        assert proof["recovery_verified"] and not proof["qualified"] and not proof["execution"]
        assert proof["python"] == "3.12.1" and proof["packages"] == 1
        assert send("engines", drive=selected)["conversion_kits"] == []
        assert before == snapshot()
        (root / "away").rename(kit)
        before = snapshot()
        send("addconversion", error="PLAN_CHANGED", **request)
        assert before == snapshot()

        # A verified tool report cannot authorize conversion or write output.
        weights, alternate = root / "weights", root / "alternate"
        weights.mkdir()
        alternate.mkdir()
        (weights / "model.safetensors").write_bytes(original("test"))
        (alternate / "model.gguf").write_bytes(gguf("alternate", attention=True))
        model = cli(vault, "add", weights, "--yes")["model_id"]
        wrong = cli(vault, "add", alternate, "--yes")["model_id"]
        tool = dict(drive=drive, model=model, version=VERSION, target=TARGET, key=KEY, tool="conversion")
        shrink = ["shrink", model, "--dry-run", "--convert-kit", VERSION,
                  "--target", TARGET, "--verify-key", KEY]
        before = snapshot()
        send("shrinktool", error="PLAN_CHANGED", **tool)
        models = send("list", drive=drive)["collection"]["models"]
        content = next(row["content_id"] for row in models if row["id"] == model)
        for field in tool:
            send("shrinktool", error="INVALID_INPUT", **{k: v for k, v in tool.items() if k != field})
        for bad in (dict(drive=str(vault)), dict(model="weights"), dict(version="latest"),
                    dict(tool="other"), dict(target="unknown"), dict(key=True),
                    dict(on=False), dict(on=None), dict(context=None), dict(context=0),
                    dict(context="512"), dict(context=True),
                    dict(output=str(origin)), dict(execution=True), dict(folder=str(kit))):
            send("shrinktool", error="INVALID_INPUT", **dict(tool, **bad))
        send("shrinktool", error="PLAN_CHANGED", **dict(tool, drive=selected))
        send("shrinktool", error="IDENTITY_UNCONFIRMED", **dict(tool, key=OTHER))
        send("shrinktool", error="UNSUPPORTED", **dict(tool, model=wrong))
        send("shrinktool", error="UNSUPPORTED", **dict(tool, tool="quantizer", target=engine.name))
        local = send("shrinktool", **tool)
        assert local["conversion_kit_verified"] and not local["conversion_kit"]["qualified"]
        assert local["conversion_kit"]["manifest_sha256"] == proof["manifest_sha256"]
        compare_shrink(local, cli(vault, *shrink), tool, content)
        hypothetical = dict(tool, on="32GB Mac", context=512)
        compare_shrink(send("shrinktool", **hypothetical),
                       cli(vault, *shrink, "--on", "32GB Mac", "--context", "512"), hypothetical, content)
        send("approve", hash=plan["plan_hash"], confirmation=signer, error="PLAN_USED")
        assert before == snapshot()
        sealed, = (vault / "models/weights").glob("*/files/model.safetensors")
        for path, error in ((installed / "conversion.json.sig", "IDENTITY_UNCONFIRMED"),
                            (installed / "payload/python.tar.gz", "DAMAGED"),
                            (sealed, "DAMAGED")):
            data = path.read_bytes()
            path.write_bytes(b"x" * len(data))
            before = snapshot()
            send("shrinktool", error=error, **tool)
            assert snapshot() == before
            path.write_bytes(data)
        compare_shrink(send("shrinktool", **tool), local, tool, content)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery conversion kit approval, protected storage and offline inventory passed")
