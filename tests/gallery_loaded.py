"""Check provider inventory consent against fixed, test-owned loopback listeners only."""
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time
import tempfile
import threading
from uuid import UUID

from gallery_provider import write_ollama
from local_chat import weights


ENDPOINTS = {"lmstudio": (1234, "/api/v1/models"), "ollama": (11434, "/api/ps")}
LM_CHAT = "/v1/chat/completions"
LM_ASK_SUPPORTED = sys.platform == "darwin" and platform.machine() == "arm64"
CHAT_CHECKS = ("/api/version", "/api/tags", "/api/ps")


def lm_row(folder, context=4096):
    weight, = folder.glob("*.gguf")
    instance = dict(id="fixture-loaded-id", config=dict(context_length=context))
    return dict(type="llm", publisher=folder.parent.name, key=f"{folder.parent.name}/{folder.name}",
                format="gguf", size_bytes=weight.stat().st_size, loaded_instances=[instance])


def write_loaded_ollama(root, model_id, payload, context=4096):
    temporary = root / write_ollama(root, payload)
    slug = "reliquary/" + model_id
    manifest = root / "manifests/registry.ollama.ai" / slug / "latest"
    manifest.parent.mkdir(parents=True, exist_ok=True)
    temporary.replace(manifest)
    tag = slug + ":latest"
    return dict(name=tag, model=tag, digest=sha256(manifest.read_bytes()).hexdigest(),
                size=len(payload), context_length=context)


@contextmanager
def inventory_server(engine, row, *, lm_ask=False):
    """Fail before starting any client if the provider's fixed port is already in use."""
    port, path = ENDPOINTS[engine]
    address = f"127.0.0.1:{port}"

    class Listener(ThreadingHTTPServer):
        allow_reuse_port = False

        def handle_error(self, request, client_address):
            self.calls.append("handler error")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            self.server.calls.append(self.path)
            forbidden = ("Authorization", "Proxy-Authorization", "Cookie", "X-Api-Key",
                         "Content-Length", "Transfer-Encoding")
            allowed = CHAT_CHECKS if engine == "ollama" and self.server.chat_check else (path,)
            if self.path not in allowed or self.headers.get("Host") != address or any(h in self.headers for h in forbidden):
                self.server.calls.append("unexpected request")
                self.send_error(400)
                return
            if self.server.during:
                self.server.during()
            doc = dict(version="0.35.1") if self.path == "/api/version" else dict(models=self.server.rows)
            self.reply(doc)

        def reply(self, doc):
            payload = json.dumps(doc).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            if self.server.stall_at == len(self.server.calls):
                # Withhold one byte from an inventory or structured reply.
                self.wfile.write(payload[:-1])
                self.wfile.flush()
                self.connection.settimeout(12)
                self.server.waiting.set()
                try:
                    assert self.connection.recv(1) == b""
                except ConnectionResetError:
                    pass
                self.server.closed.set()
                return
            self.wfile.write(payload)

        def do_POST(self):
            if not (engine == "lmstudio" and lm_ask and self.path == LM_CHAT and self.server.answers):
                self.server.calls.append("unexpected POST")
                self.send_error(405)
                return
            self.server.calls.append(self.path)
            assert self.headers.get("Host") == address
            assert not any(k in self.headers for k in ("Authorization", "Proxy-Authorization", "Cookie",
                                                       "X-Api-Key", "Transfer-Encoding"))
            size = int(self.headers["Content-Length"])
            assert 0 < size < 65536
            body = json.loads(self.rfile.read(size))
            assert set(body) == {"model", "messages", "temperature", "stream", "response_format"}
            assert body["model"] == row["loaded_instances"][0]["id"]
            assert body["temperature"] == 0 and body["stream"] is False
            assert body["response_format"]["type"] == "json_schema"
            assert body["response_format"]["json_schema"]["strict"] is True
            self.server.asks.append(body)
            answer = self.server.answers.pop(0)
            if self.server.after_post:
                self.server.after_post()
            if isinstance(answer, Path):
                # Native cancellation fixture. Only signal a stall once we
                # have received the complete question. Never send a reply.
                answer.touch(exist_ok=False)
                self.connection.settimeout(15)
                try:
                    assert self.connection.recv(1) == b""
                except ConnectionResetError:
                    pass
                self.server.disconnected.add(answer)
                return
            message = dict(role="assistant", content=json.dumps(answer), reasoning_content="hidden-sentinel")
            self.reply(dict(model=body["model"], choices=[dict(finish_reason="stop", message=message)]))

    with Listener(("127.0.0.1", port), Handler) as server:
        server.calls = []
        server.stall_at = None
        server.waiting, server.closed = threading.Event(), threading.Event()
        server.rows = [row]
        server.answers, server.asks = [], []
        server.disconnected = set()
        server.after_post = None
        server.during = None
        server.chat_check = False
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()
            allowed = CHAT_CHECKS if engine == "ollama" else ((path, LM_CHAT) if lm_ask else (path,))
            assert all(call in allowed for call in server.calls), "Unexpected provider traffic"


