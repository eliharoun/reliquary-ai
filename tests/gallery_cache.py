"""Disposable gallery cache checks. Compile and sign test files but never launch them."""
from base64 import b64decode
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from runtime_inventory import OTHER, fixture, sha

VERSION = "v1.2.3"
TARGET = "macos-arm64-metal"


def signed_runtime(vault):
    """Create the compile-only Mach-O cache fixture and return its disposable public key."""
    engine = vault / "engines/llama.cpp" / VERSION / TARGET
    payload = engine / "payload"
    payload.mkdir(parents=True)
    (payload / "LICENSE").write_text("fixture")

    def compile_only(name, unit, *flags):
        subprocess.run(
            ["/usr/bin/clang", "-target", "arm64-apple-macos13.3", "-x", "c", "-",
             *(["-x", "none"] if name == "llama-server" else []), *flags, "-o", name], input=unit.encode(), cwd=payload, check=True, timeout=45,
        )
        (payload / name).chmod(0o600)

    compile_only("leaf.dylib", "int value(void){return 1;}", "-dynamiclib",
                 "-Wl,-install_name,@loader_path/leaf.dylib")
    compile_only("llama-server", "int value(void); int main(void){return value();}", "leaf.dylib")
    record = json.loads(fixture()[1])
    roles = {"llama-server": "server", "leaf.dylib": "library", "LICENSE": "notice"}
    record["files"] = [dict(path=p.name, role=roles[p.name], size=p.stat().st_size, sha256=sha(p.read_bytes()))
                       for p in sorted(payload.iterdir())]
    raw = json.dumps(record, sort_keys=True).encode()
    (engine / "engine.json").write_bytes(raw)
    # Only the verifier key and detached signature leave this helper.
    with tempfile.TemporaryDirectory() as module_cache:
        output = subprocess.check_output(["/usr/bin/swift", "-module-cache-path", module_cache, "-e", """
            import CryptoKit
            import Foundation
            let signer = Curve25519.Signing.PrivateKey()
            let bytes = FileHandle.standardInput.readDataToEndOfFile()
            print(signer.publicKey.rawRepresentation.base64EncodedString())
            print(try signer.signature(for: bytes).base64EncodedString())
        """], input=b"Reliquary-ai runtime inventory v1\n" + raw, timeout=120)
    public, signature = output.splitlines()
    (engine / "engine.json.sig").write_bytes(signature)
    return "ed25519:" + public.decode()


