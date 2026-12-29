"""Read-only gallery runtime inspection. Only --live checks public release metadata."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from runtime_inventory import KEY, OTHER, SIG, fixture, sha


def exercise(root, live):
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"))
    if not live:
        env["RELIQUARY_OFFLINE"] = "1"

    def create(path):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, "vault", "create", "--yes"],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=30,
        )
        return json.loads(result.stdout)["data"]["vault_id"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns, p.read_bytes() if p.is_file() else None)
                for p in root.rglob("*")}

    vault = root / "Travel"
    drive, active = create(vault), create(root / "Desk")
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **fields):
            before = snapshot()
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert KEY not in line and OTHER not in line
            if op in ("engines", "checkengines") or error:
                assert str(root) not in line and "cache_key" not in line
            reply = json.loads(line)
            assert "event" not in reply and reply.get("error") == error, (op, reply.get("error"), error)
            if op in ("engines", "checkengines") and not error:
                assert reply["result"]["vault_id"] == fields["drive"]
            assert before == snapshot(), op
            return reply.get("result")

        send("engines", drive=drive, error="NOT_FOUND")
        listing = send("list", drive=active)
        assert listing["collection"]["id"] == active and listing["offline"] is (not live)
        empty = send("engines", drive=drive)
        assert not empty["checked_online"] and "latest" not in empty
        assert empty["engine_versions"] == empty["pending_removals"] == empty["conversion_kits"] == []

        if live:
            # Only this explicit action in an isolated empty vault may contact GitHub.
            report = send("checkengines", drive=drive)
            assert report["checked_online"] and not report["engine_versions"]
            latest = report["latest"]
            assert latest["tag_commit_checked"] and re.fullmatch(r"[0-9a-f]{40}", latest["commit"])
            assert latest["annotation_sha"] is None or re.fullmatch(r"[0-9a-f]{40}", latest["annotation_sha"])
            for name in ("standard", "extended"):
                row = latest[name]
                assert row["complete"] == (not row["missing"]) and "candidates" not in row
            assert send("engines", drive=drive) == empty
            print(latest["tag"], latest["commit"])
        else:
            files, raw = fixture()
            target = vault / "engines" / "llama.cpp" / "v1.2.3" / "macos-arm64-metal"
            for name, (_, data) in files.items():
                path = target / "payload" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            (target / "engine.json").write_bytes(raw)
            signature = target / "engine.json.sig"
            signature.write_bytes(SIG)

            for op in ("engines", "checkengines"):
                send(op, error="INVALID_INPUT")
                send(op, drive=str(vault), error="INVALID_INPUT")
                send(op, drive=drive, folder=str(vault), error="INVALID_INPUT")
                send(op, drive=drive, release="v1.2.3", error="INVALID_INPUT")
                send(op, drive=drive, target="linux-x64-cpu", error="INVALID_INPUT")
                send(op, drive=drive, check="true", error="INVALID_INPUT")
                send(op, drive=drive, url="https://example.invalid", error="INVALID_INPUT")
                plan = send("rememberfit")
                assert plan["vault_id"] == active
                send(op, drive=drive, key=KEY, error="SOURCE_UNAVAILABLE" if op == "checkengines" else None)
                send("approve", hash=plan["plan_hash"], error="PLAN_USED")

            assert send("engines", drive=active, key=KEY) == dict(empty, vault_id=active)
            unchecked = send("engines", drive=drive)
            row, = unchecked["engine_versions"]
            assert row["version"] == "v1.2.3" and row["directories"] == [target.name]
            assert not row["verified"] and not row["inventories"]
            for key in ("", KEY + " ", "bad", OTHER):
                send("engines", drive=drive, key=key, error="IDENTITY_UNCONFIRMED")
            verified = send("engines", drive=drive, key=KEY)
            assert not verified["checked_online"] and "latest" not in verified
            entry, = verified["engine_versions"]
            item, = entry["inventories"]
            assert item["manifest_sha256"] == sha(raw) and item["files"] == 3
            assert not item["execution"] and not item["publisher_digest"] and not item["recovery_verified"]
            assert not item["cache_present"] and item["cache_peak_bytes"] > len(raw)
            assert item["static_dependencies"] == "unresolved" and "release_comparison" not in item
            assert send("engines", drive=drive) == unchecked  # no remembered verifier
            signature.write_bytes(SIG[::-1])
            send("engines", drive=drive, key=KEY, error="IDENTITY_UNCONFIRMED")
            signature.write_bytes(SIG)
            name = "bin/llama-server"
            member = target / "payload" / name
            member.write_bytes(b"changed bytes")
            send("engines", drive=drive, key=KEY, error="DAMAGED")
            member.write_bytes(files[name][1])
            stray = target.parent / "private-name"
            stray.mkdir()
            send("engines", drive=drive, error="DAMAGED")
            stray.rmdir()
            assert send("engines", drive=drive, key=KEY) == verified

            original = root / "detached"
            vault.rename(original)
            shutil.copytree(original, vault)
            for op in ("engines", "checkengines"):
                send(op, drive=drive, key=KEY, error="PLAN_CHANGED")
            assert send("engines", drive=active) == dict(empty, vault_id=active)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", help="query anonymous release metadata on an empty vault")
    live = parser.parse_args().live
    if live and os.environ.get("RELIQUARY_OFFLINE") == "1":
        parser.error("--live conflicts with offline mode")
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), live)
    print("Gallery runtime inventory checks passed")
