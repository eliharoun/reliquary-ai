"""Gallery Ollama turns against a test-owned listener. No provider or inference."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import select
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from uuid import UUID

from gallery_loaded import write_loaded_ollama
from local_chat import weights

ADDRESS = "127.0.0.1:11434"
ANSWER = "visible�!"


@contextmanager
def chat_server(row):
    """Bind the fixed endpoint before any client starts. Never use a live service."""
    class Listener(ThreadingHTTPServer):
        allow_reuse_port = False

        def handle_error(self, request, client_address):
            self.calls.append("handler error")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def allowed(self, paths):
            self.server.calls.append(self.path)
            forbidden = ("Authorization", "Proxy-Authorization", "Cookie", "X-Api-Key", "Transfer-Encoding")
            if (self.path not in paths or self.headers.get("Host") != ADDRESS
                    or any(h in self.headers for h in forbidden)):
                self.server.calls.append("unexpected request")
                self.send_error(400)
                return False
            return True

        def headers_for(self, size, mime):
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(size))
            self.end_headers()

        def do_GET(self):
            if not self.allowed(("/api/version", "/api/tags", "/api/ps")):
                return
            assert "Content-Length" not in self.headers
            current = row.copy()
            if self.path == "/api/ps":
                if self.server.during:
                    self.server.during()
                if self.server.mode == "remote":
                    current["remote_host"] = "untrusted"
                if self.server.mode == "changed":
                    current["digest"] = "0" * 64
            doc = dict(version="0.35.1") if self.path == "/api/version" else dict(models=[current])
            payload = json.dumps(doc).encode()
            self.headers_for(len(payload), "application/json")
            self.wfile.write(payload)

        def do_POST(self):
            if not self.allowed(("/api/chat",)):
                return
            size = int(self.headers["Content-Length"])
            assert 0 < size <= 1 << 20
            self.server.chats.append(json.loads(self.rfile.read(size)))
            mode = self.server.mode
            tag = row["model"]
            chunks = ["<b>sample</b> ", "✨ reply"] if mode == "native" else ["visible\x1b!"]
            if mode == "inline":
                chunks = ["<th", "ink>hidden-sentinel</think>", "visible"]
            elif mode == "implicit":
                chunks = ["hidden-sentinel", "</TH", "INK>visible"]
            frames = []
            for text in chunks:
                message = dict(role="assistant", content=text, thinking="hidden-sentinel")
                if mode == "tool":
                    message["tool_calls"] = [{}]
                if mode == "refusal":
                    message["refusal"] = "hidden-sentinel"
                model = "other" if mode == "wrong-model" else tag
                frames.append(dict(model=model, message=message, done=False))
            final = dict(model=tag, message=dict(role="assistant", content=""), done=True, done_reason="stop")
            if mode == "length":
                final["done_reason"] = "length"
            elif mode == "conflict":
                final["message"]["done_reason"] = "length"
            elif mode == "message-error":
                final["message"]["error"] = "hidden-sentinel"

            def encode(frame):
                return json.dumps(frame, ensure_ascii=False).encode() + b"\n"

            part = b"".join(map(encode, frames))
            end = encode(final)
            if mode == "partial":
                end = b""
            elif mode == "trailing":
                end += part
            elif mode == "duplicate":
                part = b'{"done":false,"done":true}\n'
            self.headers_for(len(part) + len(end), "application/x-ndjson")
            self.wfile.write(part[:17])
            self.wfile.write(part[17:])
            self.wfile.flush()
            if mode == "owner-loss":
                # Withhold the stop frame. Only a client disconnect can
                # release this wait successfully, never a server-side close.
                self.connection.settimeout(12)
                self.server.awaiting_eof.set()
                try:
                    if self.connection.recv(1):
                        raise AssertionError("Unexpected request data during stalled turn")
                except ConnectionResetError:
                    pass
                self.server.disconnected.set()
                return
            stalled = mode == "stall" or (self.server.stall_second and len(self.server.chats) == 2)
            if stalled:
                self.server.started.set()
                if self.server.stall_marker is not None:
                    self.server.stall_marker.touch(exist_ok=False)
                self.server.resume.wait(timeout=15)
            try:
                self.wfile.write(end)
            except (BrokenPipeError, ConnectionResetError):
                if not stalled:
                    raise

    with Listener(("127.0.0.1", 11434), Handler) as server:
        server.calls, server.chats = [], []
        server.mode, server.during, server.stall_second = "valid", None, False
        server.stall_marker = None
        server.started, server.resume = threading.Event(), threading.Event()
        server.awaiting_eof, server.disconnected = threading.Event(), threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.resume.set()
            server.shutdown()
            thread.join()
            assert set(server.calls) <= {"/api/version", "/api/tags", "/api/ps", "/api/chat"}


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
    cli("settings", "set", "history", "on", "--yes")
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

    with chat_server(row) as server, subprocess.Popen(
        ["target/debug/examples/gallery"], env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
    ) as worker:
        def send(op, *, refuse=False, metadata=False, post=False, mutation=False,
                 interrupt=False, **fields):
            before, calls, chats = snapshot(), len(server.calls), len(server.chats)
            worker.stdin.write((json.dumps(dict(op=op, **fields)) + "\n").encode())
            deadline = time.monotonic() + 20
            parts = []
            if interrupt:
                assert server.started.wait(timeout=10)
                deadline = time.monotonic() + 4
                worker.send_signal(signal.SIGUSR1)
            while True:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([worker.stdout], [], [], remaining)[0], op
                line = worker.stdout.readline().decode()
                assert "hidden-sentinel" not in line and "secret-prompt" not in line
                if op in ("ollamachat", "ollamaturn"):
                    assert str(root) not in line and row["digest"] not in line
                reply = json.loads(line)
                if "delta" not in reply:
                    break
                delta = reply["delta"]
                assert post and op == "ollamaturn" and set(reply) == {"delta"}
                assert set(delta) == {"id", "text"} and delta["id"] == fields["id"]
                assert "\x1b" not in delta["text"]
                parts.append(delta["text"])
            assert time.monotonic() < deadline
            if not mutation:
                assert snapshot() == before, op
            if not metadata and not post:
                assert len(server.calls) == calls, (op, server.calls[calls:])
            assert len(server.chats) == chats + int(post), (op, server.calls[calls:])
            if refuse:
                assert "error" in reply and "result" not in reply, op
                assert not parts
                return
            assert "result" in reply, (op, reply.get("error"))
            if op == "cancel":
                assert reply == {"result": None}
            if post:
                assert "".join(parts) == ANSWER
            return reply["result"]

        listing = send("list", drive=drive)
        assert not listing["offline"] and listing["collection"]["id"] == drive

        def inquiry():
            found = send("discover", kind="ollama", folder=str(store))
            assert len(found["candidates"]) == 1
            review = send("providercheck", **binding, engine="ollama", mode="copy", index="0", context=context)
            provider = review["report"]["provider"]
            assert provider["weight_match"] and provider["tested_cli_version"] == "0.35.1"
            offer = review["inquiry"]
            assert offer["address"] == ADDRESS
            return dict(**binding, id=fresh(offer["id"]), confirmation=ADDRESS)

        def next_ticket(reply, turn):
            identifier = fresh(reply["id"])
            assert reply == dict(id=identifier, vault_id=drive, model_id=model, context=context,
                                 turn=turn, history=False)
            return dict(**binding, id=identifier)

        def start():
            fields = inquiry()
            begin = len(server.calls)
            reply = send("ollamachat", metadata=True, **fields)
            assert set(server.calls[begin:]) == {"/api/version", "/api/tags", "/api/ps"}
            return next_ticket(reply, 0)

        def spent(ticket):
            send("ollamaturn", **ticket, prompt="secret-prompt-replay", refuse=True)

        for change in (dict(confirmation="yes"), dict(confirmation=ADDRESS + " "), dict(model=drive),
                       dict(drive=model), dict(id=drive), dict(prompt="secret-prompt"), dict(url=ADDRESS)):
            fields = inquiry()
            send("ollamachat", **dict(fields, **change), refuse=True)
            send("ollamachat", **fields, refuse=True)
        fields = inquiry()
        send("cancel")
        send("ollamachat", **fields, refuse=True)

        ticket = start()
        prompts = ["secret-prompt", "secret-prompt-two"]
        messages = []
        for number, prompt in enumerate(prompts, 1):
            previous = ticket
            begin = len(server.calls)
            ticket = next_ticket(send("ollamaturn", **ticket, prompt=prompt, post=True), number)
            assert {"/api/version", "/api/tags", "/api/ps"} <= set(server.calls[begin:server.calls.index("/api/chat", begin)])
            messages.append(dict(role="user", content=prompt))
            assert server.chats[-1] == dict(model=row["model"], stream=True, options=dict(num_ctx=context),
                                           messages=messages)
            messages.append(dict(role="assistant", content=ANSWER))
        spent(previous)
        spent(ticket)
        ticket = start()
        send("cancel")
        spent(ticket)

        for change in (dict(prompt=""), dict(prompt="secret-prompt\u200f"),
                       dict(prompt="secret-prompt\u2028"), dict(prompt="secret-prompt\u061c"),
                       dict(turns=[]), dict(id=drive), dict(model=drive), dict(drive=model)):
            ticket = start()
            send("ollamaturn", **dict(ticket, prompt="secret-prompt") | change, refuse=True)
            spent(ticket)

        held = root / "revoked"
        ticket = start()
        pin.rename(held)
        try:
            shutil.copy2(held, pin)
            send("ollamaturn", **ticket, prompt="secret-prompt", metadata=True, refuse=True)
        finally:
            held.replace(pin)
        spent(ticket)

        # Revoke trust while the final loaded-model check is still answering.
        ticket = start()
        server.during = lambda: pin.rename(held)
        try:
            send("ollamaturn", **ticket, prompt="secret-prompt", refuse=True, metadata=True, mutation=True)
            assert held.exists()
        finally:
            server.during = None
            if held.exists():
                held.rename(pin)
        spent(ticket)

        # A store that became public during metadata validation loses consent.
        ticket = start()
        server.during = lambda: store.chmod(0o755)
        try:
            send("ollamaturn", **ticket, prompt="secret-prompt", refuse=True, metadata=True, mutation=True)
            assert store.stat().st_mode & 0o077
        finally:
            server.during = None
            store.chmod(0o700)
        spent(ticket)

        for mode in ("remote", "changed", "wrong-model", "tool", "refusal", "partial", "trailing", "duplicate",
                     "inline", "implicit", "length", "conflict", "message-error"):
            ticket = start()
            server.mode = mode
            send("ollamaturn", **ticket, prompt="secret-prompt", metadata=True, refuse=True,
                 post=mode not in ("remote", "changed"))
            server.mode = "valid"
            spent(ticket)

        ticket = start()
        server.mode = "stall"
        try:
            send("ollamaturn", **ticket, prompt="secret-prompt", post=True, refuse=True, interrupt=True)
        finally:
            server.resume.set()
            server.mode = "valid"
        spent(ticket)
        ticket = start()
        ticket = next_ticket(send("ollamaturn", **ticket, prompt="secret-prompt-new", post=True), 1)
        assert server.chats[-1]["messages"] == [dict(role="user", content="secret-prompt-new")]
        for turn in range(2, 17):
            ticket = next_ticket(send("ollamaturn", **ticket, prompt=f"turn {turn}", post=True), turn)
            assert len(server.chats[-1]["messages"]) == 2 * turn - 1
        # A seventeenth send cannot disclose anything, even with a valid ID.
        send("ollamaturn", **ticket, prompt="secret-prompt-over-limit", refuse=True)
        spent(ticket)
        # The gallery can disappear without sending SIGUSR1. A stalled
        # response must lose its socket and ticket before the normal timeout.
        ticket = start()
        before, count = snapshot(), len(server.chats)
        server.mode = "owner-loss"
        request = dict(op="ollamaturn", **ticket, prompt="secret-prompt-owner-loss")
        worker.stdin.write((json.dumps(request) + "\n").encode())
        try:
            assert server.awaiting_eof.wait(timeout=10)
            assert not server.disconnected.is_set()
            calls = server.calls.copy()
            assert calls[-1] == "/api/chat" and len(server.chats) == count + 1
            deadline = time.monotonic() + 4
            worker.stdin.close()
            assert server.disconnected.wait(timeout=4), "Worker retained a stalled response after owner EOF"
            assert worker.wait(timeout=max(0, deadline - time.monotonic())) == 0
            assert json.loads(worker.stdout.read()) == {"error": "CANCELLED"}
            assert server.calls == calls and len(server.chats) == count + 1
            assert snapshot() == before
        finally:
            if worker.poll() is None:
                worker.kill()
                worker.wait(timeout=5)
    assert not (state / "chat-history").exists()
    for path in root.rglob("*"):
        if path.is_file():
            assert b"secret-prompt" not in path.read_bytes()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve())
    print("Gallery Ollama consent, streamed turns, trust rechecks, cancellation, owner loss and replay passed")
