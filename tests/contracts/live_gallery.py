"""Gallery contract for the caller's signed, sandboxed, disposable Ollama service."""
from hashlib import sha256
import http.client
import json
import os
import pty
import select
import subprocess
import time
from uuid import UUID


def terminal(env, vault, models, item, server, *, find_model=None):
    master, slave = pty.openpty()
    selection = ["--find-copy"] if find_model else ["--provider-item", item]
    cmd = ["target/debug/rlq", "--vault", vault, "run", find_model or "sample", "--engine", "ollama",
           "--provider-folder", models, *selection, "--context", "512", "--no-history"]
    try:
        with subprocess.Popen(cmd, env=dict(env, TERM="dumb"), stdin=slave,
                              stdout=slave, stderr=slave) as child:
            try:
                assert server.poll() is None
                os.write(master, b"127.0.0.1:11434\nhello\nsecond\n/quit\n")
                output = bytearray()
                deadline = time.monotonic() + 45
                while time.monotonic() < deadline and len(output) < 65536:
                    if select.select([master], [], [], .1)[0]:
                        output.extend(os.read(master, 4096))
                    elif child.poll() is not None:
                        break
                assert child.poll() == 0 and server.poll() is None, output[-500:]
                assert b"Chat closed" in output and output.count(b"A\r\n") == 2, output[-500:]
                assert str(models).encode() not in output
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(master)
        os.close(slave)
    print("Two live CLI replies passed without saving history", flush=True)


def ask(env, vault, tag, server):
    cmd = ["target/debug/rlq", "--vault", vault, "--json", "ask", "sample", "--with", "ollama",
           "--local-model", tag, "--disclose-to", "127.0.0.1:11434"]
    for preview in (True, False):
        assert server.poll() is None
        result = subprocess.run(cmd + (["--dry-run"] if preview else []),
                                env=env, capture_output=True, timeout=60)
        assert result.returncode == 0, (result.returncode, result.stdout[:300])
        report = json.loads(result.stdout)["data"]
        assert report["model"] == tag and report["provider"] == "ollama"
        assert report["untrusted"] and not report["qualified"]
        assert not report["inventory"] and report["permitted"] == []
        assert report["execution"] is not preview and report["disclosed"] is not preview
        if not preview:
            assert report["reply"] == {"answer": "A"} and not report["step_limit"]
            assert report["inspections"] == []
    print("Scoped local ask returned the expected structured answer without inventory", flush=True)


