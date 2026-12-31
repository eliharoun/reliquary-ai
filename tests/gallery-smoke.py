"""Compile and drive the actual macOS window against a small disposable library or a 108-model demo."""

from hashlib import sha256
from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile

# Keep both CLI spellings usable on case-insensitive macOS volumes.
launcher = Path("desktop/run").read_text().casefold().split()
assert "target/debug/reliquary" not in launcher
chat_only = sys.argv[2:] == ["--chat-only"]
loaded_only = sys.argv[2:] == ["--loaded-only"]
if (chat_only or loaded_only) and (not __debug__ or "RLQ_FIXTURE_PORT" in os.environ):
    raise SystemExit("The native provider trial requires assertions and the normal HTTPS worker")
output = Path(sys.argv[1]).resolve()
output.mkdir(exist_ok=False)
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    env = {**os.environ, "RELIQUARY_HOME": str(root / "home")}
    if chat_only:
        env["RLQ_CHAT_SMOKE"] = "1"
    if loaded_only:
        env["RLQ_LOADED_SMOKE"] = "1"
    if len(sys.argv) == 3 and not (chat_only or loaded_only):
        demo = Path(sys.argv[2]).resolve(strict=True)
        if (
            not demo.name.startswith("Reliquary-Gallery-")
            or not (demo / "Samples" / "silver-pine").is_dir()
        ):
            raise ValueError("Expected a gallery-demo.py fixture")
        env["RELIQUARY_HOME"] = str(demo / "profile")
        picker = []
    else:
        # Reuse the same protocol, keeping the UI fixture entirely separate.
        import json

        worker = subprocess.Popen(
            ["target/debug/examples/gallery"],
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )

        def send(op, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                reply = json.loads(worker.stdout.readline())
                if "event" not in reply:
                    assert "result" in reply, (op, reply.get("error"))
                    return reply["result"]

        def apply(op, **fields):
            plan = send(op, **fields)
            send("approve", hash=plan["plan_hash"])

        apply("create", folder=str(root), name="Travel")
        finder = root / "Travel" / ".DS_Store"
        finder.write_bytes(b"Finder metadata")
        finder.chmod(0o644)
        send("list")
        for name in ("cedar", "dune", "luna", "estuary"):
            source = root / name
            source.mkdir()
            (source / "weights.bin").write_bytes(name.encode() * 1024)
            apply("save", folder=str(source), name=name)
        worker.stdin.close()
        assert worker.wait() == 0
        (luna,) = (
            file
            for file in (root / "Travel").rglob("weights.bin")
            if file.read_bytes() == b"luna" * 1024
        )
        # Online planning checks each saved file. Only the recovery flow needs damage.
        if "RLQ_FIXTURE_PORT" not in env:
            luna.write_bytes(b"luna" * 1023)
        chosen = root / "Silver Pine"
        chosen.mkdir()
        (chosen / "weights.bin").write_bytes(b"local smoke test")
        if "RLQ_FIXTURE_PORT" in env:
            from shrink import gguf
            from https_gate import REPO, REV

            payload = b"desktop source"
            (root / "example.toml").write_text(f"""
format = 1
name = "Local trial"
description = "Sample archive"
[[models]]
source = "huggingface"
repo = "{REPO}"
revision = "{REV}"
variant = "archive"
files = [{{ path = "file.bin", size = {len(payload)}, sha256 = "{sha256(payload).hexdigest()}" }}]
""")

            chosen = root / "Local"
            repo = chosen / "publisher" / "native-sample"
            repo.mkdir(parents=True)
            (repo / "model.gguf").write_bytes(gguf("sample", attention=True))
        else:
            tasks = root / "private-example.yaml"
            content = b"""name: Offline
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: names
    prompt: "comparison-private-sentinel"
    checks: [{valid_json: true}]
"""
            tasks.write_bytes(content)
            if "RLQ_JOB_SMOKE" in env:
                from delegation import client, approve, wait_for_worker_exit

                source = root / "job-source"
                source.mkdir()
                (source / "note").write_bytes(b"agent fixture")
                job_env = dict(HOME=str(root), RELIQUARY_HOME=str(root / "home"),
                               RELIQUARY_OFFLINE="1", NO_COLOR="1")
                with client(job_env, root / "Travel", "--level", "save",
                            "--add-from", source) as (call, _):
                    plan = call("plan_add", {})["plan_id"]
                    call("request_approval", dict(plan_id=plan))
                    approve(job_env, plan, plan, 0)
                    job = call("apply_plan", dict(plan_id=plan))
                    assert call("cancel_job", job)["state"] == "cancelled"
                    wait_for_worker_exit(root / "home", plan)
            history = root / "home" / "chat-history"
            history.mkdir(mode=0o700)
            saved = history / "chat-019246fc-8dd0-7a40-8c0e-b878580cd080.json"
            saved.write_bytes(b'{"version":1,"turns":[["question","private sentinel"]]}')
            saved.chmod(0o600)
            config = root / "home" / "config.toml"
            original = config.read_bytes() if config.exists() else b""
            original = b"# Keep this local comment.\n" + original
            config.write_bytes(original)
            config.chmod(0o600)
            unknown = root / "Travel/.reliquary/staging/01901234-1234-7123-8000-123456789abc"
            unknown.mkdir(mode=0o700)
            marker = unknown / "index.bin"
            marker.write_bytes(b"unverified")
            marker.chmod(0o600)
            if "RLQ_JOB_SMOKE" in env:
                with client(job_env, root / "Travel", "--level", "save",
                            "--add-from", source) as (call, _):
                    pending = call("plan_add", {})["plan_id"]
                    call("request_approval", dict(plan_id=pending))
                    env["RLQ_PENDING_ID"] = pending
        picker = [str(chosen)]
        from helper_fixture import make_fixture
        evaluation = root / "private-helper-evaluation"
        observer, digest = make_fixture(evaluation)
        env.update(RLQ_TEST_OBSERVER=observer, RLQ_TEST_DIGEST=digest,
                   RLQ_TEST_EVALUATION=str(evaluation))
    from gallery_host import compile_host
    compile_host(root, env)
    if picker and "RLQ_FIXTURE_PORT" not in env:
        from gallery_finish import cli, environment

        from provider_review import gguf

        local_chat = root / "chat-import"
        local_chat.mkdir()
        cli(local_chat, "vault", "create", "--yes")
        source = local_chat / "local-chat"
        source.mkdir()
        originals = {"model.gguf": gguf(), "LICENSE": b"test licence"}
        for name, data in originals.items():
            (source / name).write_bytes(data)
        broken = local_chat / "incomplete"
        broken.mkdir()
        (broken / "broken.gguf").write_bytes(b"GGUF")
        subprocess.run(
            [str(root / "preview"), str(output), "--chat-import", str(broken), str(source)],
            env={**env, **environment(local_chat)}, timeout=90, check=True,
        )
        sealed, = (local_chat / "vault/models").glob("*/*/model.json")
        manifest = json.loads(sealed.read_bytes())
        assert manifest["name"] == "edited-chat"
        assert manifest["source"]["kind"] == "folder" and manifest["variant"]["purpose"] == "ready"
        assert manifest["capabilities"]["chat"] == "unknown"
        for name, data in originals.items():
            assert (source / name).read_bytes() == (sealed.parent / "files" / name).read_bytes() == data
        report = cli(local_chat, "run", manifest["id"], "--dry-run")
        assert report["status"] == "missing_runtime" and not report["execution"] and not report["history"]

        # Compare disposable provider files without running a service. The LM
        # Studio copy has a different digest despite an identical filename.
        lm_root = local_chat / "lm-library"
        lm_model = lm_root / "publisher" / "trial"
        lm_model.mkdir(parents=True)
        (lm_model / "model.gguf").write_bytes(gguf(elements=16))
        ollama_root = local_chat / "ollama-library"
        from gallery_provider import write_ollama
        write_ollama(ollama_root, originals["model.gguf"])

        def provider_snapshot():
            return {path: (path.lstat().st_ino, path.lstat().st_mtime_ns)
                    for path in local_chat.rglob("*")}

        before_providers = provider_snapshot()
        subprocess.run(
            [str(root / "preview"), str(output), "--providers", str(ollama_root), str(lm_root)],
            env={**env, **environment(local_chat)}, timeout=90, check=True,
        )
        assert provider_snapshot() == before_providers

        if env.get("RLQ_OLLAMA_REVIEW_SMOKE") == "1":
            if env.get("RELIQUARY_OFFLINE") == "1":
                raise ValueError("Ollama import review conflicts with offline mode")
            import select
            import socket

            store = local_chat / "review-only-store"
            store.mkdir(mode=0o700)
            (store / "blobs").mkdir(mode=0o700)
            (store / "manifests").mkdir(mode=0o700)
            review_env = {**env, **environment(local_chat)}
            review_env.pop("RELIQUARY_OFFLINE")
            review_env.pop("RLQ_FIXTURE_OLLAMA", None)
            before_review = provider_snapshot()
            # Reserve the port before opening the window. Never connect to a
            # running provider, and never accept a request or serve a response.
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as guard:
                guard.bind(("127.0.0.1", 11434))
                guard.listen(1)
                subprocess.run(
                    [str(root / "preview"), str(output), "--ollama-review", str(store),
                     manifest["id"], sha256(originals["model.gguf"]).hexdigest()],
                    env=review_env, timeout=90, check=True,
                )
                # Reuse only local read-only previews, never a live approval.
                # The real process exits before any synthetic receipt is prepared.
                replay = []
                with subprocess.Popen(
                    ["target/debug/examples/gallery"], env=review_env, text=True,
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                ) as local:
                    def capture(op, **fields):
                        if op not in {"list", "providercheck", "cancel", "ollamaimport"}:
                            raise ValueError("Expected a local preview")
                        request = dict(op=op, **fields)
                        print(json.dumps(request), file=local.stdin, flush=True)
                        result = json.loads(local.stdout.readline())["result"]
                        replay.append((request, result))
                        return result

                    binding = dict(drive=capture("list")["collection"]["id"], model=manifest["id"])
                    query = dict(**binding, engine="ollama", mode="copy", context=512)
                    estimate = capture("providercheck", **query)
                    capture("cancel")  # native folder selection
                    plan = capture("ollamaimport", folder=str(store), context=query["context"], **binding)
                    assert plan["input"]["context"] == estimate["report"]["inputs"]["context"] == 512
                    local.stdin.close()
                    assert local.wait(timeout=10) == 0

                plan["plan_hash"] = "0" * 64
                tag = f'reliquary/{plan["plan_id"]}'
                address = "127.0.0.1:11434"
                receipt = dict(operation_id=plan["plan_id"], vault_id=binding["drive"],
                               model_id=binding["model"], ollama_tag=tag, continuation=True)
                estimate_copy = json.loads(json.dumps(estimate))
                estimate_copy["report"]["provider"].update(weight_match=True, weight_copy_bytes=0)
                estimate_copy.update(index="0", inquiry=dict(
                    id="0193a000-1111-7000-8000-1111ccdd1234", address=address))
                replay.extend([
                    (dict(op="approve", hash=plan["plan_hash"], confirmation=address), receipt),
                    (dict(op="providercheck", index="0", **query), estimate_copy),
                    (dict(op="cancel"), True),
                ])
                transcript = root / "receipt.json"
                transcript.write_text(json.dumps([(op, dict(result=result)) for op, result in replay]))
                subprocess.run(
                    [str(root / "preview"), str(output), "--ollama-receipt", str(store),
                     manifest["id"], sys.executable, str(transcript)],
                    env=review_env, timeout=90, check=True,
                )
                # Expiry while reviewing memory must retire the selection once.
                # The transcript rejects any implicit rediscovery or service retry.
                expired = [(op, dict(result=result)) for op, result in replay[:-1]]
                expired.extend([
                    (dict(op="ollamamemory", **binding, id=estimate_copy["inquiry"]["id"],
                          action="load", confirmation="LOAD " + address), dict(error="PLAN_EXPIRED")),
                    (dict(op="cancel"), dict(result=None)),
                ])
                transcript.write_text(json.dumps(expired))
                subprocess.run(
                    [str(root / "preview"), str(output), "--ollama-receipt", str(store),
                     manifest["id"], sys.executable, str(transcript)],
                    env=dict(review_env, RLQ_EXPIRED_TRIAL="1"), timeout=90, check=True,
                )
                for outcome in ("match", "unknown"):
                    fields = dict(**binding, attempt=plan["plan_id"])
                    responses = [(op, dict(result=result)) for op, result in replay[:4]]
                    responses.extend([
                        (replay[4][0], dict(error="CANCELLED", recoverable=True)),
                        (dict(op="ollamarecover", folder=str(store), **fields),
                         dict(result=dict(matched=True, **fields)) if outcome == "match" else dict(error="PLAN_CHANGED")),
                    ])
                    transcript.write_text(json.dumps(responses))
                    subprocess.run(
                        [str(root / "preview"), str(output), "--ollama-receipt", str(store),
                         manifest["id"], sys.executable, str(transcript)],
                        env=dict(review_env, RLQ_RECOVERY_TRIAL=outcome), timeout=90, check=True,
                    )
                assert not select.select([guard], [], [], 0)[0], "Unexpected Ollama connection"
            assert provider_snapshot() == before_review
            assert not any((store / "blobs").iterdir())

        if env.get("RLQ_MEMORY_SMOKE") == "1":
            if env.get("RELIQUARY_OFFLINE") == "1":
                raise ValueError("Loopback memory checks conflict with offline mode")
            from gallery_loaded import write_loaded_ollama
            from gallery_memory import memory_server

            memory_store = local_chat / "synthetic-memory"
            memory_store.mkdir(mode=0o700)
            row = write_loaded_ollama(memory_store, manifest["id"], originals["model.gguf"], context=512)
            memory_env = {**env, **environment(local_chat)}
            memory_env.pop("RELIQUARY_OFFLINE")
            memory_env.pop("RLQ_FIXTURE_OLLAMA", None)
            estimate_id = None
            if env.get("RLQ_GALLERY_CACHED_ASK") == "1":
                from gallery_cached_ask import create_pending
                pending = root / "pending-estimate"
                pending.mkdir(mode=0o700)
                estimate_id = create_pending(pending, local_chat / "local", local_chat / "vault")
                memory_env["RLQ_TEST_ESTIMATE_ID"] = estimate_id
            before_memory = provider_snapshot()
            # Start the window only after the disposable listener owns the port.
            with memory_server(row, chat=True) as server:
                assert not server.loaded
                server.answers.extend([dict(action="list_models", input={})] * 7)
                server.answers.append(dict(answer="<b>only text</b>"))

                # Queue the final structured response only after the two
                # independently approved chat turns have been received.
                def after_chat():
                    if len(server.chats) == 2:
                        server.during = None
                        server.answers.append(dict(answer="Separate answer"))
                        if estimate_id:
                            server.answers.extend([dict(action="plan_save", input=dict(repo="synthetic/input")),
                                                   dict(answer="Estimate checked")])

                server.during = after_chat
                subprocess.run(
                    [str(root / "preview"), str(output), "--ollama-memory", str(memory_store), manifest["id"]],
                    env=memory_env, timeout=90, check=True,
                )
            assert not server.loaded
            assert set(server.calls) == {"/api/version", "/api/tags", "/api/ps", "/api/generate", "/api/chat"}
            # The first GET's load review was cancelled. Only the second,
            # separately approved load may start preflight and change residency.
            assert server.calls[:6] == ["/api/ps", "/api/ps", "/api/version", "/api/tags",
                                        "/api/ps", "/api/generate"], server.calls
            assert [path for path in server.calls if path in {"/api/chat", "/api/generate"}] == [
                "/api/generate", *(["/api/chat"] * (13 if estimate_id else 11)), "/api/generate",
            ]
            # Between the last chat and the question, allow only the chat's
            # post-check and the new Ask's pre-check. End and preview are local.
            indices = [i for i, path in enumerate(server.calls) if path == "/api/chat"]
            previous, final = indices[9:11]
            if estimate_id:
                assert server.calls[final + 1:indices[11]] == ["/api/version", "/api/tags", "/api/ps"] * 2
                assert not server.answers
                for body in server.asks[-2:]:
                    raw = json.dumps(body)
                    assert all(item not in raw for item in (estimate_id, str(root), "file.bin", "Separate sample"))
                    turn = json.loads(body["messages"][1]["content"])
                    assert [tool["action"] for tool in turn["permitted"]] == ["plan_save"]
                    assert turn["request"] == "What was the download estimate?"
                step, = turn["observations"]
                assert step["action"] == "plan_save"
                result = json.loads(step["result"])
                assert result["cached"] and result["preview_only"] and result["requires_approval"]
                assert result["repo"] == "synthetic/input" and result["revision"] == "1"*40
            assert server.calls[previous + 1:final] == ["/api/version", "/api/tags", "/api/ps"] * 2
            *limited, first, second, separate = [
                json.loads(body["messages"][1]["content"]) for body in server.asks[:9]
            ]
            assert separate["request"] == "Separate sample"
            assert separate["permitted"] == separate["observations"] == []
            assert len(server.asks[8]["messages"]) == 2
            assert all(previous not in json.dumps(server.asks[8]) for previous in (
                "never send this draft", "synthetic memory test", "fresh question", "Synthetic reply",
            ))
            assert [len(step["observations"]) for step in limited] == list(range(6))
            assert all(step["request"] == "List saved models" for step in limited)
            assert not first["observations"] and first["request"] == "another question"
            assert all([tool["action"] for tool in turn["permitted"]] == ["list_models"] for turn in (first, second))
            check, = second["observations"]
            assert check["action"] == "list_models" and manifest["id"] in check["result"]
            assert server.chats == [
                dict(model=row["model"], stream=True, options=dict(num_ctx=512),
                     messages=[dict(role="user", content=prompt)])
                for prompt in ("synthetic memory test", "fresh question")
            ]
            assert server.posts == [
                dict(model=row["model"], stream=False, keep_alive="5m", options=dict(num_ctx=512)),
                dict(model=row["model"], stream=False, keep_alive=0),
            ]
            assert provider_snapshot() == before_memory

        if env.get("RLQ_CHAT_SMOKE") == "1":
            if env.get("RELIQUARY_OFFLINE") == "1":
                raise ValueError("Loopback chat checks conflict with offline mode")
            from gallery_chat import chat_server
            from gallery_loaded import write_loaded_ollama

            chat_store = local_chat / "synthetic-ollama"
            chat_store.mkdir(mode=0o700)
            row = write_loaded_ollama(chat_store, manifest["id"], originals["model.gguf"], context=512)
            chat_env = {**env, **environment(local_chat)}
            chat_env.pop("RELIQUARY_OFFLINE")
            chat_env.pop("RLQ_FIXTURE_OLLAMA", None)
            before_chat = provider_snapshot()
            # The fixed port must belong to this fixture before we open the window.
            # No real provider, user prompts, import, or model execution.
            with chat_server(row) as server:
                server.mode = "native"
                server.stall_second = True
                server.stall_marker = root / "chat-stalled"
                subprocess.run(
                    [str(root / "preview"), str(output), "--ollama-chat", str(chat_store), manifest["id"]],
                    env=chat_env, timeout=90, check=True,
                )
                assert server.started.is_set() and not server.resume.is_set()
            messages = [dict(role="user", content="<i>hello</i>")]

            def expected_turns(items):
                return dict(model=row["model"], stream=True, options=dict(num_ctx=512), messages=items)

            assert server.chats == [
                expected_turns(messages),
                expected_turns(messages + [
                    dict(role="assistant", content="<b>sample</b> ✨ reply"),
                    dict(role="user", content="second test"),
                ]),
            ]
            assert provider_snapshot() == before_chat
            if chat_only:
                print("Native chat import, provider comparison and stalled-turn cancellation passed")
                sys.exit(0)

        if env.get("RLQ_LOADED_SMOKE") == "1":
            if env.get("RELIQUARY_OFFLINE") == "1":
                raise ValueError("Loopback inventory checks conflict with offline mode")
            from gallery_loaded import inventory_server, lm_row, LM_ASK_SUPPORTED, LM_CHAT

            (lm_model / "model.gguf").write_bytes(originals["model.gguf"])
            lm_model.chmod(0o700)
            before_inquiry = provider_snapshot()
            inquiry_env = {**env, **environment(local_chat)}
            inquiry_env.pop("RELIQUARY_OFFLINE")
            for operation, selected in (("--provider-loaded", lm_root), ("--provider-direct", lm_model)):
                # Never launch the client if a real service owns the fixed port.
                with inventory_server("lmstudio", lm_row(lm_model, context=4096),
                                      lm_ask=LM_ASK_SUPPORTED) as server:
                    if LM_ASK_SUPPORTED:
                        server.answers.append({"answer": "Sample answer"})
                        stalls = [root / f"{operation}-stall-{n}" for n in (1, 2)]
                        server.answers.extend(stalls)
                    subprocess.run(
                        [str(root / "preview"), str(output), operation, str(selected), manifest["id"]],
                        env=inquiry_env, timeout=90, check=True,
                    )
                    if LM_ASK_SUPPORTED:
                        assert server.disconnected == set(stalls)
                expected = ["/api/v1/models"] * 2
                if LM_ASK_SUPPORTED:
                    expected += ["/api/v1/models", LM_CHAT, "/api/v1/models"]
                    expected += ["/api/v1/models", LM_CHAT] * 2
                    assert len(server.asks) == 3 and not server.answers
                    for body in server.asks:
                        turn = json.loads(body["messages"][1]["content"])
                        assert turn == dict(request="Sample question", permitted=[], observations=[])
                assert server.calls == expected, server.calls
                assert provider_snapshot() == before_inquiry

            if loaded_only:
                print("Native LM Studio context adjustment, fresh inquiry and confirmation passed")
                sys.exit(0)

        if "RLQ_RUN_SMOKE" in env:
            from provider_review import trial

            sample = root / "signed-run"
            sample.mkdir()
            expected_id, public_key = trial(sample, pair=True)
            offline = {**env, "RELIQUARY_HOME": str(sample / "state"), "RELIQUARY_OFFLINE": "1"}
            report = subprocess.check_output(
                ["target/debug/rlq", "--json", "--vault", sample / "vault", "run", "sample", "--dry-run"],
                env=offline, timeout=45,
            )
            model_id = json.loads(report)["data"]["model_id"]
            assert model_id == expected_id
            subprocess.run(
                [str(root / "preview"), str(output), "--signed-run", model_id, public_key],
                env=offline, timeout=60, check=True,
            )

        if "RLQ_FINISH_SMOKE" in env:
            from gallery_finish import interrupted, moves_binary

            moves = moves_binary()
            for phase in ("delete-retired", "delete-finished"):
                fixture = root / phase
                fixture.mkdir()
                drive, model, stage = interrupted(fixture, moves, phase=phase)
                subprocess.run(
                    [str(root / "preview"), str(output), "--finish", model, phase],
                    env={**env, **environment(fixture)}, timeout=60, check=True,
                )
                assert not stage.exists()
                assert (fixture / "sample/weights.bin").read_bytes() == b"private-sentinel"
                state = json.loads((fixture / "local/drives.json").read_bytes())
                assert not state.get("model_removals")
                assert state["history"][-1][1:] == ["trash.finish", drive]

        fixture = root / "tails"
        fixture.mkdir()
        source = fixture / "sample"
        source.mkdir()
        parent = fixture / "exports"
        parent.mkdir(mode=0o700)
        originals = {"weights.bin": b"signed prefix" * 1024, "empty": b""}
        for name, data in originals.items():
            (source / name).write_bytes(data)
        drive = cli(fixture, "vault", "create", "--yes")["vault_id"]
        model = cli(fixture, "add", source, "--yes")["model_id"]
        archive, = (fixture / "vault/models/sample").iterdir()
        tails = {"files/weights.bin": b"private-sentinel", "files/empty": bytes(range(17))}
        rows = []
        for name, extra in tails.items():
            with (archive / name).open("ab") as file:
                file.write(extra)
            rows.append(dict(path=name, size=len(extra), sha256=sha256(extra).hexdigest()))
        subprocess.run(
            [str(root / "preview"), str(output), "--tails", model, str(parent), json.dumps(rows)],
            env={**env, **environment(fixture)}, timeout=60, check=True,
        )
        exported, = parent.iterdir()
        assert exported == parent / f"extra-{model}"
        manifest = json.loads((exported / "tails.json").read_bytes())
        assert len(manifest) == len(tails) and {row["path"] for row in manifest} == set(tails)
        assert {item.name for item in exported.iterdir()} == {
            "tails.json", "tail-000001.bin", "tail-000002.bin",
        }
        for row in manifest:
            extra = tails[row["path"]]
            assert row["offset"] == len(originals[Path(row["path"]).name])
            assert row["size"] == len(extra) and row["sha256"] == sha256(extra).hexdigest()
            blob = exported / row["file"]
            assert blob.parent == exported and blob.stat().st_mode & 0o177 == 0
            assert blob.read_bytes() == extra
        for name, data in originals.items():
            assert (archive / "files" / name).read_bytes() == (source / name).read_bytes() == data
        assert cli(fixture, "check", model, "--no-repair")["intact"]
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        assert [(action, vault) for _, action, vault in log if action.endswith("-tails")] == [
            ("recovery.export-tails", drive), ("recovery.discard-tails", drive),
        ]

        def originals_snapshot(*trees):
            return {
                path: (path.stat().st_mtime_ns, path.stat().st_mode,
                       sha256(path.read_bytes()).digest() if path.is_file() else None)
                for tree in trees for path in tree.rglob("*")
            }

        from runtime_inventory import KEY, SIG, fixture as signed_runtime

        before_run = originals_snapshot(fixture)
        preview = cli(fixture, "run", model, "--dry-run")
        assert preview["status"] == "archive_only" and not preview["history"] and not preview["execution"]
        subprocess.run(
            [str(root / "preview"), str(output), "--run-check", model, KEY],
            env={**env, **environment(fixture)}, timeout=60, check=True,
        )
        assert originals_snapshot(fixture) == before_run

        fixture = root / "rescue"
        fixture.mkdir()
        drives = {
            name: cli(fixture, "vault", "create", "--yes", drive=name)["vault_id"]
            for name in ("a", "b", "c", "d")
        }
        cli(fixture, "settings", "set", "default-vault", "current", "--yes", drive="a")
        source = fixture / "sample"
        source.mkdir()
        block = 65536
        payload = b"".join(bytes([i + 1]) * block for i in range(32))
        (source / "weights").write_bytes(payload)
        model = cli(fixture, "add", source, "--yes", drive="a")["model_id"]
        for name in ("b", "c"):
            cli(fixture, "copy", fixture / name, "--model", model, "--yes", drive="a")
        # Each donor supplies a different missing block. Parity covers only the other two.
        damage = {"a": (0, 1, 2, 3), "b": (1, 2, 3, 4), "c": (0, 2, 3, 4)}
        for name, missing in damage.items():
            archive, = (fixture / name / "models/sample").iterdir()
            with (archive / "files/weights").open("r+b") as stream:
                for index in missing:
                    stream.seek(index * block)
                    stream.write(bytes(block))

        damaged_drives = [fixture / name for name in damage]
        before_rescue = originals_snapshot(*damaged_drives)
        subprocess.run(
            [str(root / "preview"), str(output), "--rescue", model, json.dumps(drives)],
            env={**env, **environment(fixture)}, timeout=90, check=True,
        )
        assert originals_snapshot(*damaged_drives) == before_rescue
        assert cli(fixture, "check", model, "--no-repair", drive="d")["intact"]
        recovered, = (fixture / "d/models/sample").iterdir()
        assert (recovered / "files/weights").read_bytes() == (source / "weights").read_bytes() == payload

        # Registration on a different computer must not confirm any model.
        # Only one exact export and its independent reference can create a pin.
        issuer = root / "adoption-issuer"
        issuer.mkdir(mode=0o700)
        cli(issuer, "vault", "create", "--yes")
        ids = []
        for name in ("first", "second"):
            folder = issuer / name
            folder.mkdir()
            (folder / "weights").write_bytes(name.encode() * 4096)
            ids.append(cli(issuer, "add", folder, "--yes")["model_id"])
        model, unrelated = ids
        proof = issuer / "independent-proof"
        receipt = cli(issuer, "recovery", "export", model, "--to", proof, "--with-index", "--yes")
        digest = receipt["identity_sha256"]
        assert digest == sha256((proof / "identity.json").read_bytes()).hexdigest()
        receiver = root / "adoption-receiver"
        receiver.mkdir(mode=0o700)
        vault = receiver / "vault"
        (issuer / "vault").rename(vault)
        cli(receiver, "vault", "register", vault, "--yes")
        profile = receiver / "local"

        def confirmed_models():
            return {m["id"]: m["confirmed"] for m in cli(receiver, "list")["models"]}

        assert confirmed_models() == {model: False, unrelated: False}
        before_adoption = originals_snapshot(issuer, vault)
        before_profile = originals_snapshot(profile)
        for decision in ("cancel", "approve"):
            subprocess.run(
                [str(root / "preview"), str(output), "--adopt", decision, model, digest, str(proof)],
                env={**env, **environment(receiver)}, timeout=60, check=True,
            )
            assert originals_snapshot(issuer, vault) == before_adoption
            if decision == "cancel":
                assert originals_snapshot(profile) == before_profile
            assert confirmed_models() == {model: decision == "approve", unrelated: False}
        assert not (profile / "identity.key").exists()
        assert len(list(profile.glob("*.pin"))) == 1
        assert cli(receiver, "check", model, "--no-repair")["intact"]

        # Detached recovery must work without any drive registration or local pin.
        fixture = root / "emergency"
        fixture.mkdir(mode=0o700)
        source, proof, sealed, parent = (fixture / name for name in ("sample", "proof", "detached", "output"))
        source.mkdir()
        parent.mkdir(mode=0o700)
        payload = bytes(range(256)) * 2048
        (source / "weights").write_bytes(payload)
        cli(fixture, "vault", "create", "--yes")
        model = cli(fixture, "add", source, "--yes")["model_id"]
        receipt = cli(fixture, "recovery", "export", model, "--to", proof, "--with-index", "--yes")
        digest = receipt["identity_sha256"]
        assert digest == sha256((proof / "identity.json").read_bytes()).hexdigest()
        archive, = (fixture / "vault/models/sample").iterdir()
        archive.rename(sealed)
        donor = fixture / "backup"
        shutil.copytree(sealed, donor)
        (sealed / "files/weights").write_bytes(bytes(3 * block) + payload[3 * block:])
        originals = [source, proof, sealed, donor, fixture / "vault", fixture / "local"]
        before_restore = originals_snapshot(*originals)
        unused = fixture / "unused"
        subprocess.run(
            [str(root / "preview"), str(output), "--emergency", digest, str(proof), str(sealed), str(parent), str(donor)],
            env={**env, **environment(fixture), "RELIQUARY_HOME": str(unused)},
            timeout=60, check=True,
        )
        assert not unused.exists() and originals_snapshot(*originals) == before_restore
        restored = parent / "Recovered model"
        intent, = parent.glob(".rlq-restore-*.intent")
        assert set(parent.iterdir()) == {restored, intent}
        assert (restored / "files/weights").read_bytes() == payload
        for file in sealed.rglob("*"):
            if file.is_file() and file != sealed / "files/weights":
                assert (restored / file.relative_to(sealed)).read_bytes() == file.read_bytes()

        # Public test signature over five inert bytes. No release key or executable.
        fixture = root / "kits"
        fixture.mkdir()
        media = fixture / "media"
        media.mkdir(mode=0o700)
        kit = json.loads(Path("tests/contracts/kit-v1.json").read_bytes())
        for name in ("kit.json", "kit.sig"):
            (media / name).write_bytes(kit[name].encode())
        (media / "kit.tar.gz").write_bytes(b"inert")
        assert sha256((media / "kit.json").read_bytes()).hexdigest() == kit["id"]
        expected = dict(
            id=kit["id"], verified=True, archive_sha256=sha256(b"inert").hexdigest(),
            archive_bytes=5, targets=["x86_64-pc-windows-msvc"], execution=False, qualified=False,
            missing=["aarch64-apple-darwin", "x86_64-apple-darwin",
                     "aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl"],
        )
        drive = cli(fixture, "vault", "create", "--yes")["vault_id"]
        before_kit = originals_snapshot(media)
        subprocess.run(
            [str(root / "preview"), str(output), "--kits", str(media), kit["key"], json.dumps(expected)],
            env={**env, **environment(fixture)}, timeout=60, check=True,
        )
        assert originals_snapshot(media) == before_kit
        stored, = (fixture / "vault/recovery").glob("kit-*")
        assert stored.name == "kit-" + kit["id"]
        assert {p.name for p in stored.iterdir()} == {"kit.tar.gz", "kit.json", "kit.sig"}
        for member in stored.iterdir():
            assert not member.is_symlink() and not member.stat().st_mode & 0o111
            assert member.read_bytes() == (media / member.name).read_bytes()
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        assert [(row[1], row[2]) for row in log if row[1] == "vault.add-kit"] == [("vault.add-kit", drive)]
        media.rename(fixture / "disconnected-media")
        verified = cli(fixture, "vault", "kits", "--verify-key", kit["key"], "--id", kit["id"])
        assert verified["recovery_kits"] == [expected]
        offline_media = fixture / "disconnected-media"
        before_removal = originals_snapshot(offline_media)
        subprocess.run(
            [str(root / "preview"), str(output), "--remove-kit", "", kit["key"], json.dumps(expected)],
            env={**env, **environment(fixture)}, timeout=60, check=True,
        )
        assert originals_snapshot(offline_media) == before_removal
        assert not stored.exists()
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        assert [(row[1], row[2]) for row in log if row[1] == "vault.remove-kit"] == [("vault.remove-kit", drive)]

        fixture = root / "runtime"
        fixture.mkdir()
        cli(fixture, "vault", "create", "--yes")
        files, raw = signed_runtime()
        record = json.loads(raw)
        version, target = record["release"], record["target"]
        directory = fixture / "vault/engines/llama.cpp" / version / target
        for name, (_, data) in files.items():
            member = directory / "payload" / name
            member.parent.mkdir(parents=True, exist_ok=True)
            member.write_bytes(data)
            member.chmod(0o600)
        (directory / "engine.json").write_bytes(raw)
        (directory / "engine.json.sig").write_bytes(SIG)
        before_runtime = originals_snapshot(fixture / "vault", fixture / "local")
        subprocess.run(
            [str(root / "preview"), str(output), "--runtime", version, target, sha256(raw).hexdigest(), KEY],
            env={**env, **environment(fixture)}, timeout=60, check=True,
        )
        assert originals_snapshot(fixture / "vault", fixture / "local") == before_runtime

        from engine_add import FIX, KEY as install_key

        fixture = root / "runtime-install"
        fixture.mkdir()
        runtime_drive = cli(fixture, "vault", "create", "--yes")["vault_id"]
        media = fixture / "external"
        manifest = (FIX / "stage/tar.json").read_bytes()
        record = json.loads(manifest)
        version, target = record["release"], record["target"]
        folder = media / target
        folder.mkdir(parents=True)
        for name in ("source.json", "source.json.sig", "source.tar.gz"):
            shutil.copyfile(FIX / "source" / name, media / name)
        (folder / "engine.json").write_bytes(manifest)
        shutil.copyfile(FIX / "source/tar.sig", folder / "engine.json.sig")
        shutil.copyfile(FIX / "stage/tar.bin", folder / record["asset"])
        import base64
        info = dict(key=install_key, version=version, target=target, commit=record["commit"],
                    signer=sha256(base64.b64decode(install_key.split(":")[1])).hexdigest(),
                    assets=[record["asset"], record["asset_sha256"], "source.tar.gz",
                            sha256((media / "source.tar.gz").read_bytes()).hexdigest()],
                    manifests=[sha256(manifest).hexdigest(), sha256((media / "source.json").read_bytes()).hexdigest()])
        # A hypothetical 1 GB budget has no space after the reserve. Signed media
        # still needs storage, while an already installed copy has zero new cost.
        def preview_runtime_space(mode):
            before = originals_snapshot(fixture / "vault", fixture / "local", media)
            request = dict(info, drive=runtime_drive)
            subprocess.run(
                [str(root / "preview"), str(output), "--runtime-plan", str(media), json.dumps(request), mode],
                env={**env, **environment(fixture)}, timeout=60, check=True,
            )
            assert originals_snapshot(fixture / "vault", fixture / "local", media) == before

        preview_runtime_space("folder")
        cost = cli(fixture, "engines", "add", version, "--from", media, "--target", target,
                   "--verify-key", install_key, "--dry-run")
        assert cost["peak_bytes"] > cost["copy_bytes"] > 0
        info.update(copy=cost["copy_bytes"], peak=cost["peak_bytes"])
        before_install = originals_snapshot(media)
        subprocess.run(
            [str(root / "preview"), str(output), "--install-runtime", str(media), json.dumps(info)],
            env={**env, **environment(fixture)}, timeout=90, check=True,
        )
        assert originals_snapshot(media) == before_install
        installed = fixture / "vault/engines/llama.cpp" / version
        expected_files = {path.relative_to(media): sha256(path.read_bytes()).hexdigest()
                          for path in media.rglob("*") if path.is_file() and path.name != record["asset"]}
        for member in record["files"]:
            expected_files[Path(target) / "payload" / member["path"]] = member["sha256"]
        for relative, digest in expected_files.items():
            path = installed / relative
            assert not path.is_symlink() and not path.stat().st_mode & 0o111
            assert sha256(path.read_bytes()).hexdigest() == digest, relative
        generated = {prefix / name for prefix in (Path(), Path(target))
                     for name in ("SHA256SUMS", "repair/recovery.bin", "repair/index.bin", "repair/index.copy.bin")}
        assert {p.relative_to(installed) for p in installed.rglob("*") if p.is_file()} == set(expected_files) | generated
        media = media.rename(fixture / "disconnected-runtime")
        preview_runtime_space("installed")
        entry, = cli(fixture, "engines", "list", "--verify-key", install_key)["engine_versions"]
        inventory, = entry["inventories"]
        assert entry["version"] == version and inventory["target"] == target
        for item in (entry["source"], inventory):
            assert item["recovery_verified"] and not item["execution"]
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        assert [row[1] for row in log] == ["vault.create", "engines.add"]

        # Exercise both recovery groups and the redundant index without source media.
        def installed_hashes():
            return {p.relative_to(installed): sha256(p.read_bytes()).digest()
                    for p in installed.rglob("*") if p.is_file()}

        intact = installed_hashes()
        server = installed / target / "payload/bin/llama-server"
        server.unlink()
        (installed / target / "repair/index.bin").unlink()
        (installed / "source.tar.gz").write_bytes(b"short")
        repair = ("engines", "repair", version, "--verify-key", install_key, "--dry-run")
        damage = cli(fixture, *repair)["engine_damage"]
        assert {row["target"]: row["damaged_blocks"] for row in damage} == {target: 2, "source": 1}
        assert all(row["repairable"] for row in damage)

        def cancel_then_approve(operation, fixture, info):
            before = originals_snapshot(fixture / "vault", fixture / "local")
            for choice in ("cancel", "approve"):
                subprocess.run(
                    [str(root / "preview"), str(output), operation, choice, json.dumps(info)],
                    env={**env, **environment(fixture)}, timeout=90, check=True,
                )
                if choice == "cancel":
                    assert originals_snapshot(fixture / "vault", fixture / "local") == before

        cancel_then_approve("--repair-runtime", fixture, info)
        assert installed_hashes() == intact and not server.stat().st_mode & 0o111
        assert all(row["intact"] for row in cli(fixture, *repair)["engine_damage"])
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        assert [row[1] for row in log] == ["vault.create", "engines.add", "engines.repair"]

        # Move the disposable vault to a fresh profile with no installer receipts.
        record_dir = root / "independent-records"
        record_dir.mkdir(mode=0o700)
        evidence = record_dir / "export.json"
        export = ("engines", "export-recovery", version, "--verify-key", install_key, "--to", evidence)
        digest = cli(fixture, *export, "--dry-run")["files"][0]["sha256"]
        cli(fixture, *export, "--yes")
        assert sha256(evidence.read_bytes()).hexdigest() == digest
        log = json.loads((fixture / "local/drives.json").read_bytes())["history"]
        receiver = root / "receiving-mac"
        receiver.mkdir()
        server.unlink()
        (fixture / "vault").rename(receiver / "vault")
        cli(receiver, "vault", "register", receiver / "vault", "--yes")
        cancel_then_approve("--repair-runtime", receiver, dict(info, digest=digest))
        assert "engine_recovery" not in json.loads((receiver / "local/drives.json").read_bytes())
        assert not (receiver / "local/identity.key").exists()
        assert sha256(evidence.read_bytes()).hexdigest() == digest
        (receiver / "vault").rename(fixture / "vault")
        assert installed_hashes() == intact and not server.stat().st_mode & 0o111

        disconnected = fixture / "disconnected-runtime"
        originals = originals_snapshot(disconnected)
        # Unwitnessed history protects every version. Check the separate
        # release decision without ever treating that decision as deletion.
        state = fixture / "vault/.reliquary/state/00000000-0000-4000-8000-000000000001.json"
        state.write_text(json.dumps(dict(runtime=version, outcome="generated text")))
        before = originals_snapshot(fixture / "vault", fixture / "local")
        subprocess.run(
            [str(root / "preview"), str(output), "--remove-runtime", "protected", json.dumps(info)],
            env={**env, **environment(fixture)}, timeout=90, check=True,
        )
        assert originals_snapshot(fixture / "vault", fixture / "local") == before
        state.unlink()
        cancel_then_approve("--remove-runtime", fixture, info)
        assert originals_snapshot(disconnected) == originals
        assert not installed.exists() and not installed.is_symlink()
        remaining = cli(fixture, "engines", "list")
        assert not remaining["checked_online"]
        assert remaining["engine_versions"] == remaining["pending_removals"] == []
        catalogue = json.loads((fixture / "local/drives.json").read_bytes())
        assert "engine_recovery" not in catalogue and "engine_removals" not in catalogue
        assert catalogue["history"][:-1] == log and catalogue["history"][-1][1] == "engines.remove"

        from conversion_kit import fixture as conversion_fixture, KEY as conversion_key, TARGET as triple
        fixture = root / "conversion-install"
        fixture.mkdir()
        kit_drive = cli(fixture, "vault", "create", "--yes")["vault_id"]
        kit = fixture / "kit"
        origin = fixture / "origin"
        binary, members = conversion_fixture(origin, kit)
        cli(fixture, "engines", "add", version, "--target", binary.name, "--from", origin,
            "--verify-key", conversion_key, "--yes")
        original_kit = originals_snapshot(kit)
        details = dict(key=conversion_key, target=triple, version=version,
                       digest=sha256((kit / "conversion.json").read_bytes()).hexdigest(),
                       signer=sha256(base64.b64decode(conversion_key.split(":")[1])).hexdigest())
        cancel_then_approve("--conversion", fixture, details)
        assert originals_snapshot(kit) == original_kit
        installed_kit = fixture / "vault/engines/convert-kit" / version / triple
        for name, payload in members.items():
            stored = installed_kit / "payload" / name
            assert stored.read_bytes() == payload and stored.stat().st_mode & 0o777 == 0o600
        row, = cli(fixture, "engines", "list", "--verify-key", conversion_key)["conversion_kits"]
        assert row["evidence"]["recovery_verified"] and not row["execution"]
        assert not row["evidence"]["qualified"]

        # Bind the native tool report to the exact signed kit and a sealed
        # Safetensors original. The read-only review must not create a variant.
        from shrink import original as original_weights

        weights = fixture / "original"
        weights.mkdir()
        (weights / "model.safetensors").write_bytes(original_weights("a"))
        sealed = cli(fixture, "add", weights, "--yes")["model_id"]
        before_tool = originals_snapshot(fixture)
        check = cli(fixture, "shrink", sealed, "--dry-run", "--convert-kit", version,
                    "--target", triple, "--verify-key", conversion_key,
                    "--on", "32GB Mac", "--context", "512")
        assert check["conversion_kit_verified"] and not check["execution"]
        assert check["input_kind"] == "safetensors" and check["tensor_count"] == 1
        proof = check["conversion_kit"]
        assert proof["signer_sha256"] == details["signer"] and proof["manifest_sha256"] == details["digest"]
        assert all(row["evidence"][name] == value for name, value in proof.items() if name != "signer_sha256")
        tool = dict(details, model=sealed, drive=kit_drive, source=proof["source_sha256"],
                    python=proof["python"])
        subprocess.run(
            [str(root / "preview"), str(output), "--shrink-tool", json.dumps(tool)],
            env={**env, **environment(fixture)}, timeout=90, check=True,
        )
        assert originals_snapshot(fixture) == before_tool

        # Two inert GGUF files with matching tensor geometry and tokenizer.
        # The native picker first cancels, then loses a folder, then succeeds.
        from shrink import gguf
        from imatrix import matrix

        fixture = root / "shrink-output"
        fixture.mkdir()
        drive = cli(fixture, "vault", "create", "--yes")["vault_id"]
        parent = fixture / "parent"
        smaller = fixture / "candidate"
        parent.mkdir()
        smaller.mkdir()
        layout = dict(attention=True, shape=(64, 1), token="one")
        (parent / "weights.gguf").write_bytes(gguf("weights", **layout))
        (parent / "LICENSE").write_bytes(b"licence")
        (parent / "README.md").write_bytes(b"card")
        (smaller / "model.gguf").write_bytes(gguf("weights", 2, **layout))
        private_matrix = fixture / "candidate-matrix"
        private_matrix.mkdir()
        calibration = matrix()
        (private_matrix / "imatrix.gguf").write_bytes(calibration)
        model = cli(fixture, "add", parent, "--yes")["model_id"]
        before_output = originals_snapshot(fixture)
        checked = cli(fixture, "shrink", model, "--dry-run", "--check-output", smaller,
                      "--on", "4GB", "--context", "512")
        candidate = checked["candidate"]
        assert not checked["execution"] and not candidate["measured"] and not candidate["estimate"]["qualified"]
        assert candidate["sha256"] == sha256((smaller / "model.gguf").read_bytes()).hexdigest()
        expected = dict(model=model, drive=drive, digest=candidate["sha256"],
                        projected=candidate["projected_content_id"], matrixDigest=sha256(calibration).hexdigest(),
                        privateDigest=sha256(matrix(dataset="x")).hexdigest(),
                        modelDigest=sha256((parent / "weights.gguf").read_bytes()).hexdigest())
        subprocess.run(
            [str(root / "preview"), str(output), "--shrink-output", str(smaller), json.dumps(expected)],
            env={**env, **environment(fixture)}, timeout=90, check=True,
        )
        assert originals_snapshot(fixture) == before_output

        from gallery_quantize import review_quantizer
        review_quantizer(root, output, fixture, model, private_matrix, expected, env)

        from gallery_cache import TARGET, VERSION, signed_runtime as cache_fixture

        fixture = root / "runtime-cache"
        fixture.mkdir()
        cli(fixture, "vault", "create", "--yes")
        vault = fixture / "vault"
        local = fixture / "local"
        public = cache_fixture(vault)
        directory = vault / "engines/llama.cpp" / VERSION / TARGET
        digest = sha256((directory / "engine.json").read_bytes()).hexdigest()
        info = dict(key=public, version=VERSION, target=TARGET, digest=digest)
        args = (VERSION, TARGET, "--verify-key", public)
        plan = cli(fixture, "engines", "cache", *args, "--dry-run")
        assert plan["destination"].startswith("RELIQUARY_HOME/engine-cache-")
        cache = local / Path(plan["destination"]).name
        before_cache = originals_snapshot(vault)
        cancel_then_approve("--cache-copy", fixture, info)
        assert {p.relative_to(cache) for p in cache.rglob("*") if p.is_file()} == {
            p.relative_to(directory) for p in directory.rglob("*") if p.is_file()
        }
        for path in [cache, *cache.rglob("*")]:
            assert not path.is_symlink() and not path.stat().st_mode & 0o077
            if path.is_file():
                assert not path.stat().st_mode & 0o111
                assert path.read_bytes() == (directory / path.relative_to(cache)).read_bytes()
        assert cli(fixture, "engines", "cache", *args, "--dry-run")["copy_bytes"] == 0

        # Simulate retirement followed by a crash after the first unlink.
        # The fresh live copy must survive completion of the pending removal.
        pending = local / (".removing-" + cache.name)
        cache.rename(pending)
        (pending / "engine.json").unlink()
        cli(fixture, "engines", "cache", *args, "--yes")
        live_copy = originals_snapshot(cache)
        cancel_then_approve("--cache-finish", fixture, info)
        assert not pending.exists() and originals_snapshot(cache) == live_copy
        cancel_then_approve("--cache-clear", fixture, info)
        assert not cache.exists() and not list(local.glob(".engine-*.partial"))
        assert originals_snapshot(vault) == before_cache
        entry, = cli(fixture, "engines", "list", "--verify-key", public)["engine_versions"]
        inventory, = entry["inventories"]
        assert not inventory["cache_present"] and not inventory["execution"]
        history = json.loads((local / "drives.json").read_bytes())["history"]
        assert [row[1] for row in history] == [
            "vault.create", "engines.cache", "engines.cache", "engines.clear-cache", "engines.clear-cache",
        ]

        if env.get("RLQ_RUNTIME_SMOKE") == "1":
            if env.get("RELIQUARY_OFFLINE") == "1":
                raise ValueError("Live runtime metadata checks conflict with offline mode")
            live = root / "runtime-online"
            live.mkdir()
            cli(live, "vault", "create", "--yes")
            before_release = originals_snapshot(live / "vault", live / "local")
            subprocess.run(
                [str(root / "preview"), str(output), "--runtime-online"],
                env={**env, "HOME": str(live), "RELIQUARY_HOME": str(live / "local")},
                timeout=90, check=True,
            )
            assert originals_snapshot(live / "vault", live / "local") == before_release

        # A fresh process must be able to read remembered history with no mounted vault.
        catalogue = root / "home" / "drives.json"
        before = catalogue.read_bytes()
        operation = json.loads(before)["history"][-1][0]
        travel = root / "Travel"
        detached = root / "disconnected"
        travel.rename(detached)
        try:
            subprocess.run(
                [str(root / "preview"), str(output), "--disconnected", operation],
                env=dict(env, RELIQUARY_OFFLINE="1"),
                timeout=45,
                check=True,
            )
            assert not travel.exists()
            assert catalogue.read_bytes() == before
        finally:
            detached.rename(travel)
    subprocess.run(
        [str(root / "preview"), str(output), *picker],
        env=env,
        timeout=120,
        check=True,
    )

    if picker and "RLQ_FIXTURE_PORT" not in env:
        if "RLQ_JOB_SMOKE" in env:
            request_id = env["RLQ_PENDING_ID"]
            assert (root / "home" / f"agent-{request_id}.declined").is_file()
            assert not (root / "home" / f"agent-{request_id}.approved").exists()
        assert tasks.read_bytes() == content
        assert marker.read_bytes() == b"unverified"
        assert config.read_bytes() == original
        log = json.loads((root / "home" / "drives.json").read_bytes())["history"]
        tracked = {"settings.history", "settings.port", "settings.idle", "undo", "remove", "trash.restore"}
        changes = [(action, vault) for _, action, vault in log if action in tracked]
        assert [action for action, _ in changes] == [
            "settings.history", "settings.history", "undo", "settings.history",
            "settings.port", "settings.port", "settings.idle", "settings.idle", "undo", "settings.idle",
            "remove", "undo", "remove", "trash.restore",
        ], changes
        assert len({vault for _, vault in changes}) == 1
        assert not saved.exists()
        assert luna.read_bytes() == b"luna" * 1024