def exercise(root, expiry=False):
    vault, state = root / "vault", root / "state"
    env = dict(HOME=str(root), RELIQUARY_HOME=str(state))

    def cli(*args):
        result = subprocess.run(
            ["target/debug/rlq", "--vault", vault, "--json", "--offline", *args],
            stdin=subprocess.DEVNULL, capture_output=True, env=env, check=True, timeout=45,
        )
        return json.loads(result.stdout)["data"]

    def snapshot():
        return {p: (p.lstat().st_ino, p.lstat().st_mtime_ns) for p in root.rglob("*")}

    drive = cli("vault", "create", "--yes")["vault_id"]
    source = root / "sample"
    source.mkdir()
    payload = weights()
    (source / "model.gguf").write_bytes(payload)
    model = cli("add", source, "--source", "folder-chat", "--yes")["model_id"]
    pin, = state.glob(f"*-{model}.pin")
    lm = root / "library"
    folder = lm / "publisher" / "sample"
    folder.mkdir(parents=True, mode=0o700)
    lm.chmod(0o700)
    folder.parent.chmod(0o700)
    weight = folder / "sample.gguf"
    weight.write_bytes(payload)
    ollama = root / "ollama"
    ollama.mkdir(mode=0o700)
    context = 512
    stores = {"lmstudio": lm, "ollama": ollama}
    rows = {"lmstudio": lm_row(folder, context),
            "ollama": write_loaded_ollama(ollama, model, payload, context)}

    # Acquire both ports before any worker starts. Never fall back to a running service.
    with inventory_server("lmstudio", rows["lmstudio"], lm_ask=LM_ASK_SUPPORTED) as studio, \
            inventory_server("ollama", rows["ollama"]) as local:
        servers = {"lmstudio": studio, "ollama": local}
        seen = set()

        def traffic():
            return {name: list(server.calls) for name, server in servers.items()}

        def run(offline, disconnect=None):
            child_env = dict(env, RELIQUARY_OFFLINE="1") if offline else env
            with subprocess.Popen(
                ["target/debug/examples/gallery"], env=child_env, text=True,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            ) as worker:
                def send(op, *, refuse=False, contact=None, mutation=False, asks=0, **fields):
                    before, expected = snapshot(), traffic()
                    if asks:
                        path = ENDPOINTS["lmstudio"][1]
                        expected["lmstudio"].extend([path, LM_CHAT, path] * asks)
                    elif contact == "chat":
                        expected["ollama"].extend(CHAT_CHECKS)
                    elif contact:
                        expected[contact].append(ENDPOINTS[contact][1])
                    print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
                    line = worker.stdout.readline()
                    assert traffic() == expected, (op, contact, traffic())
                    if not mutation:
                        assert snapshot() == before
                    if op in ("providercheck", "lmstudiofolder", "providerloaded", "lmstudioask"):
                        assert all(word not in line for word in (
                            str(root), "fixture-loaded-id", "hidden-sentinel", "publisher/sample",
                            "private-prompt", "replacement-instance",
                            rows["ollama"]["digest"], "registry.ollama.ai", "sample.gguf",
                        ))
                    result = json.loads(line)
                    if refuse:
                        assert "error" in result and "result" not in result, op
                        return result["error"]
                    assert "result" in result, (op, result.get("error"))
                    return result["result"]

                listing = send("list", drive=drive)
                assert listing["offline"] is offline and listing["collection"]["id"] == drive

                def fresh(identifier):
                    assert UUID(identifier).version == 7 and str(UUID(identifier)) == identifier
                    assert identifier not in seen
                    seen.add(identifier)
                    return identifier

                def preview(engine, *, match=True, eligible=True, direct=False, requested=context):
                    port, _ = ENDPOINTS[engine]
                    request = dict(drive=drive, model=model, context=requested, mode="copy")
                    if direct:
                        assert engine == "lmstudio"
                        result = send("lmstudiofolder", folder=str(folder), **request)
                    else:
                        found = send("discover", kind=engine, folder=str(stores[engine]))
                        assert len(found["candidates"]) == 1
                        result = send("providercheck", engine=engine, index="0", **request)
                    report = result["report"]
                    assert report["provider"]["weight_match"] is match
                    assert not report["provider"]["import_approved"] and not report["execution"] and not report["history"]
                    if offline or not match or not eligible:
                        assert "inquiry" not in result and "can_ask_lm" not in result
                        return None
                    if LM_ASK_SUPPORTED and engine == "lmstudio" and folder.stat().st_mode & 0o077 == 0:
                        assert result["can_ask_lm"] is True
                    else:
                        assert "can_ask_lm" not in result
                    offer = result["inquiry"]
                    address = f"127.0.0.1:{port}"
                    assert set(offer) == {"id", "address"} and offer["address"] == address
                    return dict(id=fresh(offer["id"]), drive=drive, model=model, engine=engine, confirmation=address)

                if disconnect is not None:
                    offer = preview("lmstudio", direct=disconnect == 2)
                    question = dict(op="lmstudioask", id=offer["id"], drive=drive, model=model,
                                    scope="models", confirmation="MODELS 127.0.0.1:1234", prompt="List my models")
                    expected, before = traffic(), snapshot()
                    path = ENDPOINTS["lmstudio"][1]
                    studio.stall_at = len(studio.calls) + disconnect
                    expected["lmstudio"].extend([path, LM_CHAT, path][:disconnect])
                    studio.waiting.clear()
                    studio.closed.clear()
                    asks = len(studio.asks)
                    if disconnect > 1:
                        studio.answers.append(dict(action="list_models", input={}))
                    try:
                        print(json.dumps(question), file=worker.stdin, flush=True)
                        assert studio.waiting.wait(timeout=10) and not studio.closed.is_set()
                        deadline = time.monotonic() + 4
                        worker.stdin.close()
                        assert studio.closed.wait(timeout=4), "LM Studio Ask continued after gallery EOF"
                        assert worker.wait(timeout=max(0, deadline - time.monotonic())) == 0
                        assert json.loads(worker.stdout.read()) == {"error": "CANCELLED"}
                        assert traffic() == expected and not studio.answers
                        assert len(studio.asks) == asks + int(disconnect > 1)
                        assert snapshot() == before
                    finally:
                        studio.stall_at = None
                        if worker.poll() is None:
                            worker.kill()
                            worker.wait(timeout=5)
                    return

                def spent(fields):
                    assert send("providerloaded", refuse=True, **fields) == "PLAN_USED"

                def studio_mismatch():
                    # A differing context is advisory only and spends the original
                    # inquiry. A correction needs another local comparison and GET.
                    engine = "lmstudio"
                    original = rows[engine]
                    observed = 128
                    mismatch = lm_row(folder, observed)
                    instance, = mismatch["loaded_instances"]
                    try:
                        studio.rows = [mismatch]
                        for direct in (False, True):
                            fields = preview(engine, direct=direct)
                            reply = send("providerloaded", contact=engine, **fields)
                            assert reply == dict(id=fields["id"], vault_id=drive, model_id=model,
                                                 engine=engine, context=context, inventory_match=False,
                                                 observed_context=observed, execution=False, history=False)
                            spent(fields)
                            send("lmstudioask", id=fields["id"], drive=drive, model=model, scope="question",
                                 confirmation="ASK " + fields["confirmation"], prompt="private-prompt", refuse=True)
                            corrected = preview(engine, direct=direct, requested=observed)
                            reply = send("providerloaded", contact=engine, **corrected)
                            assert reply == dict(id=corrected["id"], vault_id=drive, model_id=model,
                                                 engine=engine, context=observed, inventory_match=True,
                                                 execution=False, history=False)
                            spent(corrected)

                        alias = dict(mismatch, key="publisher/other")
                        invalid = [[mismatch, mismatch], [original, mismatch], [mismatch, alias],
                                   [dict(mismatch, loaded_instances=[instance, instance])],
                                   [dict(mismatch, variants=["a","b"], selected_variant="a")],
                                   [dict(mismatch, remote_host="hidden-sentinel")],
                                   [dict(mismatch, size_bytes=len(payload) + 1)],
                                   [dict(mismatch, publisher="other")]]
                        for value in (None, 0, -1, True, "128", 1.5, 1 << 32):
                            invalid.append([lm_row(folder, value)])
                        for bad in invalid:
                            studio.rows = bad
                            fields = preview(engine)
                            send("providerloaded", contact=engine, refuse=True, **fields)
                            spent(fields)

                        # Identical bytes at a different inode still invalidate
                        # the approved comparison while its GET is in flight.
                        studio.rows = [mismatch]
                        held = root / "held-lm-weight"
                        def swap():
                            weight.rename(held)
                            shutil.copy2(held, weight)

                        fields = preview(engine)
                        studio.during = swap
                        try:
                            send("providerloaded", contact=engine, refuse=True, mutation=True, **fields)
                        finally:
                            studio.during = None
                            held.replace(weight)
                        spent(fields)
                    finally:
                        studio.rows = [original]

                def followup(engine, tested):
                    for invalid in (None, True, "memory", "", "Ollama", "lmstudio"):
                        fields = preview(engine)
                        send("providerloaded", followup=invalid, refuse=True, **fields)
                        spent(fields)
                    if expiry and engine == "ollama" and tested != "0.35.1":
                        raise RuntimeError("The expiry check requires the tested Ollama CLI")
                    if engine != "ollama" or tested != "0.35.1":
                        fields = preview(engine)
                        send("providerloaded", followup="ollama", refuse=True, **fields)
                        spent(fields)
                        return

                    # Only the approved Ollama follow-up may describe a different
                    # context. It spends the inquiry without granting another one.
                    row = rows[engine]
                    mismatch = dict(row, context_length=4096)
                    alias = dict(mismatch, name="other:latest", model="other:latest")
                    try:
                        local.rows = [mismatch]
                        fields = preview(engine)
                        send("providerloaded", contact=engine, refuse=True, **fields)
                        spent(fields)
                        fields = preview(engine)
                        reply = send("providerloaded", contact=engine, followup="ollama", **fields)
                        assert reply == dict(id=fields["id"], vault_id=drive, model_id=model,
                                             engine=engine, context=context, inventory_match=False,
                                             observed_context=4096, execution=False, history=False)
                        assert send("providerloaded", followup="ollama", refuse=True, **fields) == "PLAN_USED"
                        send("ollamachat", refuse=True, **{k: v for k, v in fields.items() if k != "engine"})

                        # Confirmed absence permits only a separate typed load.
                        # Even the fresh ID must never grant another GET, chat,
                        # Ask preview, question, or unload.
                        local.rows = []
                        for op, extra in [
                            ("providerloaded", dict(engine=engine, confirmation="127.0.0.1:11434")),
                            ("ollamachat", dict(confirmation="127.0.0.1:11434")),
                            ("askpreview", dict(engine=engine, scope="question", prompt="private-prompt")),
                            ("ollamaask", dict(scope="question", prompt="private-prompt",
                                               confirmation="ASK 127.0.0.1:11434")),
                            ("ollamamemory", dict(action="unload", confirmation="UNLOAD 127.0.0.1:11434")),
                            ("ollamamemory", dict(action="load", confirmation="127.0.0.1:11434")),
                            ("cancel", {}),
                        ]:
                            fields = preview(engine)
                            reply = send("providerloaded", contact=engine, followup="ollama", **fields)
                            identifier = fresh(reply["load_review"]["id"])
                            assert reply == dict(id=fields["id"], vault_id=drive, model_id=model,
                                                 engine=engine, context=context, inventory_match=False,
                                                 loaded=False, execution=False, history=False,
                                                 load_review=dict(id=identifier, address=fields["confirmation"]))
                            if op == "cancel":
                                send(op)
                            else:
                                send(op, drive=drive, model=model, id=identifier, refuse=True, **extra)
                            send("ollamamemory", drive=drive, model=model, id=identifier, action="load",
                                 confirmation="LOAD 127.0.0.1:11434", refuse=True)
                            spent(fields)
                        fields = preview(engine)
                        held_pin = root / "absent-check.pin"
                        local.during = lambda: pin.rename(held_pin)
                        try:
                            send("providerloaded", contact=engine, followup="ollama",
                                 refuse=True, mutation=True, **fields)
                        finally:
                            local.during = None
                            held_pin.rename(pin)
                        spent(fields)
                        invalid_rows = [[mismatch, mismatch], [row, mismatch], [alias],
                                        [mismatch, alias], [dict(mismatch, digest="a" * 64)],
                                        [dict(mismatch, remote_host="hidden-sentinel")],
                                        [dict(mismatch, size=0)]]
                        for key in ("context_length", "name", "model", "digest"):
                            invalid_rows.append([{k: v for k, v in mismatch.items() if k != key}])
                        for bad in (None, 0, -1, True, "4096", 1.5, 1 << 32):
                            invalid_rows.append([dict(mismatch, context_length=bad)])
                        for invalid in invalid_rows:
                            local.rows = invalid
                            fields = preview(engine)
                            send("providerloaded", contact=engine, followup="ollama", refuse=True, **fields)
                            spent(fields)
                    finally:
                        local.rows = [row]

                    def offer(delay=0):
                        fields = preview(engine)
                        if delay:
                            time.sleep(delay)
                        reply = send("providerloaded", contact=engine, followup="ollama", **fields)
                        identifier = fresh(reply["inquiry"]["id"])
                        assert reply == dict(id=fields["id"], vault_id=drive, model_id=model,
                                             engine=engine, context=context, history=False, execution=False,
                                             inventory_match=True, inquiry=dict(id=identifier, address=fields["confirmation"]))
                        return fields, dict(id=identifier, drive=drive, model=model)

                    if expiry:
                        # Wait past the original five minutes, but less than five
                        # minutes after the inventory check. Never alter the clock.
                        old, new = offer(delay=45)
                        time.sleep(260)
                        assert send("ollamachat", **new, confirmation=old["confirmation"],
                                    refuse=True) == "PLAN_EXPIRED"
                        spent(dict(old, **new))
                        print("Original five-minute review expired without a service request", flush=True)
                    old, new = offer()
                    send("providerloaded", followup="ollama", refuse=True, **old)
                    spent(dict(old, **new))
                    for flags in ({}, {"followup": "ollama"}):
                        old, new = offer()
                        # A follow-up cannot be exchanged for another inventory token.
                        send("providerloaded", **dict(old, **new), **flags, refuse=True)
                        spent(dict(old, **new))
                    old, new = offer()
                    send("cancel")
                    send("ollamachat", **new, confirmation=old["confirmation"], refuse=True)
                    for op, extra in (("ollamamemory", dict(action="load")),
                                      ("ollamaask", dict(scope="inventory", prompt="private")),
                                      ("ollamaturn", dict(prompt="private"))):
                        old, new = offer()
                        if op != "ollamaturn":
                            extra["confirmation"] = old["confirmation"]
                        send(op, **new, **extra, refuse=True)
                        spent(dict(old, **new))
                    old, new = offer()
                    send("ollamachat", **new, confirmation="yes", refuse=True)
                    old, new = offer()
                    held = pin.rename(root / "held-provider-pin")
                    try:
                        send("ollamachat", **new, confirmation=old["confirmation"], refuse=True)
                    finally:
                        held.rename(pin)
                    spent(dict(old, **new))
                    old, new = offer()
                    local.chat_check = True
                    try:
                        state = send("ollamamemory", **new, action="load",
                                     confirmation="LOAD " + old["confirmation"], contact="chat")
                    finally:
                        local.chat_check = False
                    assert state == dict(id=new["id"], vault_id=drive, model_id=model, context=context,
                                         history=False, changed=False, loaded=True,
                                         inquiry=dict(id=fresh(state["inquiry"]["id"]), address=old["confirmation"]))
                    send("cancel")
                    old, new = offer()
                    local.chat_check = True
                    try:
                        chat = send("ollamachat", **new, confirmation=old["confirmation"], contact="chat")
                    finally:
                        local.chat_check = False
                    assert chat == dict(id=fresh(chat["id"]), vault_id=drive, model_id=model,
                                        context=context, turn=0, history=False)
                    send("cancel")
                    send("ollamachat", **new, confirmation=old["confirmation"], refuse=True)

                for engine, server in servers.items():
                    port, _ = ENDPOINTS[engine]
                    address = f"127.0.0.1:{port}"
                    unchecked = send("providercheck", drive=drive, model=model, engine=engine, mode="copy")
                    assert "inquiry" not in unchecked and "can_ask_lm" not in unchecked
                    if engine == "lmstudio":
                        direct = preview(engine, direct=True)
                        if not offline:
                            send("providerloaded", contact=engine, **direct)
                            spent(direct)
                            direct = preview(engine, direct=True)
                            prior = root / "prior-direct"
                            folder.rename(prior)
                            shutil.copytree(prior, folder)
                            send("providerloaded", refuse=True, **direct)
                            spent(direct)
                            shutil.rmtree(folder)
                            prior.rename(folder)
                            studio_mismatch()
                    if offline:
                        send("lmstudioask", id=model, drive=drive, model=model, scope="question",
                             confirmation="ASK 127.0.0.1:1234", prompt="private-prompt", refuse=True)
                        preview(engine)
                        send("providerloaded", id=model, drive=drive, model=model, engine=engine,
                             confirmation=address, refuse=True)
                        send("providerloaded", id=model, drive=drive, model=model, engine=engine,
                             confirmation=address, followup="ollama", refuse=True)
                        send("ollamachat", id=model, drive=drive, model=model, confirmation=address, refuse=True)
                        send("ollamamemory", id=model, drive=drive, model=model, action="load",
                             confirmation="LOAD " + address, refuse=True)
                        send("ollamaturn", id=model, drive=drive, model=model, prompt="private", refuse=True)
                        continue
                    followup(engine, unchecked["report"]["provider"].get("tested_cli_version"))
                    if engine == "lmstudio" and LM_ASK_SUPPORTED:
                        from gallery_lm_ask import exercise as ask_lm
                        ask_lm(root, studio, send, preview, drive, model, context, pin, weight)
                        folder.chmod(0o755)
                        try:
                            token = preview(engine)
                            send("lmstudioask", id=token["id"], drive=drive, model=model, scope="question",
                                 confirmation="ASK 127.0.0.1:1234", prompt="private-prompt", refuse=True)
                            spent(token)
                        finally:
                            folder.chmod(0o700)
                    else:
                        token = preview(engine)
                        send("lmstudioask", id=token["id"], drive=drive, model=model, scope="question",
                             confirmation="ASK 127.0.0.1:1234", prompt="private-prompt", refuse=True)
                        spent(token)
                    # No chat may start from another provider or from an
                    # inventory form that includes a prompt in its approval.
                    fields = preview(engine)
                    start = {k: v for k, v in fields.items() if k != "engine"}
                    if engine == "ollama":
                        start["prompt"] = "private"
                    send("ollamachat", refuse=True, **start)
                    spent(fields)
                    fields = preview(engine)
                    # The inventory phrase cannot authorize changing memory.
                    memory = {k: v for k, v in fields.items() if k != "engine"}
                    send("ollamamemory", refuse=True, action="load", **memory)
                    spent(fields)
                    fields = preview(engine)
                    send("cancel")
                    spent(fields)
                    fields = preview(engine)
                    send("list", drive=drive)
                    spent(fields)
                    for change in (dict(id=model), dict(drive=model), dict(model=drive),
                                   dict(engine="ollama" if engine == "lmstudio" else "lmstudio"),
                                   dict(confirmation="yes"), dict(confirmation=address + " "),
                                   dict(confirmation=None), dict(url="https://example.invalid"),
                                   dict(context=context), dict(prompt="private")):
                        fields = preview(engine)
                        send("providerloaded", refuse=True, **dict(fields, **change))
                        spent(fields)
                    fields = preview(engine)
                    send("providerloaded", refuse=True, **{k: v for k, v in fields.items() if k != "confirmation"})
                    spent(fields)
                    fields = preview(engine)
                    original = root / ("held-" + engine)
                    selected = folder if engine == "lmstudio" else ollama
                    selected.rename(original)
                    shutil.copytree(original, selected)
                    send("providerloaded", refuse=True, **fields)
                    spent(fields)
                    fields = preview(engine)
                    revoked = root / "revoked"
                    pin.rename(revoked)
                    send("providerloaded", refuse=True, **fields)
                    revoked.rename(pin)
                    spent(fields)

                    # A replacement invalidates the review even with identical bytes.
                    for target in (pin, weight if engine == "lmstudio" else
                                   ollama / "manifests/registry.ollama.ai/reliquary" / model / "latest"):
                        fields = preview(engine)
                        target.rename(revoked)
                        shutil.copy2(revoked, target)
                        send("providerloaded", refuse=True, **fields)
                        spent(fields)
                        revoked.replace(target)

                    fields = preview(engine)
                    reply = send("providerloaded", contact=engine, **fields)
                    assert reply == dict(id=fields["id"], vault_id=drive, model_id=model, engine=engine,
                                         context=context, inventory_match=True, execution=False, history=False)
                    subprocess.run(["node", "--input-type=module", "-e", """
                        import {providerLoadedMatches} from './desktop/run-check.mjs'
                        import {readFileSync} from 'node:fs'
                        import {strictEqual} from 'node:assert'
                        const [reply, fields] = JSON.parse(readFileSync(0))
                        strictEqual(providerLoadedMatches(reply, fields), true)
                    """], input=json.dumps([reply, dict(fields, context=context)]), text=True, check=True, timeout=10)
                    spent(fields)

                    # Even a successful inventory request is never a chat grant.
                    send("ollamachat", refuse=True, **{k: v for k, v in fields.items() if k != "engine"})
                    send("ollamaturn", id=fields["id"], drive=drive, model=model, prompt="private", refuse=True)
                    row = rows[engine]
                    failures = [[], [row, row], [dict(row, remote_host="hidden-sentinel")]]
                    if engine == "lmstudio":
                        failures += [[dict(row, **change)] for change in (
                            dict(loaded_instances=[]), dict(loaded_instances=[dict(id="fixture-loaded-id")]),
                            dict(size_bytes=len(payload) + 1), dict(key="publisher/other"),
                            dict(publisher="other"), dict(format="unknown"), dict(type="embedding"),
                        )]
                    else:
                        failures += [[dict(row, **change)] for change in (
                            dict(digest="a" * 64), dict(name="other"), dict(model="other"),
                            dict(context_length=128), dict(size=0),
                        )]
                    for invalid in failures:
                        server.rows = invalid
                        fields = preview(engine)
                        send("providerloaded", contact=engine, refuse=True, **fields)
                        spent(fields)
                    server.rows = [row]
                    # Recheck the reviewed provider file even after the request has left.
                    reviewed = weight if engine == "lmstudio" else (
                        ollama / "manifests/registry.ollama.ai/reliquary" / model / "latest"
                    )
                    def replace_reviewed():
                        reviewed.rename(revoked)
                        shutil.copy2(revoked, reviewed)

                    fields = preview(engine)
                    server.during = replace_reviewed
                    send("providerloaded", contact=engine, refuse=True, mutation=True, **fields)
                    server.during = None
                    revoked.replace(reviewed)
                    spent(fields)
                    # An otherwise correct response cannot outlive model trust.
                    fields = preview(engine)
                    server.during = lambda: pin.rename(revoked)
                    send("providerloaded", contact=engine, refuse=True, mutation=True, **fields)
                    server.during = None
                    revoked.rename(pin)
                    spent(fields)

                weight.write_bytes(payload[:-1] + b"x")
                preview("lmstudio", match=False)
                weight.write_bytes(payload)
                if not offline:
                    # A digest match alone cannot identify a unique loaded target.
                    (folder / "README.md").write_text("extra file")
                    preview("lmstudio", eligible=False)
                    manifest = ollama / "manifests/registry.ollama.ai/reliquary" / model / "latest"
                    original = manifest.read_bytes()
                    metadata = json.loads(original)
                    metadata["layers"].append(dict(metadata["layers"][0], mediaType="unknown"))
                    manifest.write_text(json.dumps(metadata))
                    preview("ollama", eligible=False)
                    metadata = json.loads(original)
                    metadata["nested"] = {"remote_host": "hidden-sentinel"}
                    manifest.write_text(json.dumps(metadata))
                    preview("ollama", eligible=False)
                    manifest.write_bytes(original)
                    manifest.rename(ollama / "manifests/registry.example/user/sample/latest")
                    preview("ollama", eligible=False)
                worker.stdin.close()
                assert worker.wait(timeout=10) == 0

        run(offline=True)
        assert not studio.calls and not local.calls
        if LM_ASK_SUPPORTED:
            for phase in (1, 2, 3):
                run(offline=False, disconnect=phase)
        if "--owner-only" not in sys.argv:
            run(offline=False)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), expiry=sys.argv[1:] == ["--expiry"])
    if "--owner-only" in sys.argv:
        assert LM_ASK_SUPPORTED
        print("LM Studio Ask stopped on owner loss during both inventory reads and reply")
    else:
        print("Gallery inventory-only requests, consent, revocation, metadata refusal and replay passed")