def exercise(root, vault, models, port, model, item, server, own):
    # The production gallery cannot be redirected. The caller must verify
    # ownership of the listener before handing us its live child process.
    if not __debug__ or port != 11434 or server.poll() is not None:
        raise RuntimeError("Expected an isolated Ollama child on the production loopback port")
    state = root / "state"
    for path in (state, vault, models):
        assert path.resolve(strict=True).is_relative_to(root.resolve(strict=True))
    pin, = state.glob(f"*-{model}.pin")
    drive = pin.name.removesuffix(f"-{model}.pin")
    operation = item.split("/")[-2]
    assert UUID(operation).version == 7 and str(UUID(operation)) == operation
    assert item == f"manifests/registry.ollama.ai/reliquary/{operation}/latest"
    tag = f"reliquary/{operation}:latest"
    digest = sha256((models / item).read_bytes()).hexdigest()
    address = f"127.0.0.1:{port}"
    binding = dict(drive=drive, model=model)
    status = dict(vault_id=drive, model_id=model, context=512, history=False)
    seen = {drive, model, operation}

    def fresh(identifier):
        assert UUID(identifier).version == 7 and str(UUID(identifier)) == identifier
        assert identifier not in seen
        seen.add(identifier)
        return identifier

    def inquiry(result):
        offer = result["inquiry"]
        assert offer == dict(id=offer["id"], address=address)
        return fresh(offer["id"])

    def snapshot():
        return {p: (s.st_ino, s.st_size, s.st_mode, s.st_mtime_ns)
                for base in (state, vault, models) for p in base.rglob("*") for s in [p.lstat()]}

    def inventory(endpoint):
        assert server.poll() is None
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            conn.request("GET", endpoint)
            response = conn.getresponse()
            assert response.status == 200, (endpoint, response.status)
            doc = json.loads(response.read(1 << 20))
            assert "error" not in doc and server.poll() is None
            return doc["models"]
        finally:
            conn.close()

    def exact(row):
        return row["name"] == row["model"] == tag and row["digest"] == digest

    browser = os.environ.get("RLQ_LIVE_BROWSER") == "1"
    if browser:
        subprocess.run(["target/debug/rlq", "--vault", vault, "settings", "set", "history", "on", "--yes"],
                       env=dict(HOME=str(root), RELIQUARY_HOME=str(state)),
                       stdout=subprocess.DEVNULL, check=True, timeout=15)
    before = snapshot()
    assert sum(exact(row) for row in inventory("/api/tags")) == 1
    assert inventory("/api/ps") == []
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state))
    with subprocess.Popen(["target/debug/examples/gallery"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as worker:
        def send(op, **fields):
            assert server.poll() is None
            worker.stdin.write((json.dumps(dict(op=op, **fields)) + "\n").encode())
            worker.stdin.flush()
            deadline = time.monotonic() + 60
            pending = bytearray()
            answer = ""
            while True:
                while b"\n" not in pending:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([worker.stdout], [], [], remaining)[0]:
                        raise TimeoutError(op)
                    chunk = os.read(worker.stdout.fileno(), 65536)
                    assert chunk and len(pending) + len(chunk) <= 1 << 20, op
                    pending.extend(chunk)
                line, _, pending = pending.partition(b"\n")
                assert server.poll() is None
                if op not in ("list", "discover"):
                    assert all(value.encode() not in line for value in (str(root), digest, "hello"))
                reply = json.loads(line)
                if "delta" not in reply:
                    assert not pending and set(reply) == {"result"}, (op, reply.get("error"))
                    assert answer == ("A" if op == "ollamaturn" else ""), op
                    return reply["result"]
                # The inert fixture emits A and then EOS. Stop on any extra
                # output instead of collecting an unbounded generation.
                assert op == "ollamaturn" and not answer
                assert reply == {"delta": dict(id=fields["id"], text="A")}
                answer = reply["delta"]["text"]

        def change(identifier, action):
            result = send("ollamamemory", **binding, id=identifier, action=action,
                          confirmation=f"{action.upper()} {address}")
            assert result == dict(**status, id=identifier, loaded=action == "load", changed=True,
                                  inquiry=result["inquiry"])
            return inquiry(result)

        try:
            listing = send("list", drive=drive)
            assert listing["offline"] is False and listing["collection"]["id"] == drive
            candidates = send("discover", kind="ollama", folder=str(models))["candidates"]
            index, = [str(i) for i, row in enumerate(candidates) if row["item"] == item]
            review = send("providercheck", **binding, engine="ollama", mode="copy", index=index, context=512)
            report = review["report"]
            assert review["vault_id"] == drive and review["index"] == index and report["model_id"] == model
            assert report["provider"]["weight_match"] and report["provider"]["tested_cli_version"] == "0.35.1"
            assert report["inputs"]["context"] == 512 and not report["history"] and not report["execution"]
            offer = change(inquiry(review), "load")
            loaded, = inventory("/api/ps")
            assert exact(loaded) and loaded["context_length"] == 512
            checked = send("providerloaded", **binding, id=offer, engine="ollama",
                           followup="ollama", confirmation=address)
            assert checked == dict(**status, id=offer, engine="ollama", inventory_match=True,
                                   execution=False, inquiry=checked["inquiry"])
            own(server)
            chat = send("ollamachat", **binding, id=inquiry(checked), confirmation=address)
            assert chat == dict(**status, id=fresh(chat["id"]), turn=0)
            turn = send("ollamaturn", **binding, id=chat["id"], prompt="hello")
            assert turn == dict(**status, id=fresh(turn["id"]), turn=1)
            end = send("ollamaend", **binding, id=turn["id"])
            assert end == dict(**status, id=turn["id"], inquiry=end["inquiry"])
            own(server)
            terminal(env, vault, models, item, server)
            own(server)
            terminal(env, vault, models, item, server, find_model=model)
            if browser:
                from contracts.live_browser import exercise as browse
                assert snapshot() == before
                browse(root, vault, models, item, server, own, snapshot, model)
                before = snapshot()
            own(server)
            ask(env, vault, tag, server)
            own(server)
            from cli_ollama_ask import terminal as ask_terminal
            ask_terminal(root, vault, models, model, item, loaded, "sample",
                         lambda: own(server), expected_reply="A", find_copy=True,
                         hidden="question", timeout=90)
            assert snapshot() == before
            own(server)
            print("Hidden terminal Ask returned A without saving history", flush=True)
            identifier = inquiry(end)
            answer = send("ollamaask", **binding, id=identifier, prompt="hello",
                          scope="question", confirmation="ASK " + address)
            assert answer == dict(**status, id=identifier, scope="question", kind="answer",
                                  text="A", inspections=[], inquiry=answer["inquiry"])
            assert snapshot() == before
            own(server)
            current, = inventory("/api/ps")
            assert exact(current) and current["context_length"] == 512, current["context_length"]
            change(inquiry(answer), "unload")
            assert inventory("/api/ps") == []
            assert send("cancel") is None

            def compare(context):
                candidates = send("discover", kind="ollama", folder=str(models))["candidates"]
                index, = [str(i) for i, row in enumerate(candidates) if row["item"] == item]
                review = send("providercheck", **binding, engine="ollama", mode="copy",
                              index=index, context=context)
                assert review["report"]["inputs"]["context"] == context
                return inquiry(review)

            change(compare(512), "load")
            wrong = compare(256)
            mismatch = send("providerloaded", **binding, id=wrong, engine="ollama",
                            followup="ollama", confirmation=address)
            assert mismatch == dict(status, id=wrong, engine="ollama", context=256,
                                    inventory_match=False, observed_context=512, execution=False)
            assert snapshot() == before
            own(server)
            current, = inventory("/api/ps")
            assert exact(current) and current["context_length"] == 512
            change(compare(mismatch["observed_context"]), "unload")
            print("Live context mismatch and separately reviewed unload passed", flush=True)
            assert inventory("/api/ps") == []
            assert send("cancel") is None
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
        finally:
            if worker.poll() is None:
                worker.kill()
                worker.wait(timeout=5)
    assert server.poll() is None and snapshot() == before
    own(server)
    subprocess.run([root / "preview", root, "--ollama-live", models, model],
                   env=env, check=True, timeout=100)
    assert inventory("/api/ps") == [] and snapshot() == before
    print("Isolated gallery load, inventory review, streamed A, chat end and confirmed unload passed without history")
