"""One gallery client of the caller's isolated, single-runner Ollama fixture."""
from hashlib import sha256
import http.client
import json
import os
import select
import subprocess
import time
from uuid import UUID


ADDRESS = "127.0.0.1:11434"
LIMIT = 1 << 20


def identifier(value):
    parsed = UUID(value)
    assert parsed.version == 7 and str(parsed) == value
    return value


class SwitchingGallery:
    def __init__(self, root, vault, models, server, own):
        if not __debug__ or server.poll() is not None:
            raise RuntimeError("Expected an isolated Ollama child and enabled assertions")
        self.root = root.resolve(strict=True)
        self.state = self.root / "state"
        self.vault = vault
        self.models = models
        for path in (self.state, vault, models):
            assert path.resolve(strict=True).is_relative_to(self.root)
        self.server = server
        self.own = own
        self.seen = set()
        self.offer = None

    def __enter__(self):
        self.own(self.server)
        self.worker = subprocess.Popen(
            ["target/debug/examples/gallery"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            env=dict(HOME=str(self.root), RELIQUARY_HOME=str(self.state)), bufsize=0,
        )
        return self

    def __exit__(self, exc_type, exc, traceback):
        with self.worker as worker:
            try:
                if exc_type is None:
                    assert self._send("cancel") is None
                    worker.stdin.close()
                    assert worker.wait(timeout=10) == 0
                    assert select.select([worker.stdout], [], [], 5)[0]
                    assert worker.stdout.read(1) == b""
            finally:
                if worker.poll() is None:
                    worker.kill()
                    worker.wait(timeout=5)

    def _fresh(self, value):
        assert identifier(value) not in self.seen
        self.seen.add(value)
        return value

    def _inquiry(self, result):
        offer = result["inquiry"]
        assert offer == dict(id=offer["id"], address=ADDRESS)
        return self._fresh(offer["id"])

    def _send(self, op, **fields):
        if op.startswith(("ollama", "provider")):
            self.own(self.server)
        assert self.server.poll() is None and self.worker.poll() is None
        packet = (json.dumps(dict(op=op, **fields)) + "\n").encode()
        assert len(packet) <= 4096
        assert select.select([], [self.worker.stdin], [], 5)[1]
        assert self.worker.stdin.write(packet) == len(packet)
        deadline = time.monotonic() + 60
        pending = bytearray()
        answer = None
        while True:
            while b"\n" not in pending:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([self.worker.stdout], [], [], remaining)[0]:
                    raise TimeoutError(op)
                chunk = os.read(self.worker.stdout.fileno(), 65536)
                assert chunk and len(pending) + len(chunk) <= LIMIT, op
                pending.extend(chunk)
            line, _, pending = pending.partition(b"\n")
            assert self.server.poll() is None
            if op not in ("list", "discover", "cancel"):
                assert all(v.encode() not in line for v in (str(self.root), self.digest, "hello"))
            reply = json.loads(line)
            if "delta" not in reply:
                assert not pending and set(reply) == {"result"}, (op, reply.get("error"))
                if op == "ollamaturn":
                    assert answer is not None
                    return reply["result"], answer
                return reply["result"]
            # Each synthetic model emits exactly one token and then EOS.
            assert op == "ollamaturn" and answer is None
            answer = reply["delta"]["text"]
            assert answer in ("A", "B") and reply == {"delta": dict(id=fields["id"], text=answer)}

    def _inventory(self, endpoint, *, timeout=5):
        self.own(self.server)
        conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=timeout)
        try:
            conn.request("GET", endpoint)
            response = conn.getresponse()
            assert response.status == 200, (endpoint, response.status)
            data = response.read(LIMIT + 1)
            assert len(data) <= LIMIT and self.server.poll() is None
            doc = json.loads(data)
            assert "error" not in doc and isinstance(doc["models"], list)
            return doc["models"]
        finally:
            conn.close()

    def _exact(self, row):
        return row["name"] == row["model"] == self.tag and row["digest"] == self.digest

    def _change(self, offer, action):
        result = self._send("ollamamemory", **self.binding, id=offer, action=action,
                            confirmation=f"{action.upper()} {ADDRESS}")
        assert result == dict(**self.status, id=offer, loaded=action == "load", changed=True,
                              inquiry=result["inquiry"])
        return self._inquiry(result)

    def load(self, model, item, *, context=512, expected_inputs=None):
        assert self.offer is None and self._inventory("/api/ps") == []
        pin, = self.state.glob(f"*-{identifier(model)}.pin")
        drive = identifier(pin.name.removesuffix(f"-{model}.pin"))
        operation = identifier(item.split("/")[-2])
        assert item == f"manifests/registry.ollama.ai/reliquary/{operation}/latest"
        self.tag = f"reliquary/{operation}:latest"
        manifest = self.models / item
        assert manifest.resolve(strict=True).is_relative_to(self.models.resolve(strict=True))
        with manifest.open("rb") as record:
            data = record.read(LIMIT + 1)
        assert 0 < len(data) <= LIMIT
        self.digest = sha256(data).hexdigest()
        self.binding = dict(drive=drive, model=model)
        self.status = dict(vault_id=drive, model_id=model, context=context, history=False)
        self.seen.update([drive, model, operation])
        assert sum(self._exact(row) for row in self._inventory("/api/tags")) == 1
        listing = self._send("list", drive=drive)
        assert listing["offline"] is False and listing["collection"]["id"] == drive
        assert sum(row["id"] == model for row in listing["collection"]["models"]) == 1
        candidates = self._send("discover", kind="ollama", folder=str(self.models))["candidates"]
        index, = [str(i) for i, row in enumerate(candidates) if row["item"] == item]
        review = self._send("providercheck", **self.binding, engine="ollama", mode="copy",
                            index=index, context=context)
        assert review["vault_id"] == drive and review["index"] == index
        assert review["engine"] == "ollama" and review["mode"] == "copy"
        report = review["report"]
        provider = report["provider"]
        assert report["model_id"] == model and report["inputs"]["context"] == context
        if expected_inputs is not None:
            assert report["inputs"]["inputs_sha256"] == expected_inputs
        assert not report["history"] and not report["execution"]
        assert provider["weight_match"] and provider["tested_cli_version"] == "0.35.1"
        assert provider["weight_copy_bytes"] == 0 and not provider["import_approved"]
        assert self._inventory("/api/ps") == []
        self.offer = self._change(self._inquiry(review), "load")
        self.check()
        checked = self._send("providerloaded", **self.binding, id=self.offer, engine="ollama",
                             followup="ollama", confirmation=ADDRESS)
        assert checked == dict(**self.status, id=self.offer, engine="ollama", inventory_match=True,
                               execution=False, inquiry=checked["inquiry"])
        self.offer = self._inquiry(checked)

    def check(self):
        assert self.offer is not None
        row, = self._inventory("/api/ps")
        assert self._exact(row) and row["context_length"] == self.status["context"]

    def turn(self):
        self.check()
        chat = self._send("ollamachat", **self.binding, id=self.offer, confirmation=ADDRESS)
        assert chat == dict(**self.status, id=self._fresh(chat["id"]), turn=0)
        turn, answer = self._send("ollamaturn", **self.binding, id=chat["id"], prompt="hello")
        assert turn == dict(**self.status, id=self._fresh(turn["id"]), turn=1)
        end = self._send("ollamaend", **self.binding, id=turn["id"])
        assert end == dict(**self.status, id=turn["id"], inquiry=end["inquiry"])
        self.offer = self._inquiry(end)
        self.check()
        return answer

    def unload(self, *, before_unload=None):
        self.check()
        if before_unload is not None:
            before_unload()
        self._change(self.offer, "unload")
        self.offer = None
        assert self._inventory("/api/ps") == []
