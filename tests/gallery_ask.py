"""Structured questions in gallery_memory.py's disposable, test-owned Ollama session."""
import json
import os
import re
import shutil

from gallery_chat import ADDRESS
from contracts.cpu_rehearsal import check_format


PERMITTED = {"list_models", "list_drives", "check_fit", "plan_check", "plan_remove", "plan_set", "plan_shrink"}
SCOPES = {"question": set(), "inventory": PERMITTED, "models": {"list_models"}, "drives": {"list_drives"}}
LIST_PROMPT = "List my models and drives"
MODEL_PROMPT = "List my saved models"
SPACE_PROMPT = "How much space is free on my drive?"
NARROW = (("models", "drives"), ("drives", "models"))


def offered(scope, turn, model):
    # Consent is an upper bound. The helper's tag and provider binding are
    # not evidence that the user has selected a model for inspection.
    grants = SCOPES[scope]
    if turn["request"] != "Plan for 20 GB.":
        grants = grants - {"plan_set"}
    if scope == "inventory" and model not in turn["request"]:
        for row in turn["observations"]:
            if row.get("action") == "list_models":
                selected, = json.loads(row["result"])["models"]
                assert selected["model_id"] == model
                break
        else:
            grants = grants - {"check_fit", "plan_check", "plan_remove", "plan_shrink"}
            if (grants == {"list_models", "list_drives"} and LIST_PROMPT not in turn["request"]
                    and turn["request"] != MODEL_PROMPT):
                return {"list_drives"} if turn["request"] == SPACE_PROMPT else set()
    return grants - {"list_drives"} if scope == "inventory" and turn["request"] == MODEL_PROMPT else grants


def preview_fields(engine, fields):
    return dict(engine=engine, **{k:fields[k] for k in ("id","drive","model","prompt","scope")})


def preview_actions(send, engine, fields):
    # Both send helpers reject any service traffic and local file changes.
    request = preview_fields(engine, fields)
    reply = send("askpreview", **request)
    actions = reply["actions"]
    assert isinstance(actions, list) and len(actions) == len(set(actions))
    assert set(actions) == offered(request["scope"], dict(request=request["prompt"],observations=[]),
                                   request["model"])
    assert reply == dict(actions=actions, **{k:v for k,v in request.items() if k != "prompt"})
    return actions


def preview_cases(send, engine, fresh):
    # Editing and previewing repeatedly must preserve the same inquiry,
    # without carrying forward a prior permission or guessed target.
    fields = fresh()
    model = fields["model"]
    for scope, prompt in (("inventory", LIST_PROMPT), ("inventory", SPACE_PROMPT), ("inventory", MODEL_PROMPT),
                          ("inventory", "Check " + model), ("inventory", "Can you help?"),
                          ("drives", "Which ones?"), ("models", "Which ones?"),
                          ("question", "Check " + model)):
        preview_actions(send, engine, dict(fields,scope=scope,prompt=prompt))
    send("cancel")
    send("askpreview", **preview_fields(engine, fields), refuse=True)
    other = "ollama" if engine == "lmstudio" else "lmstudio"
    for change in (dict(engine=other), dict(model=fields["drive"]), dict(drive=model),
                   dict(id=model), dict(scope="all"), dict(prompt=""), dict(prompt="a\nb"),
                   dict(prompt="x"*2001), dict(confirmation=fields["confirmation"]), dict(history=True)):
        fields = fresh()
        request = preview_fields(engine, fields)
        send("askpreview", **dict(request,**change), refuse=True)
        send(engine+"ask", **fields, refuse=True)


def check_narrow(scope, turns, model):
    assert turns[1]["observations"] == [dict(error="INVALID_RESPONSE")]
    rejected, allowed = turns[2]["observations"]
    assert rejected == dict(error="INVALID_RESPONSE")
    assert allowed["action"] == "list_" + scope
    result = json.loads(allowed["result"])
    assert set(result) == {scope}
    row, = result[scope]
    if scope == "models":
        assert set(row) == {"model_id", "bytes"} and row["model_id"] == model
    else:
        assert set(row) == {"scope", "free_bytes"} and row["scope"] == "selected"
        assert type(row["free_bytes"]) is int and row["free_bytes"] >= 0


