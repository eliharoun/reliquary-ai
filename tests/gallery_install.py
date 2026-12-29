"""Offline gallery installation of signed, inert runtime media on a disposable drive."""
from base64 import b64decode
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from engine_add import FIX, KEY
from portable_verify import sample
from runtime_inventory import OTHER


def renderer(plan, drive, version, signer, directories, expected, digest=None):
    fields = dict(drive=drive, version=version, signer=signer, directories=directories)
    if digest is not None:
        fields["digest"] = digest
    subprocess.run(["node", "--input-type=module", "-e", """
        import {engineRepairState} from './desktop/engine-repair.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [plan, fields, expected] = JSON.parse(readFileSync(0))
        strictEqual(engineRepairState(plan, fields), expected)
        if (fields.digest) {
          const {digest, ...local} = fields
          strictEqual(engineRepairState(plan, local), null)
          strictEqual(engineRepairState(plan, {...fields, digest: '0'.repeat(64)}), null)
        }
    """], input=json.dumps([plan, fields, expected]), text=True, check=True, timeout=10)


def export_renderer(plan, drive, version, signer, folder):
    fields = dict(drive=drive, version=version, signer=signer, folder=str(folder))
    subprocess.run(["node", "--input-type=module", "-e", """
        import {engineExportMatches} from './desktop/engine-repair.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [plan, fields] = JSON.parse(readFileSync(0))
        strictEqual(engineExportMatches(plan, fields), true)
        strictEqual(engineExportMatches(plan, {...fields, folder: fields.folder + '/other'}), false)
    """], input=json.dumps([plan, fields]), text=True, check=True, timeout=10)


def removal_renderer(plan, drive, version, signer, release=False, pending=False):
    fields = dict(drive=drive, version=version, signer=signer, release=release, pending=pending)
    subprocess.run(["node", "--input-type=module", "-e", """
        import {engineRemovalMatches} from './desktop/engine-remove.mjs'
        import {readFileSync} from 'node:fs'
        import {strictEqual} from 'node:assert'
        const [plan, fields] = JSON.parse(readFileSync(0))
        strictEqual(engineRemovalMatches(plan, fields), true)
    """], input=json.dumps([plan, fields]), text=True, check=True, timeout=10)


