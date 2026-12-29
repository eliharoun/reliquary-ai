"""Structured questions in gallery_memory.py's disposable, test-owned Ollama session."""
import json
import shutil

from gallery_chat import ADDRESS


PERMITTED = {"list_models", "list_drives", "check_fit", "plan_check", "plan_remove", "plan_set", "plan_shrink"}


def exercise(root, server, send, inquiry, ticket, binding, context, pin, manifest):
    assert server.loaded
    drive, model = binding["drive"], binding["model"]
    status = dict(vault_id=drive, model_id=model, context=context, history=False)

    def request(identifier, scope="question"):
        confirmation = "ASK " if scope == "question" else "INVENTORY "
        return dict(**binding, id=identifier, scope=scope, prompt="private-prompt",
                    confirmation=confirmation + ADDRESS)

    def replay(identifier):
        send("ollamaask", **request(identifier), refuse=True)

    for bad in (dict(prompt=""), dict(prompt="  "), dict(prompt=None), dict(prompt=1),
                dict(prompt="a\nb"), dict(prompt="a\u202eb"), dict(prompt="a\u2069"),
                dict(prompt="x"*2001), dict(scope="all"), dict(scope="inventory"),
                dict(confirmation="INVENTORY " + ADDRESS), dict(confirmation=ADDRESS),
                dict(confirmation="ASK " + ADDRESS + " "), dict(confirmation="ASK localhost:11434"),
                dict(drive=model), dict(model=drive), dict(id=drive), dict(address=ADDRESS),
                dict(context=context), dict(url=ADDRESS), dict(history=True), dict(allow_log=True)):
        identifier = inquiry()
        send("ollamaask", **dict(request(identifier), **bad), refuse=True)
        replay(identifier)
    for field in request(drive):
        identifier = inquiry()
        fields = request(identifier)
        del fields[field]
        send("ollamaask", **fields, refuse=True)
        replay(identifier)
    identifier = inquiry()
    send("cancel")
    replay(identifier)

    def ask(identifier, scope, replies, kind, text, inspections, prompt="private-prompt"):
        assert not server.answers
        server.answers.extend(replies)
        before = len(server.asks)
        fields = dict(request(identifier, scope), prompt=prompt)
        result = send("ollamaask", **fields, asks=len(replies), refuse=kind is None)
        bodies = server.asks[before:]
        assert len(bodies) == len(replies)
        contexts = []
        for body in bodies:
            system, user = body["messages"]
            assert system["role"] == "system" and user["role"] == "user"
            assert all(s not in str(body) for s in
                       (str(root), "hidden-sentinel", "model.gguf", "plan_id", "chat-history"))
            turn = json.loads(user["content"])
            assert set(turn) == {"request", "permitted", "observations"}
            assert turn["request"] == prompt
            tools = [item["action"] for item in turn["permitted"]]
            assert len(tools) == len(set(tools))
            assert set(tools) == (PERMITTED if scope == "inventory" else set())
            if scope == "question":
                assert not any("result" in item for item in turn["observations"])
            contexts.append(turn)
        assert not contexts[0]["observations"]
        if kind is None:
            replay(identifier)
            return None, contexts
        assert result == dict(**status, id=identifier, scope=scope, kind=kind, text=text,
                              inspections=inspections, inquiry=result["inquiry"])
        return ticket(result["inquiry"]), contexts

    answer = dict(answer="A\u202e\x1b\u200e\u2028\nB")
    models = dict(action="list_models", input={})
    identifier = inquiry()
    next_id, _ = ask(identifier, "question", [answer], "answer", "AB", [], "😀"*2000)
    replay(identifier)
    replay(next_id)

    # An inspection outside the approved scope may be retried once. The
    # rejection cannot reveal data from the drive or grant a new permission.
    offer, denied = ask(inquiry(), "question", [models, answer], "answer", "AB", [])
    assert denied[1]["observations"] == [dict(error="INVALID_RESPONSE")]
    offer, audit = ask(offer, "inventory", [models, dict(question="Which\u2067?")],
                       "question", "Which?", ["list_models"])
    inspection, = audit[1]["observations"]
    assert inspection["action"] == "list_models"
    selected, = json.loads(inspection["result"])["models"]
    assert selected["model_id"] == model
    offer, _ = ask(offer, "question", [answer], "answer", "AB", [])
    offer, _ = ask(offer, "inventory", [models]*6, "limit", "", ["list_models"]*6)
    forbidden = dict(action="apply_plan", input={})
    ask(offer, "inventory", [forbidden]*2, None, "", [])

    # Changed local evidence must be caught before sending any prompt.
    held = root / "ask-held"
    for target in (pin, manifest):
        identifier = inquiry()
        target.rename(held)
        try:
            shutil.copy2(held, target)
            send("ollamaask", **request(identifier), refuse=True, metadata=True)
        finally:
            held.replace(target)
        replay(identifier)

    for mode in ("version", "remote-tag", "changed-tag", "remote", "context", "digest"):
        identifier = inquiry()
        server.mode = mode
        send("ollamaask", **request(identifier), refuse=True, metadata=True)
        server.mode = "valid"
        replay(identifier)
    server.mode = "ask-changed"
    ask(inquiry(), "question", [answer], None, "", [])
    server.mode = "valid"
    assert server.loaded
