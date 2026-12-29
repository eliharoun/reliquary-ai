"""Offline gallery run previews. The optional runtime fixture never executes model code."""
import argparse
from base64 import b64decode
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from runtime_inventory import KEY, OTHER, sha


def exercise(root, runtime=False):
    vault = root / "vault"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")

    def cli(path, *args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert result.returncode == 0, (args[:2], result.returncode, result.stdout[:240])
        return json.loads(result.stdout)["data"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    # A re-exec for the watcher probe must never enter the gallery protocol.
    # Empty, non-pipe stdin fails before any control ports can be supplied.
    before = snapshot()
    for switch, status in [("--runtime-network-probe", 1), ("--runtime-diagnostic-worker", 10)]:
        refused = subprocess.run(
            [Path("target/debug/examples/gallery").resolve(), switch],
            cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10,
        )
        assert refused.returncode == status and not refused.stdout, (refused.returncode, refused.stdout[:120])
    assert snapshot() == before

    if runtime:
        from provider_review import gguf, trial
        key, _ = trial(root, generation=True)
        drive = json.loads((vault / ".reliquary/vault.json").read_bytes())["vault_id"]
        local = root / "local-chat"
        local.mkdir()
        (local / "weights.gguf").write_bytes(gguf(elements=32))
        local_id = cli(vault, "add", local, "--source", "folder-chat", "--yes")["model_id"]
    else:
        key = KEY
        drive = cli(vault, "vault", "create", "--yes")["vault_id"]
        folder = root / "sample"
        folder.mkdir()
        (folder / "weights.bin").write_bytes(b"private fixture content")
        cli(vault, "add", folder, "--yes")
    model = cli(vault, "run", "sample", "--dry-run")["model_id"]
    other = cli(root / "Travel", "vault", "create", "--yes")["vault_id"]
    fields = dict(drive=drive, model=model)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **kwargs):
            before = snapshot()
            print(json.dumps(dict(op=op, **kwargs)), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert key not in line and OTHER not in line and "private fixture content" not in line
            if op == "runcheck" or error:
                assert str(root) not in line and "weights.bin" not in line and ".gguf" not in line
            reply = json.loads(line)
            assert "event" not in reply and reply.get("error") == error, (op, reply.get("error"), error)
            assert snapshot() == before
            return reply.get("result")

        def review(**options):
            args = ["run", model, "--no-history", "--dry-run"]
            for field, flag in (("context", "--context"), ("key", "--verify-key"), ("version", "--engine-version")):
                if field in options:
                    args += [flag, str(options[field])]
            before = snapshot()
            expected = cli(vault, *args)
            assert snapshot() == before
            request = dict(fields, **options)
            result = send("runcheck", **request)
            assert result == dict(vault_id=drive, report=expected)
            assert expected["model_id"] == model and not expected["execution"] and not expected["history"]
            if "key" in request:
                request["signer"] = sha(b64decode(request["key"].split(":")[1]))
            subprocess.run(["node", "--input-type=module", "-e", """
                import {runMatches} from './desktop/run-check.mjs'
                import {readFileSync} from 'node:fs'
                import {strictEqual} from 'node:assert'
                const [result, fields] = JSON.parse(readFileSync(0))
                strictEqual(runMatches(result, fields), true)
            """], input=json.dumps([result, request]), text=True, check=True, timeout=10)
            return expected

        send("runcheck", error="NOT_FOUND", **fields)
        assert send("list", drive=drive)["collection"]["id"] == drive
        for invalid in (dict(drive=str(vault)), dict(model="sample"), dict(model=model[:12]),
                        dict(context=0), dict(context=-1), dict(context="512"), dict(context=None),
                        dict(key=None), dict(version=None), dict(version="v1.9.0"),
                        dict(key=key, version="latest"), dict(key=key, version="v1.9.0-beta"),
                        dict(history="true"), dict(execution="true"), dict(engine="ollama"),
                        dict(prompt="hello"), dict(folder=str(vault))):
            send("runcheck", error="INVALID_INPUT", **dict(fields, **invalid))
        for bad in ("", "bad", key + " "):
            send("runcheck", error="IDENTITY_UNCONFIRMED", **fields, key=bad)
        send("runcheck", error="NOT_FOUND", drive=drive, model=other)
        send("runcheck", error="PLAN_CHANGED", drive=other, model=model)
        diagnostic = dict(fields, key=key, context=512, version="v1.10.0",
                          inputs="a"*64, manifest="b"*64)
        for extra in (dict(record=True), dict(confirmation="yes"), dict(plan_hash="a"*64),
                      dict(context="512"), dict(context=2**32), dict(challenge="a"*64)):
            send("diagnostic", error="INVALID_INPUT", **dict(diagnostic, **extra))
        send("approvediagnostic", error="INVALID_INPUT", **fields)
        plan = send("rememberfit")
        base = review()
        send("approve", hash=plan["plan_hash"], error="PLAN_USED")
        assert base["status"] == ("missing_runtime" if runtime else "archive_only")
        short = review(context=512, key=key, version="v1.9.0")
        if runtime:
            assert short["status"] == "runtime_checks_pending" and short["inputs"]["context"] == 512
            pin = short["runtime"]
            assert pin["version"] == "v1.9.0" and pin["pinned"] and not pin["cache_verified"]
            assert pin["qualification"] == "unqualified"
            current = review(key=key)["runtime"]
            assert current["version"] == "v1.10.0" and not current["pinned"] and current["cache_verified"]
            assert current["qualification"] == "unqualified"
            assert not current["launch_authorized"] and not current["loader_verified"]
            diagnostic.update(inputs=short["inputs"]["inputs_sha256"], manifest=current["manifest_sha256"])
            prior = send("rememberfit")
            send("diagnostic", error="SOURCE_RESTRICTED", **diagnostic)
            send("approve", hash=prior["plan_hash"], error="PLAN_USED")
            send("diagnostic", error="PLAN_CHANGED", **dict(diagnostic,drive=other))
            drill = send("drill", key=key, version="v1.10.0")
            assert drill["offline"] and not drill["isolation_verified"] and not drill["capability_passes"]
            candidates = {row["model_id"]: row["runtime"] for row in drill["outcomes"] if "runtime" in row}
            assert {model, local_id} <= candidates.keys()
            for candidate in candidates.values():
                assert candidate["qualification"] == "unqualified"
                assert candidate["pinned"] and not candidate["launch_authorized"]
            assert review(key=key, version="v0.0.1")["status"] == "missing_runtime"
            send("runcheck", **fields, context=4097, error="INVALID_INPUT")
            send("runcheck", **fields, key=OTHER, error="IDENTITY_UNCONFIRMED")
            assert review() == base  # verification keys never persist
            local_report = send("runcheck", drive=drive, model=local_id, key=key)["report"]
            assert local_report == cli(vault, "run", local_id, "--verify-key", key, "--no-history", "--dry-run")
            assert local_report["status"] == "runtime_checks_pending"
            assert local_report["inputs"]["inputs_sha256"] != base["inputs"]["inputs_sha256"]
            assert local_report["runtime"] == current
            assert not local_report["execution"] and not local_report["history"]
        else:
            assert short == base
            from provider_review import gguf

            chat = root / "offline-chat"
            chat.mkdir()
            weights = chat / "sample.gguf"
            weights.write_bytes(gguf())
            card = chat / "README.md"
            card.write_bytes(b"local model card")
            choice = dict(folder=str(chat), name="offline-chat")
            for bad in (None, "", True, "ready", "Chat"):
                send("save", **choice, mode=bad, error="INVALID_INPUT")
            proposed = send("save", **choice, mode="chat")
            assert proposed["input"]["kind"] == "folder-chat"
            assert not any(proposed[k] for k in ("network", "execution", "disclosure", "trust_change"))
            assert {f["path"] for f in proposed["files"]} == {"sample.gguf", "README.md"}
            send("cancel")
            send("approve", hash=proposed["plan_hash"], error="PLAN_USED")
            proposed = send("save", **choice, mode="chat")
            card.write_bytes(b"revised model card")
            send("approve", hash=proposed["plan_hash"], error="PLAN_CHANGED")
            assert len(send("list", drive=drive)["collection"]["models"]) == 1
            (chat / "second.gguf").write_bytes(gguf())
            send("save", **choice, mode="chat", error="INVALID_INPUT")
            assert send("save", **choice)["input"]["kind"] == "folder"
            send("cancel")
            cli(vault, "settings", "set", "history", "on", "--yes")
            assert cli(vault, "run", model, "--dry-run")["history"]
            assert review() == base
            original = root / "detached"
            vault.rename(original)
            shutil.copytree(original, vault)
            send("runcheck", error="PLAN_CHANGED", **fields)
            vault.rename(root / "clone")
            original.rename(vault)
            weight, = vault.glob("models/*/*/files/weights.bin")
            weight.write_bytes(b"damaged")
            send("runcheck", error="DAMAGED", **fields)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--runtime", action="store_true", help="also use the TLS loopback Hub and signed Mach-O fixtures")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery offline run preview, identity, consent and CLI parity passed")
    if args.runtime:
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), runtime=True)
        print("Gallery signed runtime selection and cache verification passed")
