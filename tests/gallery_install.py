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
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--matrix", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery signed runtime installation, consent, isolation and stale approvals passed")
    if args.matrix:
        with tempfile.TemporaryDirectory() as tmp:
            matrix(Path(tmp).resolve())
        print("Gallery standard, extended and CUDA companion installations passed")