def external_repair(root, vault, drive, version, target, signer, evidence, digest, server):
    """A second profile can repair once without inheriting the original receipts."""
    home = root / "new-profile"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")
    registration = subprocess.run(
        ["target/debug/rlq", "--json", "--vault", vault, "vault", "register", vault, "--yes"],
        env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=45,
    )
    assert json.loads(registration.stdout)["data"]["vault_id"] == drive
    local = dict(drive=drive, version=version, key=KEY)
    request = dict(local, file=str(evidence), digest=digest)
    raw = evidence.read_bytes()
    receipts = json.loads(raw)["receipts"]
    original = server.read_bytes()
    server.unlink()

    def snapshot():
        return {p: (p.stat().st_ino, p.stat().st_mtime_ns) for p in root.rglob("*")}

    def unadopted():
        catalogue = (home / "drives.json").read_bytes()
        assert "engine_recovery" not in json.loads(catalogue)
        assert not (home / "identity.key").exists()
        assert str(evidence).encode() not in catalogue
        assert all(value.encode() not in catalogue for value in receipts.values())
        send("repairengine", error="IDENTITY_UNCONFIRMED", **local)

    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert all(secret not in line for secret in (KEY, OTHER, evidence.name, *receipts.values()))
                if op != "list":
                    assert str(root) not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve"
                    continue
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

        def review():
            before = snapshot()
            plan = send("enginerecordrepair", **request)
            assert before == snapshot() and plan["caller"] == "desktop"
            assert plan["vault_id"] == drive and plan["offline"] and plan["trust_change"]
            assert plan["input"] == dict(action="repair_engine", version=version,
                                         signer=signer, recovery_sha256=digest)
            assert plan["destination"] == "VAULT/engines/llama.cpp/" + version
            assert not any(plan[k] for k in ("permanent", "execution", "network", "disclosure"))
            assert {item["target"] for item in plan["engine_damage"]} == {"source", target}
            return plan

        def approve(plan, error=None, typed=signer):
            fields = {} if typed is None else dict(confirmation=typed)
            result = send("approve", hash=plan["plan_hash"], error=error, **fields)
            send("approve", hash=plan["plan_hash"], confirmation=signer, error="PLAN_USED")
            if error:
                assert not server.exists()
            else:
                assert result == dict(operation_id=plan["plan_id"], vault_id=drive, model_id=None)

        send("list", drive=drive)
        before = snapshot()
        unadopted()
        for key in request:
            send("enginerecordrepair", error="INVALID_INPUT",
                 **{k: v for k, v in request.items() if k != key})
        for bad in (dict(file="relative"), dict(digest="A" * 64), dict(digest=digest[:-1]),
                    dict(version="latest"), dict(recovery_sha256=digest), dict(confirmation=signer)):
            send("enginerecordrepair", error="INVALID_INPUT", **dict(request, **bad))
        for bad in (dict(key=OTHER), dict(digest="0" * 64)):
            send("enginerecordrepair", error="IDENTITY_UNCONFIRMED", **dict(request, **bad))
        plan = review()
        renderer(plan, drive, version, signer, [target], "repair", digest)
        send("cancel")
        approve(plan, "PLAN_USED")
        for typed in (None, digest, signer[:12]):
            approve(review(), "SOURCE_RESTRICTED", typed)
        assert snapshot() == before

        forged = json.loads(raw)
        forged["receipts"][target] = receipts["source"]
        wrong = evidence.with_name("untrusted.json")
        wrong.write_text(json.dumps(forged))
        send("enginerecordrepair", error="IDENTITY_UNCONFIRMED",
             **dict(request, file=str(wrong), digest=sha256(wrong.read_bytes()).hexdigest()))
        plan = review()
        shutil.copy2(evidence, wrong)
        wrong.replace(evidence)
        before = snapshot()
        approve(plan, "PLAN_CHANGED")
        assert snapshot() == before
        approve(review())
        assert server.read_bytes() == original and server.stat().st_mode & 0o777 == 0o600
        assert evidence.read_bytes() == raw and sha256(raw).hexdigest() == digest
        unadopted()
        renderer(review(), drive, version, signer, [target], "clean", digest)
        send("cancel")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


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
                if op == "engineexport" and not error:
                    assert str(root / "state") not in line and str(vault) not in line
                elif op != "list":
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
            typed = version if plan["input"]["action"] == "remove_engine" else signer
            send("approve", hash=plan["plan_hash"], confirmation=typed, error="PLAN_USED")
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

        # Planning uses the same signed selection as the CLI without creating
        # an installation grant, a staging directory or any local records.
        estimate = dict(request, drive=selected, mode="folder", target=drive,
                        size="1GB", uses="coding", priority="backups")
        budget = ["save", "--plan", "1GB", "--for", "coding", "--engine-version", version,
                  "--engine-target", target, "--verify-key", KEY, "--to", vault]

        def parity(fields, flags):
            expected = cli(active, *flags)
            result = send("runtimeplan", **fields)
            # Scratch space can change between processes.
            for value in (expected, result):
                assert value["volume"]["vault_id"] == drive
                value["volume"].pop("available_bytes")
                assert value["volume"]["budget_bytes"] == 0
            assert result == expected
            return result

        pending = preview()
        report = parity(estimate, [*budget, "--engine-from", source])
        approve(pending, error="PLAN_USED", confirmation=signer)
        assert report["engine_bytes"] == pending["peak_bytes"] and not report["engine"]["installed"]
        assert report["engine"]["missing_digests"] == pending["input"]["missing_digests"]
        tight = report
        assert tight["engine_shortfall_bytes"] == report["engine_bytes"] and not tight["new_peak_bytes"]
        for change in (dict(drive=drive),dict(target=selected),dict(mode="installed"),
                       dict(mode="online"),dict(folder=None),dict(target=None),dict(selection=""),
                       dict(approve="yes"),dict(folder="relative"),dict(version="latest")):
            send("runtimeplan", error="PLAN_CHANGED" if change==dict(drive=drive) else "INVALID_INPUT",
                 **dict(estimate, **change))
        send("runtimeplan", error="IDENTITY_UNCONFIRMED", **dict(estimate, key=OTHER))
        for group in ("standard","extended"):
            send("runtimeplan", error="DAMAGED", **dict(estimate, selection=group))
        no_folder = {k:v for k,v in estimate.items() if k != "folder"}
        send("runtimeplan", error="INVALID_INPUT", **no_folder)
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
        send("runtimeplan", error="DAMAGED", **estimate)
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
        before = snapshot()
        report = parity(dict(no_folder, mode="installed"), budget)
        assert report["engine"]["installed"] and report["engine_bytes"] == 0
        assert not report["engine_shortfall_bytes"] and before == snapshot()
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
        receipts = json.loads(store.read_bytes())["engine_recovery"][drive][version]
        output = root / "independent"
        output.mkdir(mode=0o700)
        evidence = output / ("llama-" + version + "-recovery.json")
        export = dict(repair, folder=str(output))
        sample(root / "unregistered")
        nested = root / "unregistered/vault/models/private"
        nested.mkdir(mode=0o700)

        def evidence_plan():
            before = snapshot()
            plan = send("engineexport", **export)
            assert snapshot() == before
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["offline"] and plan["disclosure"] and plan["effect"] == "change"
            assert not any(plan[k] for k in ("execution", "network", "permanent", "trust_change"))
            assert plan["input"] == dict(action="export_engine_recovery", version=version,
                                         signer=signer, to=str(evidence))
            assert plan["destination"] == str(evidence)
            file, = plan["files"]
            assert file["path"] == evidence.name and file["size"] == plan["copy_bytes"]
            assert 0 < file["size"] <= 16384 and plan["peak_bytes"] >= file["size"]
            assert all(value not in json.dumps(plan) for value in receipts.values())
            return plan

        before = snapshot()
        for key in export:
            send("engineexport", error="INVALID_INPUT", **{k: v for k, v in export.items() if k != key})
        for change in (dict(version="latest"), dict(folder="relative"), dict(folder=str(nested)),
                       dict(folder=str(active)), dict(folder=str(root / "state")),
                       dict(to=str(evidence)), dict(confirmation=signer)):
            send("engineexport", error="INVALID_INPUT", **dict(export, **change))
        for key in (OTHER, KEY + " "):
            send("engineexport", error="IDENTITY_UNCONFIRMED", **dict(export, key=key))
        plan = evidence_plan()
        export_renderer(plan, drive, version, signer, output)
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=signer)
        approve(evidence_plan(), error="SOURCE_RESTRICTED")
        approve(evidence_plan(), error="SOURCE_RESTRICTED", confirmation=signer[:12])
        terminal_args = ["engines", "export-recovery", version, "--verify-key", KEY, "--to", evidence]
        terminal = cli(vault, *terminal_args, "--dry-run")
        plan = evidence_plan()
        assert plan["files"] == terminal["files"] and terminal["caller"] == "cli"
        send("approve", hash=terminal["plan_hash"], confirmation=signer, error="PLAN_CHANGED")
        approve(plan, error="PLAN_USED", confirmation=signer)
        assert before == snapshot()
        saved_plan = root / "export-plan.json"
        saved_plan.write_text(json.dumps(plan))
        before = snapshot()
        cli(vault, "--apply-plan", saved_plan, "--yes", *terminal_args, refuse=True)
        assert before == snapshot()

        plan = evidence_plan()
        old = output.rename(root / "original-output")
        output.mkdir(mode=0o700)
        before = snapshot()
        approve(plan, error="PLAN_CHANGED", confirmation=signer)
        assert before == snapshot() and not list(old.iterdir())
        plan = evidence_plan()
        marker = output / ".reliquary"
        marker.mkdir(mode=0o700)
        before = snapshot()
        approve(plan, error="INVALID_INPUT", confirmation=signer)
        assert before == snapshot() and not evidence.exists()
        marker.rmdir()
        plan = evidence_plan()
        evidence.write_bytes(b"keep")
        approve(plan, error="PLAN_CHANGED", confirmation=signer)
        assert evidence.read_bytes() == b"keep"
        evidence.unlink()
        plan = evidence_plan()
        approve(plan, confirmation=signer)
        receipt = store.parent / (plan["plan_id"] + ".receipt")
        assert receipt.read_text() == plan["plan_hash"]
        raw = evidence.read_bytes()
        assert str(root).encode() not in raw and KEY.encode() not in raw
        assert evidence.stat().st_mode & 0o777 == 0o600
        assert plan["files"] == [dict(path=evidence.name, size=len(raw), sha256=sha256(raw).hexdigest())]
        descriptor = (vault / ".reliquary/vault.json").read_bytes()
        assert json.loads(raw) == dict(version=1, vault=drive, release=version, signer=signer,
                                      descriptor=sha256(descriptor).hexdigest(), receipts=receipts,
                                      public_key=json.loads(descriptor)["public_key"])
        send("engineexport", error="PLAN_CHANGED", **export)
        assert evidence.read_bytes() == raw
        retained = evidence.rename(output / "retained.json")
        retained_digest = plan["files"][0]["sha256"]
        before = snapshot()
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
        send("engineexport", error="DAMAGED", **export)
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
        send("engineexport", error="IDENTITY_UNCONFIRMED", **export)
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

        original_profile = snapshot(store.parent)
        external_repair(root, vault, drive, version, target, signer, retained, retained_digest, server)
        assert original_profile == snapshot(store.parent)
        assert all(row["intact"] for row in inspect()["engine_damage"])
        send("cancel")

        remove = dict(repair, retention="keep")
        expected = {str(p.relative_to(installed)): sha256(p.read_bytes()).hexdigest()
                    for p in installed.rglob("*") if p.is_file()}

        def removal(release=False):
            before = snapshot()
            plan = send("removeengine", **dict(remove, retention="release" if release else "keep"))
            assert before == snapshot()
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive and plan["offline"]
            assert plan["effect"] == "permanent" and plan["permanent"]
            assert not any(plan[k] for k in ("network", "execution", "disclosure", "trust_change"))
            assert plan["input"] == dict(action="remove_engine", version=version, signer=signer,
                                         release_retention=release)
            assert plan["destination"] == "VAULT/engines/llama.cpp/" + version
            assert {e["path"]: e["sha256"] for e in plan["files"]} == expected
            return plan

        before = snapshot()
        send("removeengine", error="INVALID_INPUT", **repair)
        for change in (dict(version="latest"), dict(retention="RELEASE"), dict(retention=""),
                       dict(release_retention="true"), dict(target=target), dict(confirmation=version)):
            send("removeengine", error="INVALID_INPUT", **dict(remove, **change))
        send("removeengine", error="IDENTITY_UNCONFIRMED", **dict(remove, key=OTHER))
        plan = removal()
        removal_renderer(plan, drive, version, signer)
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=version)
        approve(removal(), error="SOURCE_RESTRICTED")
        for wrong in (signer, version + " ", "v1.2.4"):
            approve(removal(), error="INVALID_INPUT", confirmation=wrong)
        assert snapshot() == before
        plan = removal()
        state = vault / ".reliquary/state/00000000-0000-4000-8000-000000000001.json"
        state.write_text(json.dumps(dict(runtime=version, outcome="generated text")))
        before = snapshot()
        approve(plan, error="ENGINE_RETAINED", confirmation=version)
        send("removeengine", error="ENGINE_RETAINED", **remove)
        assert snapshot() == before
        plan = removal(release=True)
        removal_renderer(plan, drive, version, signer, release=True)
        # A byte-identical replacement cannot inherit permanent approval.
        replacement = server.with_name("replacement")
        shutil.copyfile(server, replacement)
        replacement.chmod(0o600)
        replacement.replace(server)
        before = snapshot()
        approve(plan, error="PLAN_CHANGED", confirmation=version)
        assert before == snapshot()
        sibling = installed.parent / "v1.2.4"
        sibling.mkdir(mode=0o700)
        marker = sibling / "marker"
        marker.write_bytes(b"unrelated")
        approve(removal(release=True), confirmation=version)
        assert not installed.exists() and state.exists() and marker.read_bytes() == b"unrelated"
        assert previous == snapshot(active)
        assert not {"engine_recovery", "engine_removals"} & json.loads(store.read_bytes()).keys()
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


