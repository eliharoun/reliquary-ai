"""Gallery Ask with one pending Hub review and isolated loopback fixtures."""
from contextlib import contextmanager
from http.server import ThreadingHTTPServer
import json
import re
import threading

import delegation
from agent_save import BODY, Origin
from contracts.cpu_rehearsal import check_format
from https_gate import BIN, REPO, REV, tls


@contextmanager
def _pending(root, home, vault):
    assert b"RLQ_FIXTURE_PORT" in BIN.read_bytes()
    root.mkdir(mode=0o700, exist_ok=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Origin) as origin:
        origin.socket = tls(root).wrap_socket(origin.socket, server_side=True)
        origin.requests = []
        origin.payloads = 0
        origin.denied = origin.changed = origin.stall = False
        origin.resume, origin.waiting = threading.Event(), threading.Event()
        thread = threading.Thread(target=origin.serve_forever, daemon=True)
        thread.start()
        try:
            env = dict(HOME=str(root), RELIQUARY_HOME=str(home), HF_TOKEN="sentinel",
                       RLQ_FIXTURE_PORT=str(origin.server_port),
                       RLQ_FIXTURE_CA=(root / "ca.pem").read_text())
            previous = delegation.BIN
            delegation.BIN = BIN
            try:
                with delegation.client(env, vault, "--level", "save", "--allow-save",
                                       REPO + "@" + REV, "--disclose-to", "huggingface.co") as (call, _):
                    pid = call("plan_save", dict(repo=REPO, revision=REV))["plan_id"]
                    call("request_approval", dict(plan_id=pid))
            finally:
                delegation.BIN = previous
            expected = list(origin.requests)
            assert expected and all(row == (f"/api/models/{REPO}/revision/{REV}?blobs=true", None)
                                    for row in expected)
            assert not origin.payloads
            origin.denied = True
            yield pid
            assert origin.requests == expected and not origin.payloads
        finally:
            origin.shutdown()
            thread.join(timeout=5)
            assert not thread.is_alive()


def create_pending(root, home, vault):
    """Create a pending disposable plan and close its metadata server."""
    with _pending(root, home, vault) as pid:
        return pid


def exercise(root, server, send, engine, fresh, context, address, ticket=None):
    def identity():
        offer = fresh()
        return {key: offer[key] for key in ("id", "drive", "model")}

    def estimates(fields):
        return send("askestimates", **fields, engine=engine, offset="0")

    fields = identity()
    assert estimates(fields) == dict(**fields, engine=engine, offset=0, estimates=[], next_offset=None)
    send("cancel")
    other = "lmstudio" if engine == "ollama" else "ollama"
    for change in (dict(offset=0), dict(offset="00"), dict(offset="1"), dict(engine=other),
                   dict(id=fields["model"]), dict(drive=fields["model"]), dict(url=address)):
        page = dict(**identity(), engine=engine, offset="0")
        send("askestimates", **dict(page, **change), refuse=True)
        send("askestimates", **page, refuse=True)

    with _pending(root / "hub-tls", root / "state", root / "vault") as pid:
        request = root / "state" / f"agent-{pid}.request"
        original = request.read_bytes()
        op = engine + "ask"

        def select():
            fields = identity()
            page = estimates(fields)
            row, = page["estimates"]
            scope = row["scope"]
            assert re.fullmatch(f"estimate:{pid}:[0-9a-f]{{64}}", scope)
            assert type(row["expires_at"]) is int and row["expires_at"] > 0
            expected = dict(plan_id=pid, repo=REPO, revision=REV, scope=scope,
                            expires_at=row["expires_at"], download_bytes=len(BODY))
            assert page == dict(**fields, engine=engine, offset=0, estimates=[expected], next_offset=None)
            assert estimates(fields) == page
            prompt = "Estimate this saved download"
            preview = send("askpreview", **fields, engine=engine, scope=scope, prompt=prompt)
            assert preview == dict(**fields, engine=engine, scope=scope, actions=["plan_save"])
            return dict(**fields, scope=scope, prompt=prompt, confirmation="ESTIMATE " + address)

        previous = select()
        send("cancel")
        send(op, **previous, refuse=True)
        for wrong in (dict(confirmation="INVENTORY " + address), dict(confirmation="ASK " + address),
                      dict(scope=previous["scope"]), dict(scope=f"estimate:{pid}"),
                      dict(scope=f"estimate:{pid}:" + "0"*64)):
            fields = select()
            assert fields["scope"] != previous["scope"]
            send(op, **dict(fields, **wrong), refuse=True)
            send(op, **fields, refuse=True)

        fields = select()
        request.write_bytes(original[:-1])
        try:
            send(op, **fields, refuse=True)
            assert estimates(identity())["estimates"] == []
        finally:
            request.write_bytes(original)
        send(op, **fields, refuse=True)
        fields = select()
        replacement = root / "replacement"
        replacement.write_bytes(original)
        replacement.chmod(0o600)
        replacement.replace(request)
        send(op, **fields, refuse=True)

        def ask(action, success=False):
            fields = select()
            assert not server.answers
            server.answers.extend([action, dict(answer="ok") if success else action])
            start = len(server.asks)
            result = send(op, **fields, asks=2, refuse=not success)
            send(op, **fields, refuse=True)
            assert not server.answers
            turns = []
            for body in server.asks[start:]:
                assert all(part not in str(body) for part in
                           (pid, fields["scope"].split(":")[-1], str(root), "sentinel",
                            "file.bin", "other/input", "plan_id", "plan_hash"))
                turn = json.loads(body["messages"][1]["content"])
                assert turn["request"] == fields["prompt"]
                tool, = turn["permitted"]
                assert tool["action"] == "plan_save"
                assert tool["input"]["properties"]["repo"]["const"] == REPO
                schema = (body["format"] if engine == "ollama" else
                          body["response_format"]["json_schema"]["schema"])
                check_format(schema, turn["permitted"], turn["request"])
                turns.append(turn)
            first, second = turns
            assert first["observations"] == [] and first["permitted"] == second["permitted"]
            if not success:
                assert second["observations"] == [dict(error="INVALID_RESPONSE")]
                return
            observation, = second["observations"]
            assert observation["action"] == "plan_save"
            data = json.loads(observation["result"])
            assert data["cached"] and data["preview_only"] and data["refresh_required"]
            assert not data["network"] and data["download_bytes"] == len(BODY) and data["revision"] == REV
            expected = dict(id=fields["id"], vault_id=fields["drive"], model_id=fields["model"],
                            context=context, scope=fields["scope"], history=False,
                            kind="answer", text="ok", inspections=["plan_save"])
            if ticket:
                ticket(result["inquiry"])
                expected["inquiry"] = result["inquiry"]
            assert result == expected

        for forbidden in ("list_models", "list_drives"):
            ask(dict(action=forbidden, input={}))
        ask(dict(action="plan_save", input=dict(repo="other/input", variant="original")))
        ask(dict(action="plan_save", input=dict(repo=REPO, variant="original")), success=True)
        assert request.read_bytes() == original
