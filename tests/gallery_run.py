"""Offline gallery run previews. The optional runtime fixture never executes model code."""
import argparse
from base64 import b64decode
import json
import os
from pathlib import Path
import platform
import shutil
import socket
from contextlib import ExitStack
import subprocess
import sys
import tempfile

from runtime_inventory import KEY, OTHER, sha


def private_worker(root, env, switch):
    # This private entry point must never interpret ordinary gallery input or
    # CLI arguments as authority to bind a listener or write to the profile.
    for binary in ("target/debug/rlq", "target/debug/examples/gallery"):
        command = [Path(binary).resolve(), switch]
        refused = subprocess.run(command, cwd=root, env=env, input=b'{"op":"list"}\n',
                                 capture_output=True, timeout=10)
        assert refused.returncode == 10 and not refused.stdout and not refused.stderr, (
            binary, switch, refused.returncode)
        # Even with the expected private channel, an incomplete frame or
        # malformed request must fail before the worker answers a challenge.
        for frame, status in [(b"\x00\x02{", 10), (b"\x00\x02{}", 2)]:
            parent, child = socket.socketpair()
            with parent, child:
                parent.settimeout(5)
                parent.sendall(frame)
                parent.shutdown(socket.SHUT_WR)
                refused = subprocess.run(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                         stdout=child, stderr=subprocess.PIPE, timeout=10)
                child.close()
                assert refused.returncode == status and not refused.stderr, (binary, switch, refused.returncode)
                assert not parent.recv(1)


