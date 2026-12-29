"""Gallery recovery kits use signed inert bytes and disposable local drives."""
import base64
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tempfile


def exercise(root):
    home = root / "home"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")
    fixture = json.loads(Path("tests/contracts/kit-v1.json").read_bytes())
    key, kit = fixture["key"], fixture["id"]
    unrelated = json.loads(Path("tests/contracts/fit-v1.json").read_bytes())
    wrong = json.loads(unrelated["vault"])["public_key"]
    media = root / "media"
    media.mkdir()
    for name in ("kit.json", "kit.sig"):
        (media / name).write_bytes(fixture[name].encode())
    (media / "kit.tar.gz").write_bytes(b"inert")

    def create(path):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, "vault", "create", "--yes"],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=30,
        )
        return json.loads(result.stdout)["data"]["vault_id"]

    def snapshot(path=root):
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in path.rglob("*")}

    target, active = root / "Travel", root / "Desk"
    drive, selected = create(target), create(active)
    recovery = target / "recovery"
    installed = recovery / ("kit-" + kit)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                if op != "addkit" or error:
                    assert key not in line and wrong not in line
                if op in ("kits", "verifykit", "removekit", "approve") or error:
                    assert str(root) not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve"
                    continue
                assert reply.get("error") == error, (op, reply.get("error"), error)
                return reply.get("result")

        source = dict(drive=drive, key=key, folder=str(media))
        verify = dict(drive=drive, key=key, id=kit)

        def preview(present=False):
            before = snapshot()
            plan = send("addkit", **source)
            assert before == snapshot()
            assert plan["input"] == {"action": "add_kit"} and plan["vault_id"] == drive
            assert plan["caller"] == "desktop" and plan["offline"] and plan["trust_change"]
            assert not any(plan[k] for k in ("network", "execution", "disclosure", "permanent"))
            assert plan["destination"] == str(target)
            item = plan["kit"]
            assert item["id"] == kit and item["source"] == str(media) and item["key"] == key
            assert item["targets"] == ["x86_64-pc-windows-msvc"] and len(item["missing"]) == 4
            assert item["present"] is present
            assert item["bytes"] == sum(f.stat().st_size for f in media.iterdir())
            assert plan["copy_bytes"] == (0 if present else item["bytes"])
            if present:
                assert plan["peak_bytes"] == 0
            else:
                assert plan["peak_bytes"] > item["bytes"]
            return plan

        def approve(plan, error=None, **fields):
            result = send("approve", hash=plan["plan_hash"], error=error, **fields)
            send("approve", hash=plan["plan_hash"], confirmation=kit, error="PLAN_USED")
            if not error:
                assert result == dict(operation_id=plan["plan_id"], vault_id=drive, model_id=None)

        send("kits", drive=drive, error="NOT_FOUND")
        assert send("list", drive=selected)["collection"]["id"] == selected
        original = snapshot(active)
        before = snapshot()
        assert send("kits", drive=drive) == []
        send("kits", drive=str(target), error="INVALID_INPUT")
        send("kits", drive=drive, key=key, error="INVALID_INPUT")
        send("verifykit", **verify, error="NOT_FOUND")
        send("verifykit", drive=drive, key=key, error="INVALID_INPUT")
        send("verifykit", **dict(verify, id="../private"), error="INVALID_INPUT")
        send("addkit", **source, to=str(active), error="INVALID_INPUT")
        send("addkit", **dict(source, folder="relative"), error="INVALID_INPUT")
        for bad in (wrong, key + " ", "not-a-key"):
            send("addkit", **dict(source, key=bad), error="IDENTITY_UNCONFIRMED")
        plan = preview()
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=kit)
        approve(preview(), error="SOURCE_RESTRICTED")
        approve(preview(), error="SOURCE_RESTRICTED", confirmation=drive)
        plan = preview()
        send("approve", hash="0" * 64, confirmation=kit, error="PLAN_CHANGED")
        approve(plan, error="PLAN_USED", confirmation=kit)
        plan = preview()
        send("kits", drive=drive)
        approve(plan, error="PLAN_USED", confirmation=kit)
        assert before == snapshot()

        plan = preview()
        member = media / "kit.tar.gz"
        member.rename(root / "previous-archive")
        member.write_bytes(b"inert")
        approve(plan, error="PLAN_CHANGED", confirmation=kit)
        assert not installed.exists()

        # A byte-identical replacement is not the directory that was reviewed.
        plan = preview()
        media.rename(root / "original")
        shutil.copytree(root / "original", media)
        approve(plan, error="PLAN_CHANGED", confirmation=kit)
        assert not installed.exists()
        plan = preview()
        target.rename(root / "detached")
        shutil.copytree(root / "detached", target)
        approve(plan, error="PLAN_CHANGED", confirmation=kit)
        send("kits", drive=drive, error="PLAN_CHANGED")
        assert not installed.exists()
        target.rename(root / "clone")
        (root / "detached").rename(target)

        # Refuse a full inventory before displaying any installation approval.
        for i in range(256):
            (recovery / f"kit-{i:064x}").mkdir()
        before = snapshot()
        send("addkit", **source, error="IDENTITY_UNCONFIRMED")
        assert before == snapshot()
        for i in range(256):
            (recovery / f"kit-{i:064x}").rmdir()
        approve(preview(), confirmation=kit)
        assert snapshot(active) == original
        assert {p.name for p in installed.iterdir()} == {"kit.sig", "kit.json", "kit.tar.gz"}
        for member in installed.iterdir():
            assert member.read_bytes() == (media / member.name).read_bytes()
            assert not member.stat().st_mode & 0o111
        before = snapshot(installed)
        approve(preview(present=True), confirmation=kit)
        assert snapshot(installed) == before
        media.rename(root / "away")
        before = snapshot()
        assert send("kits", drive=selected) == []
        assert send("kits", drive=drive) == [dict(id=kit, verified=False)]
        send("verifykit", **dict(verify, key=wrong), error="IDENTITY_UNCONFIRMED")
        proof = send("verifykit", **verify)
        assert proof["id"] == kit and proof["verified"] and not proof["qualified"]
        assert not proof["execution"] and proof["archive_bytes"] == 5
        assert proof["archive_sha256"] == sha256(b"inert").hexdigest()
        assert proof["targets"] == ["x86_64-pc-windows-msvc"] and len(proof["missing"]) == 4
        assert snapshot() == before
        assert send("rememberfit")["vault_id"] == selected
        send("cancel")
        (installed / "kit.tar.gz").write_bytes(b"other")
        before = snapshot()
        send("verifykit", **verify, error="IDENTITY_UNCONFIRMED")
        assert send("kits", drive=drive) == [dict(id=kit, verified=False)]
        assert before == snapshot()
        send("removekit", **verify, error="IDENTITY_UNCONFIRMED")
        assert before == snapshot()
        archive = installed / "kit.tar.gz"
        archive.write_bytes(b"inert")
        signer = sha256(base64.b64decode(key[8:])).hexdigest()

        def removal():
            initial = snapshot()
            plan = send("removekit", **verify)
            assert initial == snapshot()
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive
            assert plan["input"] == dict(action="remove_kit", id=kit, signer=signer)
            assert plan["kit_removal"] == dict(last=True, staged=False)
            assert plan["destination"] == "VAULT/recovery/kit-" + kit
            assert plan["offline"] and plan["permanent"] and plan["effect"] == "permanent"
            assert not any(plan[k] for k in ("network", "execution", "disclosure", "trust_change",
                                             "peak_bytes", "copy_bytes", "download_bytes"))
            assert plan["files"] == [
                dict(path=f.name, size=f.stat().st_size, sha256=sha256(f.read_bytes()).hexdigest())
                for f in sorted(installed.iterdir())
            ]
            return plan

        before = snapshot()
        send("removekit", **dict(verify, key=wrong), error="IDENTITY_UNCONFIRMED")
        send("removekit", **dict(verify, id="../private"), error="INVALID_INPUT")
        send("removekit", **verify, folder=str(installed), error="INVALID_INPUT")
        send("removekit", **dict(verify, drive=selected), error="NOT_FOUND")
        plan = removal()
        send("cancel")
        approve(plan, error="PLAN_USED", confirmation=kit)
        approve(removal(), error="SOURCE_RESTRICTED")
        approve(removal(), error="INVALID_INPUT", confirmation="0" * 64)
        plan = removal()
        send("approve", hash="0" * 64, confirmation=kit, error="PLAN_CHANGED")
        approve(plan, error="PLAN_USED", confirmation=kit)
        assert before == snapshot()

        plan = removal()
        archive.rename(root / "replaced")
        archive.write_bytes(b"inert")
        archive.chmod(0o600)
        before = snapshot()
        approve(plan, error="PLAN_CHANGED", confirmation=kit)
        assert before == snapshot()
        independent = snapshot(root / "away")
        approve(removal(), confirmation=kit)
        assert not installed.exists() and send("kits", drive=drive) == []
        assert snapshot(active) == original and snapshot(root / "away") == independent
        send("removekit", **verify, error="NOT_FOUND")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery kit preview, approval, verification, reuse, drive binding and permanent removal passed")
