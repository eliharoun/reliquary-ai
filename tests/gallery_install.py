"""Offline gallery installation of signed, inert runtime media on a disposable drive."""
from base64 import b64decode
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from engine_add import FIX, KEY
from runtime_inventory import OTHER


def renderer(plan, drive, version, signer, directories, expected):
    fields = dict(drive=drive, version=version, signer=signer, directories=directories)
    subprocess.run(["node", "--input-type=module", "-e", """
        import {engineRepairState} from './desktop/engine-repair.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [plan, fields, expected] = JSON.parse(readFileSync(0))
        strictEqual(engineRepairState(plan, fields), expected)
    """], input=json.dumps([plan, fields, expected]), text=True, check=True, timeout=10)


def exercise(root):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")
    version, target = "v1.2.3", "macos-arm64-metal"
    signer = sha256(b64decode(KEY.split(":")[1])).hexdigest()
    source = root / "external"
    folder = source / target
    folder.mkdir(parents=True)
    for name in ("source.json", "source.json.sig", "source.tar.gz"):
        shutil.copyfile(FIX / "source" / name, source / name)
    manifest = json.loads((FIX / "stage/tar.json").read_bytes())
    archive = folder / manifest["asset"]
    shutil.copyfile(FIX / "stage/tar.json", folder / "engine.json")
    shutil.copyfile(FIX / "source/tar.sig", folder / "engine.json.sig")
    shutil.copyfile(FIX / "stage/tar.bin", archive)
    vault, active = root / "Travel", root / "Desk"
    installed = vault / "engines/llama.cpp" / version

    def cli(path, *args, refuse=False):
        reply = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert KEY.encode() not in reply.stdout + reply.stderr and str(source).encode() not in reply.stdout
        data = json.loads(reply.stdout)
        if refuse:
            assert reply.returncode != 0 and not data["ok"]
        else:
            assert reply.returncode == 0, reply.stdout[:250]
            return data["data"]

    def snapshot(path=root):
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in path.rglob("*")}

    drive, selected = (cli(path, "vault", "create", "--yes")["vault_id"] for path in (vault, active))
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert KEY not in line and OTHER not in line and str(source) not in line
                if op != "list":
                    assert str(root) not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve"
                    continue
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

        request = dict(drive=drive, version=version, folder=str(source), key=KEY, selection=target)

        def preview():
            before = snapshot()
            plan = send("addengine", **request)
            assert snapshot() == before
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["offline"] and plan["trust_change"]
            assert not any(plan[k] for k in ("execution", "network", "permanent", "disclosure"))
            assert plan["destination"] == "VAULT/engines/llama.cpp/" + version
            assert plan["peak_bytes"] > plan["copy_bytes"] > 79800
            data = plan["input"]
            assert data["action"] == "add_engine" and data["signer"] == signer
            assert data["version"] == version and data["commit"] == manifest["commit"]
            assert data["target"] == target and not data["all"] and not data["reuse_staged"]
            assert archive.name in data["missing_digests"]
            assert [f["path"] for f in plan["files"]] == ["source.tar.gz", target + "/" + archive.name]
            return plan

        def approve(plan, error=None, **fields):
            result = send("approve", hash=plan["plan_hash"], error=error, **fields)
            send("approve", hash=plan["plan_hash"], confirmation=signer, error="PLAN_USED")
            if error:
                if plan["input"]["action"] == "add_engine":
                    assert not installed.exists()
            else:
                assert result == dict(operation_id=plan["plan_id"], vault_id=drive, model_id=None)

        send("addengine", error="NOT_FOUND", **request)
        assert send("list", drive=selected)["collection"]["id"] == selected
        before = snapshot()
        for change in (dict(drive=str(vault)), dict(version="latest"), dict(folder="relative"),
                       dict(target=target), dict(all="true"), dict(confirmation=signer),
                       dict(selection=""), dict(selection="linux-x64-cudart"),
                       dict(selection="STANDARD"), dict(selection=target + " ")):
            send("addengine", error="INVALID_INPUT", **dict(request, **change))
        for key in (OTHER, KEY + " ", "bad"):
            send("addengine", error="IDENTITY_UNCONFIRMED", **dict(request, key=key))
        # Only one target is present. Neither matrix may silently shrink to that target.
        for missing in ("standard", "extended", "linux-x64-cpu"):
            send("addengine", error="DAMAGED", **dict(request, selection=missing))
        plan = preview()
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=signer)
        approve(preview(), error="SOURCE_RESTRICTED")
        approve(preview(), error="SOURCE_RESTRICTED", confirmation=signer[:12])
        plan = preview()
        send("engines", drive=drive)
        approve(plan, error="PLAN_USED", confirmation=signer)
        plan = preview()
        send("addengine", error="DAMAGED", **dict(request, selection="extended"))
        approve(plan, error="PLAN_USED", confirmation=signer)
        assert snapshot() == before

        # Neither surface can adopt an approval from the other.
        args = ["engines", "add", version, "--from", source, "--verify-key", KEY, "--target", target]
        terminal = cli(vault, *args, "--dry-run")
        plan = preview()
        send("approve", hash=terminal["plan_hash"], confirmation=signer, error="PLAN_CHANGED")
        approve(plan, error="PLAN_USED", confirmation=signer)
        saved = root / "approval.json"
        saved.write_text(json.dumps(plan))
        before = snapshot()
        cli(vault, "--apply-plan", saved, "--yes", *args, refuse=True)
        assert snapshot() == before

        for member in (archive, source / "source.json.sig"):
            plan = preview()
            replacement = member.with_name("replacement")
            shutil.copyfile(member, replacement)
            replacement.replace(member)
            approve(plan, error="PLAN_CHANGED", confirmation=signer)
        original = archive.read_bytes()
        archive.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        send("addengine", error="DAMAGED", **request)
        archive.write_bytes(original)
        plan = preview()
        vault.rename(root / "original")
        shutil.copytree(root / "original", vault)
        approve(plan, error="PLAN_CHANGED", confirmation=signer)
        vault.rename(root / "clone")
        (root / "original").rename(vault)

        previous = snapshot(active)
        approve(preview(), confirmation=signer)
        assert previous == snapshot(active)
        assert (installed / "source.tar.gz").read_bytes() == (source / "source.tar.gz").read_bytes()
        server = installed / target / "payload/bin/llama-server"
        assert not server.stat().st_mode & 0o111
        assert sha256(server.read_bytes()).hexdigest() == manifest["files"][0]["sha256"]
        before = snapshot()
        send("addengine", error="PLAN_CHANGED", **request)
        assert snapshot() == before
        source.rename(root / "away")
        before = snapshot()
        assert send("engines", drive=selected)["engine_versions"] == []
        report = send("engines", drive=drive, key=KEY)
        entry, = report["engine_versions"]
        item, = entry["inventories"]
        assert entry["source"]["recovery_verified"] and item["recovery_verified"]
        assert not item["execution"] and not entry["verified"] and not report["checked_online"]
        assert send("rememberfit")["vault_id"] == selected
        send("cancel")
        assert snapshot() == before

        repair = dict(drive=drive, version=version, key=KEY)
        store = root / "state/drives.json"
        saved = store.read_bytes()
        catalogue = json.loads(saved)
        receipts = catalogue["engine_recovery"][drive][version].copy()

        def inspect():
            before = snapshot()
            plan = send("repairengine", **repair)
            assert before == snapshot()
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive and plan["offline"]
            assert plan["input"] == dict(action="repair_engine", signer=signer, version=version)
            assert plan["destination"] == "VAULT/engines/llama.cpp/" + version
            assert not any(plan[k] for k in ("execution", "network", "trust_change", "disclosure", "permanent"))
            assert {d["target"] for d in plan["engine_damage"]} == {target, "source"}
            assert all(value not in json.dumps(plan) for value in receipts.values())
            return plan

        for change in (dict(version="latest"), dict(recovery_sha256="0" * 64),
                       dict(file=str(source)), dict(target=target), dict(confirmation=signer)):
            send("repairengine", error="INVALID_INPUT", **dict(repair, **change))
        for change in (dict(key=OTHER), dict(key=KEY + " "), dict(drive=selected)):
            send("repairengine", error="IDENTITY_UNCONFIRMED", **dict(repair, **change))
        clean = inspect()
        renderer(clean, drive, version, signer, [target], "clean")
        assert clean["peak_bytes"] == 0 and all(row["intact"] for row in clean["engine_damage"])
        approve(clean, error="PLAN_CHANGED", confirmation=signer)
        assert snapshot() == before

        # Lose bytes from both the signed source and the payload, with no external media.
        stored_source = installed / "source.tar.gz"
        server_bytes, source_bytes = server.read_bytes(), stored_source.read_bytes()
        stored_source.write_bytes(b"short")
        server.unlink()
        notice = installed / target / "payload/LICENSE"
        original_notice = notice.read_bytes()
        notice.write_bytes(bytes(len(original_notice)))
        before = snapshot()
        blocked = inspect()
        renderer(blocked, drive, version, signer, [target], "blocked")
        assert sum(row["deficit"] for row in blocked["engine_damage"]) == 1
        assert any(row["repairable"] for row in blocked["engine_damage"])
        approve(blocked, error="DAMAGED", confirmation=signer)
        assert snapshot() == before
        notice.write_bytes(original_notice)

        # A valid signature for another component is not authority for this target.
        catalogue["engine_recovery"][drive][version][target] = receipts["source"]
        store.write_text(json.dumps(catalogue))
        before = snapshot()
        send("repairengine", error="IDENTITY_UNCONFIRMED", **repair)
        assert before == snapshot()
        store.write_bytes(saved)
        before = snapshot()
        plan = inspect()
        renderer(plan, drive, version, signer, [target], "repair")
        assert plan["peak_bytes"] > 0 and sum(d["damaged_blocks"] for d in plan["engine_damage"]) == 3
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=signer)
        approve(inspect(), error="SOURCE_RESTRICTED")
        approve(inspect(), error="SOURCE_RESTRICTED", confirmation=signer[:12])
        assert snapshot() == before
        plan = inspect()
        stored_source.write_bytes(b"alter")
        approve(plan, error="PLAN_CHANGED", confirmation=signer)
        assert stored_source.read_bytes() == b"alter" and not server.exists()
        approve(inspect(), confirmation=signer)
        assert server.read_bytes() == server_bytes and not server.stat().st_mode & 0o111
        assert stored_source.read_bytes() == source_bytes
        assert all(row["intact"] for row in inspect()["engine_damage"])
        assert send("engines", drive=drive, key=KEY) == report
        assert previous == snapshot(active)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