def interrupt_removal(env, vault, drive, version, public, signer, empty):
    """Stop the worker after the signed removal ticket and atomic staging rename."""
    import time

    gallery = ["target/debug/examples/gallery"]
    fields = dict(drive=drive, version=version, key=public, retention="keep")
    installed = vault / "engines/llama.cpp" / version
    store = Path(env["RELIQUARY_HOME"]) / "drives.json"

    def write(op, **options):
        print(json.dumps(dict(op=op, **options)), file=worker.stdin, flush=True)

    def send(op, error=None, **options):
        write(op, **options)
        while True:
            line = worker.stdout.readline()
            assert public not in line
            reply = json.loads(line)
            if "event" not in reply:
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

    with subprocess.Popen(gallery, env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        send("list", drive=drive)
        plan = send("removeengine", **fields)
        removal_renderer(plan, drive, version, signer)
        staged = vault / ".reliquary/staging" / ("remove-engine-" + plan["plan_id"])
        try:
            write("approve", hash=plan["plan_hash"], confirmation=version)
            deadline = time.monotonic() + 120
            while installed.exists() and worker.poll() is None and time.monotonic() < deadline:
                time.sleep(.001)
        finally:
            if worker.poll() is None:
                worker.kill()
            worker.wait(timeout=10)
        assert worker.returncode < 0 and not installed.exists() and staged.is_dir()

    # Simulate interrupted unlink at two points. The ticket must cover every
    # surviving file, and still be authenticated after the last file is gone.
    selected = [p for p in staged.rglob("*") if p.is_file()]
    assert selected
    for path in selected if empty else selected[:1]:
        path.unlink()
    remaining = {str(p.relative_to(staged)) for p in selected if p.exists()}
    assert bool(remaining) != empty
    expected = [item for item in plan["files"] if item["path"] in remaining]
    saved = store.read_bytes()
    destination = "VAULT/.reliquary/staging/" + staged.name
    cli = subprocess.check_output(
        ["target/debug/rlq", "--json", "--vault", vault, "engines", "remove", version,
         "--verify-key", public, "--dry-run"], env=env, timeout=120)
    terminal = json.loads(cli)["data"]
    assert terminal["permanent"] and terminal["destination"] == destination and terminal["files"] == expected
    with subprocess.Popen(gallery, env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        send("list", drive=drive)
        assert send("engines", drive=drive)["pending_removals"] == [version]
        send("approve", hash=plan["plan_hash"], confirmation=version, error="PLAN_USED")
        send("removeengine", error="CHECK_INCOMPLETE", **dict(fields, key=OTHER))
        retry = send("removeengine", **fields)
        assert retry["files"] == expected and retry["destination"] == destination
        removal_renderer(retry, drive, version, signer, pending=True)
        send("approve", hash=retry["plan_hash"], confirmation=signer, error="INVALID_INPUT")
        retry = send("removeengine", **fields)
        unexpected = staged / "unreviewed"
        unexpected.mkdir(mode=0o700)
        send("approve", hash=retry["plan_hash"], confirmation=version, error="CHECK_INCOMPLETE")
        assert unexpected.is_dir() and store.read_bytes() == saved
        unexpected.rmdir()
        retry = send("removeengine", **fields)
        assert send("approve", hash=retry["plan_hash"], confirmation=version)["vault_id"] == drive
        send("approve", hash=retry["plan_hash"], confirmation=version, error="PLAN_USED")
        assert not staged.exists() and not installed.exists()
        assert send("engines", drive=drive)["pending_removals"] == []
        assert not {"engine_recovery", "engine_removals"} & json.loads(store.read_bytes()).keys()
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


def matrix(root, interrupt):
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
            def runtime_budget(mode):
                fields_plan = dict(fields, mode=mode, size="250GB", uses="vision", priority="models")
                folder = dict(folder=str(source)) if mode == "folder" else {}
                forecast = send("runtimeplan", **fields_plan, key=public, **folder)
                assert len(forecast["engine"]["targets"]) == count
                assert forecast["engine"]["installed"] == (mode == "installed")
                assert (forecast["engine_bytes"] == 0) == (mode == "installed")
                envelope = dict(plan=forecast, signer=signer)
                subprocess.run(["node", "--input-type=module", "-e", """
                    import {runtimePlanMatches} from './desktop/runtimes.mjs'
                    import {readFileSync} from 'node:fs'
                    const [result, fields] = JSON.parse(readFileSync(0))
                    if (!runtimePlanMatches(result, fields)) throw Error(fields.selection + ' ' + fields.mode)
                """], input=json.dumps([envelope,fields_plan]), text=True, check=True, timeout=10)
                return forecast

            forecast = runtime_budget("folder")
            plan = send("addengine", **fields, key=public, folder=str(source))
            assert forecast["engine_bytes"] == plan["peak_bytes"]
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
            runtime_budget("installed")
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
        if interrupt and count in (5, 17):
            interrupt_removal(env, vault, drive, version, public, signer, empty=count == 5)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--matrix", action="store_true")
    parser.add_argument("--interrupt", action="store_true", help="also stop disposable workers during matrix removal")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery signed runtime installation, repair, removal, consent and stale approvals passed")
    if args.matrix or args.interrupt:
        with tempfile.TemporaryDirectory() as tmp:
            matrix(Path(tmp).resolve(), args.interrupt)
        print("Gallery standard, extended and CUDA companion installations and repairs passed")
        if args.interrupt:
            print("Gallery interrupted removal with partial and empty staged sets passed")
