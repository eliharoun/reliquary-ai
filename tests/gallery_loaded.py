"""Check provider inventory consent against fixed, test-owned loopback listeners only."""
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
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
def inventory_server(engine, row):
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
            payload = json.dumps(doc).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def do_POST(self):
            self.server.calls.append("POST")
            self.send_error(405)

    with Listener(("127.0.0.1", port), Handler) as server:
        server.calls = []
        server.rows = [row]
        server.during = None
        server.chat_check = False
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()
            allowed = CHAT_CHECKS if engine == "ollama" else (path,)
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
    folder.mkdir(parents=True)
    weight = folder / "sample.gguf"
    weight.write_bytes(payload)
    ollama = root / "ollama"
    ollama.mkdir(mode=0o700)
    context = 512
    stores = {"lmstudio": lm, "ollama": ollama}
    rows = {"lmstudio": lm_row(folder, context),
            "ollama": write_loaded_ollama(ollama, model, payload, context)}

    # Acquire both ports before any worker starts. Never fall back to a running service.
    with inventory_server("lmstudio", rows["lmstudio"]) as studio, inventory_server("ollama", rows["ollama"]) as local:
        servers = {"lmstudio": studio, "ollama": local}
        seen = set()

        def traffic():
            return {name: list(server.calls) for name, server in servers.items()}

        def run(offline):
            child_env = dict(env, RELIQUARY_OFFLINE="1") if offline else env
            with subprocess.Popen(
                ["target/debug/examples/gallery"], env=child_env, text=True,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            ) as worker:
                def send(op, *, refuse=False, contact=None, mutation=False, **fields):
                    before, expected = snapshot(), traffic()
                    if contact == "chat":
                        expected["ollama"].extend(CHAT_CHECKS)
                    elif contact:
                        expected[contact].append(ENDPOINTS[contact][1])
                    print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
                    line = worker.stdout.readline()
                    assert traffic() == expected, (op, contact, traffic())
                    if not mutation:
                        assert snapshot() == before
                    if op in ("providercheck", "providerloaded"):
                        assert all(word not in line for word in (
                            str(root), "fixture-loaded-id", "hidden-sentinel", "publisher/sample",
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

                def preview(engine, *, match=True, eligible=True):
                    port, _ = ENDPOINTS[engine]
                    found = send("discover", kind=engine, folder=str(stores[engine]))
                    assert len(found["candidates"]) == 1
                    request = dict(drive=drive, model=model, engine=engine, context=context, mode="copy", index="0")
                    result = send("providercheck", **request)
                    report = result["report"]
                    assert report["provider"]["weight_match"] is match
                    assert not report["provider"]["import_approved"] and not report["execution"] and not report["history"]
                    if offline or not match or not eligible:
                        assert "inquiry" not in result
                        return None
                    offer = result["inquiry"]
                    address = f"127.0.0.1:{port}"
                    assert set(offer) == {"id", "address"} and offer["address"] == address
                    return dict(id=fresh(offer["id"]), drive=drive, model=model, engine=engine, confirmation=address)

                def spent(fields):
                    assert send("providerloaded", refuse=True, **fields) == "PLAN_USED"

                def followup(engine, tested):
                    for invalid in (None, True, "memory", "", "Ollama"):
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
                    assert "inquiry" not in unchecked
                    if offline:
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
                        instance = dict(id="fixture-loaded-id", config=dict(context_length=128))
                        failures += [[dict(row, **change)] for change in (
                            dict(loaded_instances=[]), dict(loaded_instances=[instance]),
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
        run(offline=False)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(tmp).resolve(), expiry=sys.argv[1:] == ["--expiry"])
    print("Gallery inventory-only requests, consent, revocation, metadata refusal and replay passed")