def exercise(root):
    home, vault, active = root / "profile", root / "Travel", root / "Desk"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(home), RELIQUARY_OFFLINE="1")

    def cli(path, *args):
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", path, *args], env=env,
            stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
        assert result.returncode == 0, (args[:2], result.returncode, result.stdout[:240])
        return json.loads(result.stdout)["data"]

    def snapshot(path=root):
        return {p: (p.lstat().st_mtime_ns, p.lstat().st_ino) for p in path.rglob("*")}

    drive, selected = (cli(path, "vault", "create", "--yes")["vault_id"] for path in (vault, active))
    public = signed_runtime(vault)
    signer = sha(b64decode(public.split(":")[1]))
    inputs = vault / "engines/llama.cpp" / VERSION / TARGET
    fields = dict(drive=drive, version=VERSION, target=TARGET, key=public)
    with subprocess.Popen(
        ["target/debug/examples/gallery"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        def send(op, error=None, **kwargs):
            print(json.dumps(dict(op=op, **kwargs)), file=worker.stdin, flush=True)
            while True:
                line = worker.stdout.readline()
                assert public not in line and OTHER not in line
                if op != "list":
                    assert str(root) not in line
                reply = json.loads(line)
                if "event" in reply:
                    assert op == "approve"
                    continue
                assert reply.get("error") == error, (op, kwargs.get("mode"), reply.get("error"), error)
                return reply.get("result")

        def preview(mode):
            before = snapshot()
            plan = send("cacheengine", mode=mode, **fields)
            clear, finish = mode != "copy", mode == "finish"
            terminal = cli(vault, "engines", "clear-cache" if clear else "cache", VERSION, TARGET,
                           "--verify-key", public, "--dry-run", *(["--finish-removal"] if finish else []))
            assert snapshot() == before
            assert plan["caller"] == "desktop" and plan["vault_id"] == drive and plan["offline"]
            for name in ("files", "destination", "input", "effect", "peak_bytes", "copy_bytes", "permanent"):
                assert plan[name] == terminal[name], (mode, name)
            assert not any(plan[k] for k in ("execution", "network", "disclosure", "trust_change"))
            assert plan["permanent"] == clear and plan["effect"] == ("permanent" if clear else "costly")
            expected = dict(action="cache_engine", version=VERSION, target=TARGET,
                            signer=signer, clear=clear, initialize=False)
            if finish:
                expected["finish_removal"] = True
            assert plan["input"] == expected
            args = dict(drive=drive, version=VERSION, target=TARGET, signer=signer, mode=mode)
            subprocess.run(["node", "--input-type=module", "-e", """
                import {engineCacheMatches} from './desktop/engine-cache.mjs'
                import {readFileSync} from 'node:fs'
                import {strictEqual} from 'node:assert'
                const [plan, fields] = JSON.parse(readFileSync(0))
                strictEqual(engineCacheMatches(plan, fields), true)
            """], input=json.dumps([plan, args]), text=True, check=True, timeout=10)
            return plan

        def approve(plan, error=None, **kwargs):
            typed = plan["plan_id"] if plan["permanent"] else signer
            if not error:
                kwargs["confirmation"] = typed
            result = send("approve", hash=plan["plan_hash"], error=error, **kwargs)
            send("approve", hash=plan["plan_hash"], confirmation=typed, error="PLAN_USED")
            if not error:
                assert result == dict(vault_id=drive, operation_id=plan["plan_id"], model_id=None)

        send("cacheengine", mode="copy", error="NOT_FOUND", **fields)
        assert send("list", drive=selected)["collection"]["id"] == selected
        before = snapshot()
        send("cacheengine", error="INVALID_INPUT", **fields)
        for change in (dict(mode="CLEAR"), dict(mode=""), dict(version="latest"), dict(target="../"),
                       dict(folder=str(home)), dict(clear="true"), dict(finish_removal="true"),
                       dict(confirmation=signer), dict(drive=str(vault))):
            send("cacheengine", error="INVALID_INPUT", **(dict(fields, mode="copy") | change))
        for key in (OTHER, public + " ", "bad"):
            send("cacheengine", mode="copy", error="IDENTITY_UNCONFIRMED", **dict(fields, key=key))
        for mode in ("clear", "finish"):
            send("cacheengine", mode=mode, error="NOT_FOUND", **fields)
        plan = preview("copy")
        assert plan["peak_bytes"] >= plan["copy_bytes"] > 0
        assert plan["copy_bytes"] == sum(p.stat().st_size for p in inputs.rglob("*") if p.is_file())
        assert plan["destination"].startswith("RELIQUARY_HOME/engine-cache-")
        cache = home / plan["destination"].split("/")[-1]
        pending = home / (".removing-" + cache.name)
        send("cancel")
        approve(plan, error="PLAN_USED")
        approve(preview("copy"), error="SOURCE_RESTRICTED")
        approve(preview("copy"), error="SOURCE_RESTRICTED", confirmation=plan["plan_id"])
        assert before == snapshot()

        def replace(path):
            replacement = root / "replacement"
            shutil.copyfile(path, replacement)
            replacement.chmod(0o600)
            replacement.replace(path)

        plan = preview("copy")
        replace(inputs / "engine.json.sig")
        approve(plan, error="PLAN_CHANGED", confirmation=signer)
        assert not cache.exists()
        original = snapshot(vault), snapshot(active)
        approve(preview("copy"))
        assert not list(home.glob(".engine-*.partial"))
        assert all((p.stat().st_mode & 0o077) == 0 for p in [cache, *cache.rglob("*")])
        for item in plan["files"]:
            path = cache / item["path"]
            assert not path.stat().st_mode & 0o111
            assert path.read_bytes() == (inputs / item["path"]).read_bytes()
            assert sha(path.read_bytes()) == item["sha256"]
        cached = snapshot(cache)
        reuse = preview("copy")
        assert reuse["copy_bytes"] == reuse["peak_bytes"] == 0
        approve(reuse)
        assert cached == snapshot(cache)
        review = preview("clear")
        assert review["files"] == plan["files"]
        approve(review, error="SOURCE_RESTRICTED")
        approve(preview("clear"), error="INVALID_INPUT", confirmation=review["plan_id"])
        review = preview("clear")
        replace(cache / "payload/LICENSE")
        approve(review, error="PLAN_CHANGED", confirmation=review["plan_id"])
        marker = home / "engine-cache-other"
        marker.write_bytes(b"unrelated")
        approve(preview("clear"))
        assert not cache.exists() and not pending.exists()

        # Retire as the real writer does, then simulate stopping at each unlink boundary.
        for count in (0, 1, len(plan["files"])):
            approve(preview("copy"))
            cache.rename(pending)
            if count == 1:
                held = root / "held"
                (pending / "engine.json.sig").rename(held)
                send("cacheengine", mode="finish", error="DAMAGED", **fields)
                held.rename(pending / "engine.json.sig")
            for entry in plan["files"][:count]:
                (pending / entry["path"]).unlink()
            if count == len(plan["files"]):
                (pending / "payload").rmdir()
            review = preview("finish")
            assert review["files"] == plan["files"][count:]
            assert review["destination"] == "RELIQUARY_HOME/" + pending.name
            approve(review, error="INVALID_INPUT", confirmation=signer)
            review = preview("finish")
            unexpected = pending / "unexpected"
            unexpected.write_bytes(b"keep")
            approve(review, error="DAMAGED", confirmation=review["plan_id"])
            assert unexpected.read_bytes() == b"keep"
            unexpected.unlink()
            # A new verified cache can coexist with a retired one.
            approve(preview("copy"))
            current = snapshot(cache)
            approve(preview("finish"))
            assert not pending.exists() and snapshot(cache) == current
            send("cacheengine", mode="finish", error="NOT_FOUND", **fields)
            approve(preview("clear"))
        assert original == (snapshot(vault), snapshot(active)) and marker.read_bytes() == b"unrelated"
        assert send("rememberfit")["vault_id"] == selected
        send("cancel")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0

    # Exercise the CLI's permanent approval path as well as its preview
    # when only the retired root directory is left.
    args = (VERSION, TARGET, "--verify-key", public)
    cli(vault, "engines", "cache", *args, "--yes")
    cache.rename(pending)
    for item in plan["files"]:
        (pending / item["path"]).unlink()
    (pending / "payload").rmdir()
    finish = ("engines", "clear-cache", *args, "--finish-removal")
    empty = cli(vault, *finish, "--dry-run")
    assert empty["files"] == [] and empty["permanent"]
    saved = root / "empty.json"
    saved.write_text(json.dumps(empty))
    result = cli(vault, "--apply-plan", saved, "--yes", "--permanently", *finish)
    assert result["operation_id"] == empty["plan_id"] and not pending.exists()
    assert original == (snapshot(vault), snapshot(active)) and marker.read_bytes() == b"unrelated"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery offline cache copy, reuse, approval, clear and interrupted cleanup passed")