def sizing_worker():
    policy = Path("crates/rlq-engine/src/supervision/quantizer.sb").read_text()
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp, ExitStack() as stack:
        cwd = Path(tmp)
        source = cwd / "read-control"
        controls = (source, cwd / "write-control")
        for path in controls:
            path.write_bytes(b"0" * 64)
            path.chmod(0o600)
        ipc = stack.enter_context(socket.socket(socket.AF_UNIX, socket.SOCK_STREAM))
        ipc.bind(str(cwd / "other.sock"))
        ipc.listen()
        request = bytearray()
        for family, host in [(socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")]:
            for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
                listener = stack.enter_context(socket.socket(family, kind))
                listener.bind((host, 0))
                if kind == socket.SOCK_STREAM:
                    listener.listen()
                request.extend(listener.getsockname()[1].to_bytes(2, "big"))
        for binary in ("target/debug/rlq", "target/debug/examples/gallery"):
            program = Path(binary).resolve()
            for data, expected in [(request, 73), (request[:-1], 1)]:
                result = subprocess.run(
                    ["/usr/bin/sandbox-exec", "-D", f"RLQ_PROGRAM={program}",
                     "-D", f"RLQ_INPUT={source}", "-p", policy,
                     program, "--quantizer-isolation-probe"],
                    input=bytes(data), cwd=cwd, env={"LC_ALL": "C"},
                    capture_output=True, close_fds=True, timeout=10,
                )
                assert result.returncode == expected and not result.stdout, (binary, result.returncode)
        assert all(path.read_bytes() == b"0" * 64 for path in controls)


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
    chat_supported = sys.platform == "darwin" and platform.machine() == "arm64"
    if chat_supported:
        private_worker(root, env, "--runtime-chat-worker")
        assert snapshot() == before
    if sys.platform in ("darwin", "linux"):
        for switch in ("--runtime-serving-worker", "--runtime-relay-worker"):
            private_worker(root, env, switch)
            assert snapshot() == before
    for switch, status in [("--runtime-network-probe", 1), ("--runtime-diagnostic-worker", 10)]:
        refused = subprocess.run(
            [Path("target/debug/examples/gallery").resolve(), switch],
            cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10,
        )
        assert refused.returncode == status and not refused.stdout, (refused.returncode, refused.stdout[:120])
    if sys.platform == "darwin":
        for binary in ["target/debug/rlq", "target/debug/examples/gallery"]:
            refused = subprocess.run(
                [Path(binary).resolve(), "--quantizer-isolation-probe"],
                cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=10,
            )
            assert refused.returncode == 1 and not refused.stdout, (binary, refused.returncode)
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
            if op in ("servetext", "vaultturn", "vaultchat"):
                assert "fixture-private-prompt" not in line
            if op == "runcheck" or error:
                assert str(root) not in line and "weights.bin" not in line and ".gguf" not in line
            reply = json.loads(line)
            assert "event" not in reply and reply.get("error") == error, (op, reply.get("error"), error)
            assert snapshot() == before
            return reply.get("result")

        def review(*, selected=model, port=8642, **options):
            args = ["run", selected, "--no-history", "--dry-run"]
            for field, flag in (("context", "--context"), ("key", "--verify-key"), ("version", "--engine-version")):
                if field in options:
                    args += [flag, str(options[field])]
            before = snapshot()
            expected = cli(vault, *args)
            assert snapshot() == before
            request = dict(drive=drive, model=selected, **options)
            result = send("runcheck", **request)
            response = dict(vault_id=drive, report=expected)
            assert expected["model_id"] == selected and not expected["execution"] and not expected["history"]
            if "inputs" in expected:
                inputs = expected["inputs"]
                context = inputs["context"]
                origin = f"http://127.0.0.1:{port}"
                preview = dict(model_id=selected, inputs_sha256=inputs["inputs_sha256"],
                               context=context, port=port, codex=origin + "/v1/", claude_code=origin,
                               context_warning=context < 64000, execution=False, proven=False)
                response["client_preview"] = preview
                for client in ("codex", "claude-code"):
                    serve = cli(vault, "serve", selected, "--for", client, "--context", str(context), "--dry-run")
                    assert snapshot() == before
                    assert serve["inspection"]["model_id"] == selected and serve["inspection"]["inputs"] == inputs
                    assert serve["estimated_context"] == context
                    route = serve["routing"]
                    for flag in ("context_warning", "execution", "proven"):
                        assert route[flag] is preview[flag] is result["client_preview"][flag]
                    if client == "codex":
                        setting = f'model_providers.reliquary.base_url="{preview["codex"]}"'
                        assert setting in route["arguments"]
                    else:
                        assert route["child_environment"]["ANTHROPIC_BASE_URL"] == preview["claude_code"]
                        assert route["child_environment"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"] == str(context)
            assert result == response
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
                        dict(port=9123), dict(client_preview={}),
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
        for extra in (dict(history=True), dict(confirmation="yes"), dict(plan_hash="a"*64),
                      dict(context="512"), dict(prompt="fixture-private-prompt"), dict(approval=True)):
            send("vaultchat", error="INVALID_INPUT", **dict(diagnostic, **extra))
        for op, extra in [("vaultturn", {"prompt": "fixture-private-prompt"}), ("vaultend", {})]:
            send(op, error="INVALID_INPUT", **fields, **extra, id=other, approval=True)
            send(op, error="PLAN_USED" if chat_supported else "INVALID_INPUT", **fields, **extra, id=other)
        if chat_supported:
            send("vaultchat", error="PLAN_CHANGED", **dict(diagnostic, drive=other))
        serving = dict(diagnostic, client="codex", prompt="fixture-private-prompt")
        for extra in (dict(serve=True), dict(plan_hash="a"*64), dict(port=8642),
                      dict(client="/bin/sh"), dict(challenge="a"*64), dict(prompt=" "),
                      dict(prompt="a\nb"), dict(prompt="é"*2049), dict(prompt="a\u202eb"),
                      dict(context="512"), dict(command=[]), dict(prompt=None),
                      dict(second=model), dict(second=drive), dict(second=None),
                      dict(second=[other]), dict(second=""), dict(serve_pair=True)):
            send("servetext", error="INVALID_INPUT", **dict(serving, **extra))
        send("approveserving", error="INVALID_INPUT", **fields)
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
            assert pin["capabilities"] == dict(chat=False, comparison=False, codex=False, claude_code=False)
            current = review(key=key)["runtime"]
            assert current["version"] == "v1.10.0" and not current["pinned"] and current["cache_verified"]
            assert current["qualification"] == "unqualified"
            assert not current["launch_authorized"] and not current["loader_verified"]
            # A private copy must be a fresh, separately approved review of
            # the exact target, without changing the original preflight.
            cache = dict(drive=drive, version=pin["version"], key=key, target=pin["target"], mode="copy")
            pending = send("cacheengine", **cache)
            send("cancel")
            send("approve", hash=pending["plan_hash"], confirmation=pin["signer"], error="PLAN_USED")
            assert review(context=512, key=key, version=pin["version"]) == short
            subprocess.run(["node", "--input-type=module", "-e", """
                import {runCacheSelection,runCacheRefreshMatches} from './desktop/run-check.mjs'
                import {runCachePlanMatches} from './desktop/engine-cache.mjs'
                import {readFileSync} from 'node:fs'
                import assert from 'node:assert/strict'
                const [check,fields,plan] = JSON.parse(readFileSync(0))
                const {model,signer} = fields
                const bound = runCacheSelection(check,fields,{id:model,confirmed:true})
                assert.ok(bound)
                assert.ok(runCacheRefreshMatches({check,signer},bound,false))
                assert.ok(runCachePlanMatches({plan,signer},bound))
                assert.ok(!runCachePlanMatches({plan:{...plan,copy_bytes:0,peak_bytes:0},signer},bound))
            """], input=json.dumps([dict(vault_id=drive, report=short),
                                    dict(fields, key=key, signer=pin["signer"], context=512,
                                         version=pin["version"]), pending]), text=True, check=True, timeout=10)
            diagnostic.update(inputs=short["inputs"]["inputs_sha256"], manifest=current["manifest_sha256"])
            prior = send("rememberfit")
            if chat_supported:
                send("vaultchat", error="SOURCE_RESTRICTED", **diagnostic)
                send("approve", hash=prior["plan_hash"], error="PLAN_USED")
                send("vaultturn", id=other, **fields, prompt="fixture-private-prompt", error="PLAN_USED")
                prior = send("rememberfit")
            send("diagnostic", error="SOURCE_RESTRICTED", **diagnostic)
            send("approve", hash=prior["plan_hash"], error="PLAN_USED")
            send("diagnostic", error="PLAN_CHANGED", **dict(diagnostic,drive=other))
            for client in ("codex", "claude-code"):
                ask = dict(diagnostic, client=client, prompt="fixture-private-prompt")
                prior = send("rememberfit")
                send("servetext", error="SOURCE_RESTRICTED", **ask)
                send("servetext", error="SOURCE_RESTRICTED", **ask, second=local_id)
                send("approve", hash=prior["plan_hash"], error="PLAN_USED")
                send("servetext", error="PLAN_CHANGED", **dict(ask, drive=other))
            drill = send("drill", key=key, version="v1.10.0")
            assert drill["offline"] and not drill["isolation_verified"] and not drill["capability_passes"]
            candidates = {row["model_id"]: row["runtime"] for row in drill["outcomes"] if "runtime" in row}
            assert {model, local_id} <= candidates.keys()
            for candidate in candidates.values():
                assert candidate["qualification"] == "unqualified"
                assert candidate["pinned"] and not candidate["launch_authorized"]
            trial = dict(drive=drive, key=key, version="v1.10.0")
            send("drillchat", **trial, error="SOURCE_RESTRICTED")
            send("drillchat", **trial, error="PLAN_CHANGED")
            for change in (dict(drive=other), dict(key=OTHER), dict(version="v1.9.0")):
                send("drill", key=key, version="v1.10.0")
                send("drillchat", **(trial | change), error="PLAN_CHANGED")
                send("drillchat", **trial, error="PLAN_CHANGED")
            assert review(key=key, version="v0.0.1")["status"] == "missing_runtime"
            send("runcheck", **fields, context=4097, error="INVALID_INPUT")
            send("runcheck", **fields, key=OTHER, error="IDENTITY_UNCONFIRMED")
            assert review() == base  # verification keys never persist
            local_report = review(selected=local_id, key=key)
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
            # An approved profile change must be reflected by the same live
            # worker. Neither preview may open a listener or alter the files.
            (chat / "second.gguf").unlink()
            weights.write_bytes(gguf(layers=1, limit=64000))
            chat_id = cli(vault, "add", chat, "--source", "folder-chat", "--yes")["model_id"]
            assert review(selected=chat_id, context=63999)["inputs"]["context"] == 63999
            long_context = review(selected=chat_id, context=64000)
            assert long_context["inputs"]["context"] == 64000
            cli(vault, "settings", "set", "port", "9123", "--yes")
            assert review(selected=chat_id, port=9123, context=64000) == long_context
            assert review(port=9123) == base
            cli(vault, "settings", "set", "port", "default", "--yes")
            assert review(selected=chat_id, context=512)["inputs"]["context"] == 512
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


def native_cache(root):
    from gallery_host import compile_host
    from provider_review import trial

    model, key = trial(root, pair=True)
    env = dict(os.environ, HOME=str(root), RELIQUARY_HOME=str(root / "state"), RELIQUARY_OFFLINE="1")
    compile_host(root, {})
    vault = root / "vault"
    profile = root / "state"

    def snapshot(folder):
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in folder.rglob("*")}

    originals = snapshot(vault)
    cached, = profile.glob("engine-cache-*")
    existing = snapshot(cached)
    subprocess.run([root / "preview", root, "--signed-run-cache", model, key],
                   env=env, timeout=100, check=True)
    assert snapshot(vault) == originals and snapshot(cached) == existing
    new, = set(profile.glob("engine-cache-*")) - {cached}
    original = vault / "engines/llama.cpp/v1.9.0/macos-arm64-metal"
    assert (new / "engine.json").read_bytes() == (original / "engine.json").read_bytes()
    assert all(not p.stat().st_mode & 0o111 for p in new.rglob("*") if p.is_file())
    result = subprocess.run(["target/debug/rlq", "--json", "--vault", vault, "run", model, "--dry-run",
                             "--context", "512", "--verify-key", key, "--engine-version", "v1.9.0"],
                            env=env, capture_output=True, timeout=45, check=True)
    candidate = json.loads(result.stdout)["data"]["runtime"]
    assert candidate["cache_verified"] and not candidate["cache_copy_bytes"]
    assert candidate["qualification"] == "unqualified" and not candidate["launch_authorized"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--runtime", action="store_true", help="also use the TLS loopback Hub and signed Mach-O fixtures")
    parser.add_argument("--native-cache", action="store_true", help="exercise explicit private copy and recheck in WebKit")
    args = parser.parse_args()
    if args.native_cache:
        if sys.platform != "darwin" or platform.machine() != "arm64" or args.runtime:
            parser.error("Use --native-cache alone on Apple silicon")
        with tempfile.TemporaryDirectory(prefix="run-cache-test-") as tmp:
            native_cache(Path(tmp).resolve())
        sys.exit(0)
    if sys.platform == "darwin":
        sizing_worker()
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery offline run preview, identity, consent and CLI parity passed")
    if args.runtime:
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), runtime=True)
        print("Gallery signed runtime selection and cache verification passed")