def matrix(root):
    from engine_add import signed_matrix
    source, public, _, _ = signed_matrix(root)
    signer = sha256(b64decode(public.split(":")[1])).hexdigest()
    for selection, count in [("standard", 5), ("extended", 17), ("windows-x64-cuda", 2),
                             ("linux-arm64-cuda", 2)]:
        vault = root / selection
        env = dict(HOME=str(root), RELIQUARY_HOME=str(root / ("home-" + selection)), RELIQUARY_OFFLINE="1")
        created = subprocess.check_output(
            ["target/debug/rlq", "--json", "--vault", vault, "vault", "create", "--yes"],
            env=env, timeout=30)
        drive = json.loads(created)["data"]["vault_id"]
        fields = dict(drive=drive, version="v1.2.3", selection=selection)
        with subprocess.Popen(["target/debug/examples/gallery"], env=env, text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
            def send(op, **kwargs):
                print(json.dumps(dict(op=op, **kwargs)), file=worker.stdin, flush=True)
                while True:
                    reply = json.loads(worker.stdout.readline())
                    if "event" not in reply:
                        assert "result" in reply, (op, reply.get("error"))
                        return reply["result"]

            send("list", drive=drive)
            plan = send("addengine", **fields, key=public, folder=str(source))
            assert len(plan["files"]) == count + 1
            subprocess.run(["node", "--input-type=module", "-e", """
                import {installMatches} from './desktop/runtimes.mjs'
                import {readFileSync} from 'node:fs'
                const [plan, fields] = JSON.parse(readFileSync(0))
                if (!installMatches(plan, fields)) throw Error(fields.selection)
            """], input=json.dumps([plan, dict(fields, signer=signer)]), text=True, check=True, timeout=10)
            assert send("approve", hash=plan["plan_hash"], confirmation=signer)["vault_id"] == drive
            entry, = send("engines", drive=drive, key=public)["engine_versions"]
            assert len(entry["inventories"]) == count
            assert all(i["recovery_verified"] and not i["execution"] for i in entry["inventories"])
            version = fields["version"]
            installed = vault / "engines/llama.cpp" / version
            # Lose a recovery index from exactly one component in the set.
            component = selection + "rt" if count == 2 else entry["directories"][-1]
            index = installed / component / "repair/index.bin"
            saved = index.read_bytes()
            index.unlink()
            repair = send("repairengine", drive=drive, version=version, key=public)
            renderer(repair, drive, version, signer, entry["directories"], "repair")
            assert [d["target"] for d in repair["engine_damage"] if not d["intact"]] == [component]
            assert send("approve", hash=repair["plan_hash"], confirmation=signer)["vault_id"] == drive
            assert index.read_bytes() == saved
            assert send("engines", drive=drive, key=public)["engine_versions"] == [entry]
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--matrix", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery signed runtime installation, repair, consent, isolation and stale approvals passed")
    if args.matrix:
        with tempfile.TemporaryDirectory() as tmp:
            matrix(Path(tmp).resolve())
        print("Gallery standard, extended and CUDA companion installations and repairs passed")