def exercise(root, server, send, inquiry, ticket, binding, context, pin, manifest):
    assert server.loaded
    drive, model = binding["drive"], binding["model"]
    status = dict(vault_id=drive, model_id=model, context=context, history=False)

    def request(identifier, scope="question"):
        confirmation = "ASK " if scope == "question" else scope.upper() + " "
        return dict(**binding, id=identifier, scope=scope, prompt="private-prompt",
                    confirmation=confirmation + ADDRESS)

    def replay(identifier):
        send("ollamaask", **request(identifier), refuse=True)

    preview_cases(send, "ollama", lambda: request(inquiry()))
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
    for scope, other in NARROW:
        for wrong in (other, "inventory", "question"):
            identifier = inquiry()
            fields = request(identifier, scope)
            send("ollamaask", **dict(fields, confirmation=request(identifier, wrong)["confirmation"]), refuse=True)
            send("ollamaask", **fields, refuse=True)
    for field in request(drive):
        identifier = inquiry()
        fields = request(identifier)
        del fields[field]
        send("ollamaask", **fields, refuse=True)
        replay(identifier)
    identifier = inquiry()
    send("cancel")
    replay(identifier)

    def ask(identifier, scope, replies, kind, text, inspections, prompt=None, *,
            summary=None, prose_retry=False):
        assert not server.answers
        server.answers.extend(replies)
        before = len(server.asks)
        if prompt is None:
            prompt = LIST_PROMPT if scope == "inventory" else "private-prompt"
        fields = dict(request(identifier, scope), prompt=prompt)
        first_actions = preview_actions(send, "ollama", fields)
        result = send("ollamaask", **fields, asks=len(replies), refuse=kind is None)
        bodies = server.asks[before:]
        assert len(bodies) == len(replies)
        contexts = []
        for body in bodies:
            system, user = body["messages"]
            assert system["role"] == "system" and user["role"] == "user"
            assert all(s not in str(body) for s in
                       (str(root), "hidden-sentinel", "model.gguf", "plan_id", "plan_hash", "chat-history"))
            # The synthetic tag is the model ID. A preview must never disclose
            # a new identifier, even if a plan ID appears under another key.
            ids = re.findall(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", str(body), re.I)
            assert set(ids) <= {drive, model}
            turn = json.loads(user["content"])
            assert set(turn) == {"request", "permitted", "observations"}
            assert turn["request"] == prompt
            tools = [item["action"] for item in turn["permitted"]]
            assert len(tools) == len(set(tools))
            if prose_retry and contexts:
                assert len(contexts) == 1 and turn["permitted"] == []
                assert turn["observations"] == [dict(error="INVALID_RESPONSE")]
                assert all(value not in str(body) for value in replies[0]["input"].values() if value != model)
                assert model not in str({key: value for key, value in body.items() if key != "model"})
                check_format(body["format"], [])
            else:
                assert set(tools) == offered(scope, turn, model)
            if scope == "question":
                assert not any("result" in item for item in turn["observations"])
            contexts.append(turn)
        assert not contexts[0]["observations"]
        assert [tool["action"] for tool in contexts[0]["permitted"]] == first_actions
        if kind is None:
            replay(identifier)
            return None, contexts
        expected = dict(**status, id=identifier, scope=scope, kind=kind, text=text,
                        inspections=inspections, inquiry=result["inquiry"])
        if kind == "limit":
            assert len(replies) == 6 and summary is not None
            expected["summary"] = summary
        assert result == expected
        return ticket(result["inquiry"]), contexts

    answer = dict(answer="A\u202e\x1b\u200e\u2028\nB")
    models = dict(action="list_models", input={})
    identifier = inquiry()
    next_id, _ = ask(identifier, "question", [answer], "answer", "AB", [], "😀"*2000)
    replay(identifier)
    replay(next_id)

    # Neither a tagged answer nor its hidden prefix can reach the result
    # or the one permitted retry. A second tagged reply consumes the offer.
    tagged = dict(answer="hidden-sentinel</ThInK>visible")
    offer, retry = ask(inquiry(), "question", [tagged, answer], "answer", "AB", [])
    assert retry[1]["observations"] == [dict(error="INVALID_RESPONSE")]
    ask(offer, "question", [tagged, dict(question="<analysis>hidden-sentinel")], None, "", [])

    # An inspection outside the approved scope may be retried once. The
    # rejection cannot reveal data from the drive or grant a new permission.
    offer, denied = ask(inquiry(), "question", [models, answer], "answer", "AB", [])
    assert denied[1]["observations"] == [dict(error="INVALID_RESPONSE")]
    # Broad permission alone must not disclose either listing, even if
    # the helper ignores its empty schema and asks for one anyway.
    for action in ("list_models", "list_drives"):
        guess = dict(action=action, input={})
        offer, withheld = ask(offer, "inventory", [guess, dict(question="Which task?")],
                              "question", "Which task?", [], "Can you help?", prose_retry=True)
        assert withheld[0]["permitted"] == []
    offer, audit = ask(offer, "inventory", [models, dict(question="Which\u2067?")],
                       "question", "Which?", ["list_models"])
    inspection, = audit[1]["observations"]
    assert inspection["action"] == "list_models"
    selected, = json.loads(inspection["result"])["models"]
    assert selected["model_id"] == model
    # The tag contains the actual model ID. Guessing it before a listing
    # must not let the helper inspect the model or pivot to a new tool.
    check = dict(action="plan_check", input=dict(model_id=model))
    offer, _ = ask(offer, "inventory", [check, answer], "answer", "AB", ["plan_check"], "Check " + model)
    offer, _ = ask(offer, "inventory", [dict(action="list_drives",input={}), answer],
                   "answer", "AB", ["list_drives"], SPACE_PROMPT)
    offer, turns = ask(offer, "inventory", [models, dict(action="list_drives",input={}), answer],
                       "answer", "AB", ["list_models"], MODEL_PROMPT)
    assert turns[-1]["observations"][-1] == dict(error="INVALID_RESPONSE")
    ask(offer, "inventory", [check, models], None, "", [], prose_retry=True)
    offer, turns = ask(inquiry(), "inventory", [models, check, answer],
                       "answer", "AB", ["list_models", "plan_check"])
    inspected = json.loads(turns[-1]["observations"][1]["result"])
    assert inspected == dict(action="check", model_id=model, repair=False, effect="look", intact=True)
    for scope, other in NARROW:
        denied = dict(action="list_" + other, input={})
        allowed = dict(action="list_" + scope, input={})
        offer, turns = ask(offer, scope, [denied, allowed, answer], "answer", "AB", [allowed["action"]])
        check_narrow(scope, turns, model)
    offer, _ = ask(offer, "inventory", [answer], "answer", "AB", [], "Plan for 20 GB.")
    # An invented budget removes all tools on retry, even a previously
    # permitted list operation. The second reply can still ask for a size.
    budget = dict(action="plan_set", input=dict(size="3967GB", uses="translation,coding,vision"))
    prompt = LIST_PROMPT + ". Plan a collection. What do you need from me?"
    ask(offer, "inventory", [budget, models], None, "", [], prompt, prose_retry=True)
    clarify = "How much storage is available?"
    offer, _ = ask(inquiry(), "inventory", [budget, dict(question=clarify)],
                   "question", clarify, [], prompt, prose_retry=True)
    # An invented identifier also consumes all inspection grants. A fresh
    # inquiry still offers the original inventory scope for a new question.
    target = dict(action="plan_check", input=dict(model_id="private-rejected-target"))
    ask(offer, "inventory", [target, models], None, "", [], prose_retry=True)
    offer, _ = ask(inquiry(), "inventory", [target, dict(question="Which model?")],
                   "question", "Which model?", [], prose_retry=True)
    offer, _ = ask(offer, "question", [answer], "answer", "AB", [])
    listed = dict(completed_inspections=6, rejected_replies=0, approval_previews=0,
                  blocked_previews=0, unresolved=["no_final_reply"])
    offer, _ = ask(offer, "inventory", [models]*6, "limit", "", ["list_models"]*6, summary=listed)
    forbidden = dict(action="apply_plan", input={})
    remove = dict(action="plan_remove", input=dict(model_id=model))
    shrink = dict(action="plan_shrink", input=dict(model_id=model))
    mixed = dict(completed_inspections=5, rejected_replies=1, approval_previews=1,
                 blocked_previews=1, unresolved=["no_final_reply", "approval_required", "blocked_previews"])
    offer, audit = ask(offer, "inventory", [models, remove, forbidden, shrink, models, models],
                       "limit", "", ["list_models", "plan_remove", "plan_shrink", "list_models", "list_models"],
                       summary=mixed)
    first, removal, rejected, sizing, last = audit[-1]["observations"]
    assert first == last == inspection
    assert rejected == dict(error="INVALID_RESPONSE")
    for step, action, blocked in [(removal, "plan_remove", False), (sizing, "plan_shrink", True)]:
        assert step["action"] == action
        preview = json.loads(step["result"])
        assert preview["model_id"] == model and preview["permanent"] is False
        assert preview["preview_only"] is True and preview["requires_approval"] is True
        assert preview.get("blocked", False) is blocked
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
    if os.environ.get("RLQ_GALLERY_CACHED_ASK") == "1":
        from gallery_cached_ask import exercise as cached
        cached(root, server, send, "ollama", lambda: request(inquiry()), context, ADDRESS, ticket)
