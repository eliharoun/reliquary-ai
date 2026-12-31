"""Synthetic Ollama residency changes through gallery consent. No live service or inference."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import select
import signal
import shutil
import subprocess
import tempfile
import threading
import time
from uuid import UUID

from gallery_chat import ADDRESS
from gallery_loaded import write_loaded_ollama
from local_chat import weights

INVENTORY = {"/api/version", "/api/tags", "/api/ps"}


@contextmanager
def memory_server(row, loaded=False, *, chat=False):
    """Own the production loopback port exclusively before starting any client."""
    endpoints = {"/api/generate", "/api/chat"} if chat else {"/api/generate"}

    class Listener(ThreadingHTTPServer):
        allow_reuse_port = False

        def handle_error(self, request, client_address):
            self.calls.append("handler error")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def api(self, allowed):
            self.server.calls.append(self.path)
            forbidden = ("Authorization", "Proxy-Authorization", "Cookie", "X-Api-Key", "Transfer-Encoding")
            if (self.path not in allowed or self.headers.get("Host") != ADDRESS
                    or any(h in self.headers for h in forbidden)):
                self.server.calls.append("unexpected request")
                self.send_error(400)
                return False
            return True

        def reply(self, doc):
            data = json.dumps(doc).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            if self.path == self.server.stall_path:
                # Leave the provider's response one byte short.
                # Only a disconnect from the worker can complete this check.
                self.wfile.write(data[:-1])
                self.wfile.flush()
                self.connection.settimeout(12)
                self.server.waiting.set()
                try:
                    if self.connection.recv(1):
                        raise AssertionError("Unexpected data after the request")
                except ConnectionResetError:
                    pass
                self.server.disconnected.set()
                return
            self.wfile.write(data)

        def do_GET(self):
            if not self.api(INVENTORY):
                return
            assert "Content-Length" not in self.headers
            mode = self.server.mode
            if self.path == "/api/version":
                version = dict(version="0.0.0" if mode == "version" else "0.35.1")
                if mode == "remote-version":
                    version["remote_host"] = "hidden-sentinel"
                self.reply(version)
                return
            current = row.copy()
            rows = [current]
            if self.path == "/api/tags":
                if mode == "alias-tag":
                    rows.append(dict(row, name="other"))
                if mode == "error-tag":
                    current["error"] = "hidden-sentinel"
                if mode == "remote-tag":
                    current["remote_model"] = "hidden-sentinel"
                if mode == "changed-tag":
                    current["digest"] = "0" * 64
                if mode == "missing-tag":
                    rows = []
            else:
                if self.server.during:
                    self.server.during()
                if not self.server.loaded:
                    rows = []
                    if self.server.lingering:
                        self.server.lingering -= 1
                        rows = [current]
                if mode == "remote":
                    current["remote_host"] = "hidden-sentinel"
                if mode == "context":
                    current["context_length"] += 1
                if mode == "digest" or (mode == "after-digest" and self.server.transitioned):
                    current["digest"] = "0" * 64
            self.reply(dict(models=rows))

        def do_POST(self):
            if not self.api(endpoints):
                return
            length = int(self.headers["Content-Length"])
            assert 0 < length < (65536 if self.path == "/api/chat" and self.server.answers else 4096)
            body = json.loads(self.rfile.read(length))
            if self.path == "/api/chat":
                if self.server.answers:
                    assert self.server.loaded and body["model"] == row["model"] and body["stream"] is False
                    assert body["options"] == dict(num_ctx=row["context_length"], temperature=0)
                    assert body["think"] is False
                    assert body["format"] and set(body) == {"model", "stream", "messages", "options", "format", "think"}
                    self.server.asks.append(body)
                    answer = self.server.answers.pop(0)
                    message = dict(role="assistant", content=json.dumps(answer), thinking="hidden-sentinel")
                    if self.server.mode == "ask-changed":
                        self.server.mode = "digest"
                    self.reply(dict(model=row["model"], done=True, done_reason="stop", message=message))
                    return
                assert self.server.loaded and body["model"] == row["model"] and body["stream"] is True
                assert body["options"] == dict(num_ctx=row["context_length"])
                self.server.chats.append(body)
                message = dict(role="assistant", content="Synthetic reply", thinking="hidden-sentinel")
                part = dict(model=row["model"], done=False, message=message)
                end = dict(model=row["model"], done=True, done_reason="stop",
                           message=dict(role="assistant", content=""))
                data = (json.dumps(part) + "\n" + json.dumps(end) + "\n").encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/x-ndjson")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            self.server.posts.append(body)
            load = body["keep_alive"] == "5m"
            expected = dict(model=row["model"], stream=False, keep_alive="5m" if load else 0)
            if load:
                expected["options"] = dict(num_ctx=row["context_length"])
            # Check the exact serialized types too. In Python, False compares equal to 0.
            assert json.dumps(body, sort_keys=True) == json.dumps(expected, sort_keys=True)
            assert self.server.loaded is not load
            mode = self.server.mode
            if mode != "unchanged":
                self.server.loaded = load
            if mode == "delayed-unload" and not load:
                self.server.lingering = 1
            self.server.transitioned = True
            if mode == "stalled":
                self.server.received.set()
                self.server.resume.wait(timeout=12)
                return
            reply = dict(model=row["model"], done=True, response="", done_reason="load" if load else "unload")
            if mode == "wrong-model":
                reply["model"] = "hidden-sentinel"
            if mode == "wrong-reason":
                reply["done_reason"] = "stop"
            if mode == "unfinished":
                reply["done"] = False
            if mode == "text":
                reply["response"] = "hidden-sentinel"
            if mode == "error":
                reply["error"] = "hidden-sentinel"
            self.reply(reply)

    with Listener(("127.0.0.1", 11434), Handler) as server:
        server.calls, server.posts, server.chats = [], [], []
        server.asks, server.answers = [], []
        server.loaded, server.transitioned = loaded, False
        server.lingering = 0
        server.mode, server.during = "valid", None
        server.received, server.resume = threading.Event(), threading.Event()
        server.stall_path = None
        server.waiting, server.disconnected = threading.Event(), threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.resume.set()
            server.shutdown()
            thread.join()
            assert set(server.calls) <= INVENTORY | endpoints, server.calls


def exercise(root):
    vault, state, store = root / "vault", root / "state", root / "ollama"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state))

    def cli(*args):
        result = subprocess.run(
            ["target/debug/rlq", "--vault", vault, "--json", "--offline", *args],
            env=env, stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=45,
        )
        return json.loads(result.stdout)["data"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    drive = cli("vault", "create", "--yes")["vault_id"]
    source = root / "sample"
    source.mkdir()
    data = weights()
    (source / "model.gguf").write_bytes(data)
    model = cli("add", source, "--source", "folder-chat", "--yes")["model_id"]
    pin, = state.glob(f"*-{model}.pin")
    context = 512
    store.mkdir(mode=0o700)
    row = write_loaded_ollama(store, model, data, context)
    binding = dict(drive=drive, model=model)
    seen = set()

    def fresh(identifier):
        assert UUID(identifier).version == 7 and str(UUID(identifier)) == identifier
        assert identifier not in seen
        seen.add(identifier)
        return identifier

    def ticket(offer):
        assert offer == dict(id=offer["id"], address=ADDRESS)
        return fresh(offer["id"])

    def request(identifier, action="load"):
        return dict(**binding, id=identifier, action=action, confirmation=action.upper() + " " + ADDRESS)

    with memory_server(row, chat=True) as server:
        def run(offline, loss=None):
            child_env = dict(env, RELIQUARY_OFFLINE="1") if offline else env
            with subprocess.Popen(
                ["target/debug/examples/gallery"], env=child_env,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
            ) as worker:
                def send(op, *, refuse=False, metadata=False, post=False, mutation=False, asks=0, **fields):
                    before, count, posts = snapshot(), len(server.calls), len(server.posts)
                    worker.stdin.write((json.dumps(dict(op=op, **fields)) + "\n").encode())
                    turn = op == "ollamaturn" and not refuse
                    parts = []
                    while True:
                        assert select.select([worker.stdout], [], [], 15)[0], (op, server.mode)
                        line = worker.stdout.readline().decode()
                        assert "hidden-sentinel" not in line and "private-prompt" not in line
                        if op in ("ollamamemory", "ollamachat", "ollamaend", "ollamaturn", "ollamaask"):
                            assert str(root) not in line and row["digest"] not in line
                        reply = json.loads(line)
                        if "delta" not in reply:
                            break
                        assert turn and reply["delta"]["id"] == fields["id"]
                        parts.append(reply["delta"]["text"])
                    if not mutation:
                        assert snapshot() == before, op
                    calls = server.calls[count:]
                    assert len(server.posts) == posts + int(post), (op, server.mode, calls)
                    assert calls.count("/api/generate") == int(post)
                    assert calls.count("/api/chat") == int(turn) + asks, (op, server.mode, calls)
                    if asks:
                        assert not server.answers
                        start = 0
                        for i, endpoint in enumerate(calls):
                            if endpoint == "/api/chat":
                                # Between two prompts the previous post-check
                                # and next pre-check must both be present.
                                assert all(calls[start:i].count(path) == (2 if start else 1)
                                           for path in INVENTORY), calls
                                start = i + 1
                        if not refuse:
                            assert all(calls[start:].count(path) == 1 for path in INVENTORY), calls
                    elif turn:
                        assert "".join(parts) == "Synthetic reply"
                        assert set(calls[:calls.index("/api/chat")]) == INVENTORY
                    elif op == "providerloaded":
                        assert calls == ["/api/ps"], calls
                    elif not metadata and not post:
                        assert not calls, (op, calls)
                    if post:
                        at = calls.index("/api/generate")
                        assert set(calls[:at]) == INVENTORY, calls
                        if not refuse:
                            assert set(calls[at+1:]) == INVENTORY, calls
                    elif metadata and not refuse:
                        assert set(calls) == INVENTORY, calls
                    if refuse:
                        assert "error" in reply and "result" not in reply, (op, server.mode)
                        return
                    assert "result" in reply, (op, server.mode, reply.get("error"))
                    return reply["result"]

                listing = send("list", drive=drive)
                assert listing["offline"] is offline and listing["collection"]["id"] == drive

                def inquiry():
                    found = send("discover", kind="ollama", folder=str(store))
                    assert len(found["candidates"]) == 1
                    review = send("providercheck", **binding, engine="ollama", mode="copy", index="0", context=context)
                    provider = review["report"]["provider"]
                    assert provider["weight_match"] and provider["tested_cli_version"] == "0.35.1"
                    if offline:
                        assert "inquiry" not in review
                        return None
                    return ticket(review["inquiry"])

                def change(identifier, action):
                    loaded = action == "load"
                    changed = server.loaded != loaded
                    result = send("ollamamemory", **request(identifier, action), metadata=True, post=changed)
                    assert server.loaded is loaded and server.lingering == 0
                    next_id = ticket(result["inquiry"])
                    assert result == dict(id=identifier, vault_id=drive, model_id=model, context=context,
                                          loaded=loaded, changed=changed, history=False,
                                          inquiry=dict(id=next_id, address=ADDRESS))
                    return next_id

                def spent(identifier):
                    send("ollamamemory", **request(identifier), refuse=True)

                def start(identifier):
                    chat = send("ollamachat", **binding, id=identifier, confirmation=ADDRESS, metadata=True)
                    assert chat == dict(id=fresh(chat["id"]), vault_id=drive, model_id=model,
                                        turn=0, context=context, history=False)
                    return chat["id"]

                def end(identifier):
                    result = send("ollamaend", **binding, id=identifier)
                    offer = ticket(result["inquiry"])
                    assert result == dict(id=identifier, vault_id=drive, model_id=model, history=False,
                                          context=context, inquiry=dict(id=offer, address=ADDRESS))
                    assert server.loaded
                    return offer

                def lose_owner(command, endpoint, expected):
                    before = snapshot()
                    server.stall_path = endpoint
                    server.waiting.clear()
                    server.disconnected.clear()
                    worker.stdin.write((json.dumps(command) + "\n").encode())
                    try:
                        assert server.waiting.wait(timeout=10)
                        assert not server.disconnected.is_set()
                        calls = server.calls.copy()
                        assert calls[-1] == endpoint
                        deadline = time.monotonic() + 4
                        worker.stdin.close()
                        assert server.disconnected.wait(timeout=4), "Stalled request retained its socket"
                        assert worker.wait(timeout=max(0, deadline - time.monotonic())) == 0
                        assert json.loads(worker.stdout.read()) == {"error": expected}
                        assert server.calls == calls and snapshot() == before
                    finally:
                        server.stall_path = None
                        if worker.poll() is None:
                            worker.kill()
                            worker.wait(timeout=5)

                if loss:
                    # A fresh worker per EOF. A POST may already have changed
                    # memory. Never retry it or reverse the provider change.
                    server.loaded = loss == "unload"
                    command = dict(op="ollamamemory", **request(inquiry(), "load" if loss == "before" else loss))
                    count = len(server.posts)
                    if loss == "before":
                        lose_owner(command, "/api/ps", "CANCELLED")
                        assert len(server.posts) == count and not server.loaded
                    else:
                        lose_owner(command, "/api/generate", "CHECK_INCOMPLETE")
                        assert len(server.posts) == count + 1 and server.loaded == (loss == "load")
                    return

                if offline:
                    inquiry()
                    spent(drive)
                    send("ollamaask", **binding, id=drive, prompt="private-prompt", scope="question",
                         confirmation="ASK " + ADDRESS, refuse=True)
                    send("ollamaend", **binding, id=drive, refuse=True)
                    worker.stdin.close()
                    assert worker.wait(timeout=10) == 0
                    return

                for invalid in (dict(action="reload"), dict(action="unload"), dict(confirmation=ADDRESS),
                                dict(confirmation="LOAD " + ADDRESS + " "), dict(model=drive), dict(drive=model),
                                dict(id=model), dict(prompt="hidden-sentinel"), dict(keep_alive="1h"),
                                dict(context=context), dict(url=ADDRESS)):
                    identifier = inquiry()
                    send("ollamamemory", **dict(request(identifier), **invalid), refuse=True)
                    spent(identifier)
                identifier = inquiry()
                send("cancel")
                spent(identifier)

                # Each transition and each verified no-op rotates the consent token.
                token = change(inquiry(), "unload")
                token = change(token, "load")
                token = change(token, "load")
                server.mode = "delayed-unload"
                token = change(token, "unload")
                server.mode = "valid"
                assert len(server.posts) == 2
                prior = token
                token = change(token, "load")
                spent(prior)
                spent(token)

                # A new load review can open chat, but cannot submit any prompt.
                change(inquiry(), "unload")
                previous = inquiry()
                result = send("providerloaded", **binding, id=previous, engine="ollama",
                              followup="ollama", confirmation=ADDRESS)
                assert not server.loaded and result["loaded"] is False and "inquiry" not in result
                offer = ticket(result["load_review"])
                token = change(offer, "load")
                session = start(token)
                send("cancel")
                send("ollamaend", **binding, id=session, refuse=True)
                spent(token)

                # Ending a conversation is a local operation, including after a turn.
                # Only an independent typed decision can release the loaded model.
                session = start(inquiry())
                chat = send("ollamaturn", **binding, id=session, prompt="private-prompt")
                assert chat == dict(id=fresh(chat["id"]), vault_id=drive, model_id=model,
                                    turn=1, context=context, history=False)
                assert server.chats[-1]["messages"] == [dict(role="user", content="private-prompt")]
                offer = end(chat["id"])
                change(offer, "unload")
                assert not server.loaded
                send("ollamaend", **binding, id=chat["id"], refuse=True)
                send("ollamamemory", **request(offer, "unload"), refuse=True)
                change(inquiry(), "load")

                session = start(inquiry())
                offer = end(session)
                send("ollamamemory", **dict(request(offer, "unload"), confirmation=ADDRESS), refuse=True)
                send("ollamamemory", **request(offer, "unload"), refuse=True)
                assert server.loaded
                session = start(inquiry())
                end(session)
                send("ollamaend", **binding, id=session, refuse=True)
                send("ollamaturn", **binding, id=session, prompt="private-prompt", refuse=True)

                for invalid in (dict(drive=model), dict(model=drive), dict(id=model), dict(action="unload"),
                                dict(confirmation="UNLOAD " + ADDRESS), dict(prompt="private-prompt")):
                    session = start(inquiry())
                    fields = dict(**binding, id=session)
                    send("ollamaend", **dict(fields, **invalid), refuse=True)
                    send("ollamaend", **fields, refuse=True)

                # A new local review cannot inherit replaced trust from a chat.
                held = root / "revoked"
                manifest = store / "manifests/registry.ollama.ai/reliquary" / model / "latest"
                from gallery_ask import exercise as ask
                ask(root, server, send, inquiry, ticket, binding, context, pin, manifest)
                for target in (pin, manifest):
                    session = start(inquiry())
                    target.rename(held)
                    try:
                        shutil.copy2(held, target)
                        send("ollamaend", **binding, id=session, refuse=True)
                    finally:
                        held.replace(target)
                    send("ollamaend", **binding, id=session, refuse=True)
                session = start(inquiry())
                store.chmod(0o755)
                try:
                    send("ollamaend", **binding, id=session, refuse=True)
                finally:
                    store.chmod(0o700)
                send("ollamaend", **binding, id=session, refuse=True)
                assert server.loaded and len(server.chats) == 1

                # Keep the model resident across two independently approved chats.
                # Ending one chat must discard both sides of its transcript.
                posts = len(server.posts)
                session = start(inquiry())
                first = send("ollamaturn", **binding, id=session, prompt="private-prompt-first")
                assert first == dict(id=fresh(first["id"]), vault_id=drive, model_id=model,
                                     turn=1, context=context, history=False)
                offer = end(first["id"])
                session = start(offer)
                second = send("ollamaturn", **binding, id=session, prompt="private-prompt-second")
                assert second == dict(id=fresh(second["id"]), vault_id=drive, model_id=model,
                                      turn=1, context=context, history=False)
                assert [body["messages"] for body in server.chats[1:]] == [
                    [dict(role="user", content="private-prompt-first")],
                    [dict(role="user", content="private-prompt-second")],
                ]
                offer = end(second["id"])
                send("ollamachat", **binding, id=offer, confirmation="", refuse=True)
                send("ollamachat", **binding, id=offer, confirmation=ADDRESS, refuse=True)
                assert server.loaded and len(server.posts) == posts

                for mode in ("version", "remote-version", "remote-tag", "alias-tag", "error-tag",
                             "changed-tag", "missing-tag", "remote", "digest", "context"):
                    identifier = inquiry()
                    server.mode = mode
                    send("ollamamemory", **request(identifier, "unload"), metadata=True, refuse=True)
                    server.mode = "valid"
                    spent(identifier)

                for target in (pin, manifest):
                    identifier = inquiry()
                    target.rename(held)
                    try:
                        shutil.copy2(held, target)
                        send("ollamamemory", **request(identifier, "unload"), metadata=True, refuse=True)
                    finally:
                        held.replace(target)
                    spent(identifier)

                identifier = inquiry()
                server.during = lambda: pin.rename(held)
                try:
                    send("ollamamemory", **request(identifier, "unload"), metadata=True, refuse=True, mutation=True)
                    assert held.exists()
                finally:
                    server.during = None
                    if held.exists():
                        held.rename(pin)
                spent(identifier)

                identifier = inquiry()
                server.during = lambda: store.chmod(0o755)
                try:
                    send("ollamamemory", **request(identifier, "unload"), metadata=True, refuse=True, mutation=True)
                    assert store.stat().st_mode & 0o077
                finally:
                    server.during = None
                    store.chmod(0o700)
                spent(identifier)

                # Absence from both lists must never authorize a pull or a load.
                identifier = inquiry()
                server.loaded, server.mode = False, "missing-tag"
                send("ollamamemory", **request(identifier), metadata=True, refuse=True)
                server.mode = "valid"
                spent(identifier)

                # A successful POST is insufficient without a valid reply and verified state.
                for mode in ("wrong-model", "wrong-reason", "unfinished", "text", "error", "unchanged", "after-digest"):
                    identifier = inquiry()
                    server.mode, server.loaded, server.transitioned = mode, False, False
                    send("ollamamemory", **request(identifier), post=True, refuse=True)
                    server.mode = "valid"
                    spent(identifier)
                # Cancelling after dispatch cannot undo a provider change.
                # Drop the ticket, send no retry and require a new observation.
                identifier = inquiry()
                server.mode, server.loaded = "stalled", False
                count = len(server.posts)
                worker.stdin.write((json.dumps(dict(op="ollamamemory", **request(identifier))) + "\n").encode())
                assert server.received.wait(timeout=10)
                worker.send_signal(signal.SIGUSR1)
                try:
                    assert select.select([worker.stdout], [], [], 4)[0]
                    assert json.loads(worker.stdout.readline()) == {"error": "CHECK_INCOMPLETE"}
                finally:
                    server.resume.set()
                assert server.loaded and len(server.posts) == count + 1
                server.mode = "valid"
                spent(identifier)

                # No signal or cancel request. Losing the gallery pipe
                # must abandon an in-flight inspection proposal without
                # disclosing an observation, retrying, or renewing consent.
                question = dict(op="ollamaask", **binding, id=inquiry(), scope="models",
                                prompt="List my models", confirmation="MODELS " + ADDRESS)
                asks = len(server.asks)
                server.answers = [dict(action="list_models", input={})]
                lose_owner(question, "/api/chat", "CANCELLED")
                assert len(server.asks) == asks + 1

        run(True)
        assert not server.calls
        run(False)
        for loss in ("before", "load", "unload"):
            run(False, loss)
        assert not (state / "chat-history").exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery Ollama load, unload, chat handoff, scoped Ask, owner loss, trust and replay passed")
